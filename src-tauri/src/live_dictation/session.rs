//! One Live Dictation session: audio in, captions out.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use log::{info, warn};
use tauri::Manager;
use transcribe_cpp::{Backend, RunOptions, StreamOptions, Task};

use super::capture::{self, Capture, CaptureEvent, Resampler};
use super::plan::{Plan, Route};
use super::segmenter::{complete_sentences, remainder, Limits, Segmenter, Step, SAMPLE_RATE};
use super::translate::Translator;
use super::{
    LiveDictationError, LiveDictationErrorCode, LiveDictationManager, LiveDictationPartial,
    LiveDictationState, Message,
};
use crate::audio_toolkit::vad::{SmoothedVad, VadFrame, VoiceActivityDetector};
use crate::audio_toolkit::OutputLanguageEvidence;
use crate::engine_supervisor::{
    DeviceSelector, EngineSupervisor, LoadSpec, LoadedInfo, StreamHandle, StreamProgress,
};
use crate::managers::audio::create_smoothed_detector;
use crate::managers::model::{supported_code, ModelManager};
use crate::managers::transcription::{
    echoes_vocabulary, post_process_transcription_text, resolve_gpu_device,
    select_transcribe_backend, transcribe_gpu_disabled_for_host, vocabulary_for_model,
};
use crate::settings::{get_settings, AppSettings, CaptionDraft};

/// How often the loop wakes without audio.
const TICK: Duration = Duration::from_millis(100);
/// Audio missing for this long counts as silence. WASAPI loopback, for one,
/// delivers nothing while nothing plays.
const GAP: Duration = Duration::from_millis(200);
const DEFAULT_DEVICE_CHECK: Duration = Duration::from_secs(3);
const LEVEL_INTERVAL: Duration = Duration::from_millis(100);
/// Capture failures in a row before giving up.
const CAPTURE_ATTEMPTS: u32 = 3;
const DECODE_ATTEMPTS: u32 = 3;
/// Shorter audio than this is a click or a cough.
const MIN_PHRASE: usize = SAMPLE_RATE * 3 / 10;
/// Short clips are padded to this, as dictation does.
const PADDED_PHRASE: usize = SAMPLE_RATE * 5 / 4;
/// A model that can't stream is first run on a sentence in progress once it
/// has this much of it, and again after each further stretch this long.
const PREVIEW_EVERY: Duration = Duration::from_secs(1);
/// Previews are skipped while this much audio is waiting.
const PREVIEW_MAX_QUEUED: f64 = 0.5;

fn error(code: LiveDictationErrorCode, detail: impl ToString) -> LiveDictationError {
    LiveDictationError {
        code,
        detail: Some(detail.to_string()),
    }
}

struct Segment {
    /// All of it, for the batch run a lost or empty stream falls back to.
    audio: Vec<f32>,
    stream: Option<StreamHandle>,
    stream_id: u32,
    /// The part of the stream's committed text already made into lines.
    emitted: String,
    /// Phrase mode: how much audio the latest preview heard.
    previewed: usize,
}

struct Input {
    capture: Capture,
    resampler: Resampler,
    /// Samples delivered by the capture and not yet read, at its rate.
    queued: Arc<AtomicU64>,
}

struct Session<'a> {
    manager: &'a Arc<LiveDictationManager>,
    generation: u64,
    control: mpsc::Sender<Message>,
    stop: Arc<AtomicBool>,
    settings: AppSettings,
    plan: Plan,
    engine: EngineSupervisor,
    info: LoadedInfo,
    run: RunOptions,
    vad: SmoothedVad,
    segmenter: Segmenter,
    segment: Option<Segment>,
    translator: Option<Translator>,
    /// Audio short of a whole voice-detector frame.
    frame: Vec<f32>,
    streams: u32,
    decode_failures: u32,
    /// Stream feeds sent and answered, to see the model falling behind.
    feeds_sent: u64,
    feeds_done: Arc<AtomicU64>,
    behind: bool,
    /// How long the latest preview decode took.
    preview_cost: Duration,
}

pub(super) fn run(
    manager: &Arc<LiveDictationManager>,
    generation: u64,
    plan: Plan,
    settings: AppSettings,
    stop: Arc<AtomicBool>,
    control: mpsc::Sender<Message>,
    messages: mpsc::Receiver<Message>,
) -> Result<(), LiveDictationError> {
    let app = &manager.app;
    let (engine, info) = load(manager, &plan, &settings)?;
    // Stopped while the model was loading.
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }

    let mut vad = create_smoothed_detector(settings.vad_backend, app)
        .map_err(|e| error(LiveDictationErrorCode::EngineFailed, e))?;
    vad.reset();
    let limits = if plan.phrase_mode {
        Limits::PHRASE
    } else {
        Limits::STREAMING
    };
    let run = run_options(&plan, &settings, &info);
    let translator = match &plan.route {
        Route::Provider { target } => {
            let manager = Arc::clone(manager);
            Some(Translator::start(
                settings.clone(),
                plan.language.clone(),
                target.clone(),
                move |line, result| manager.set_translation(line, result),
            ))
        }
        _ => None,
    };

    let mut session = Session {
        manager,
        generation,
        control,
        stop,
        settings,
        plan,
        engine,
        info,
        run,
        vad,
        segmenter: Segmenter::new(limits),
        segment: None,
        translator,
        frame: Vec::new(),
        streams: 0,
        decode_failures: 0,
        feeds_sent: 0,
        feeds_done: Arc::new(AtomicU64::new(0)),
        behind: false,
        preview_cost: Duration::ZERO,
    };
    session.listen(messages)
}

fn load(
    manager: &LiveDictationManager,
    plan: &Plan,
    settings: &AppSettings,
) -> Result<(EngineSupervisor, LoadedInfo), LiveDictationError> {
    let path = manager
        .app
        .state::<Arc<ModelManager>>()
        .get_model_path(&plan.model_id)
        .map_err(|e| error(LiveDictationErrorCode::ModelLoadFailed, e))?;
    // Its own choice, not the one dictation loads with.
    let live = &settings.live_dictation;
    let accelerator = live.accelerator;
    let (backend, device) = match resolve_gpu_device(accelerator, live.gpu_device.as_deref()) {
        Some(key) => (Backend::Auto, DeviceSelector::Key(key)),
        None => (select_transcribe_backend(accelerator), DeviceSelector::Auto),
    };
    let engine = EngineSupervisor::new(!transcribe_gpu_disabled_for_host());
    let info = engine
        .load(LoadSpec {
            path,
            backend,
            device,
        })
        .map_err(|e| error(LiveDictationErrorCode::ModelLoadFailed, e))?;
    info!(
        "Live Dictation loaded '{}' on '{}' ({}), streaming={}",
        plan.model_id, info.device, info.backend, info.capabilities.supports_streaming
    );
    Ok((engine, info))
}

fn run_options(plan: &Plan, settings: &AppSettings, info: &LoadedInfo) -> RunOptions {
    let languages = &info.capabilities.languages;
    let language = (plan.language != "auto")
        .then(|| supported_code(&plan.language, languages).cloned())
        .flatten();
    let (task, target_language) = match &plan.route {
        Route::Model { target } => {
            let targets = &info.capabilities.translate_target_languages;
            let code = supported_code(target, targets).unwrap_or(target);
            (Task::Translate, Some(code.clone()))
        }
        _ => (Task::Transcribe, None),
    };
    RunOptions {
        task,
        language,
        target_language,
        vocabulary: vocabulary_for_model(info.supports_vocabulary, &settings.custom_words),
        ..Default::default()
    }
}

impl Session<'_> {
    fn open_input(&self) -> anyhow::Result<Input> {
        let queued = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&queued);
        let control = self.control.clone();
        let capture = capture::open(
            self.settings.live_dictation.source_id.as_deref(),
            Arc::new(move |event| {
                let message = match event {
                    CaptureEvent::Audio(samples) => {
                        counter.fetch_add(samples.len() as u64, Ordering::Relaxed);
                        Message::Audio(samples)
                    }
                    CaptureEvent::Failed(error) => Message::CaptureFailed(error),
                };
                let _ = control.send(message);
            }),
        )?;
        info!(
            "Live Dictation listening to '{}' at {} Hz",
            capture.name, capture.sample_rate
        );
        Ok(Input {
            resampler: Resampler::new(capture.sample_rate)?,
            capture,
            queued,
        })
    }

    fn announce(&self, input: &Input) {
        let name = input.capture.name.clone();
        self.manager.update_status(self.generation, |status| {
            status.state = LiveDictationState::Listening;
            status.source_name = Some(name);
        });
    }

    fn listen(&mut self, messages: mpsc::Receiver<Message>) -> Result<(), LiveDictationError> {
        let capture_error = |e| error(LiveDictationErrorCode::CaptureFailed, e);
        let mut input = self.open_input().map_err(capture_error)?;
        self.announce(&input);

        let mut failures = 0;
        let mut last_failure = Instant::now();
        let mut idle_from = Instant::now();
        let mut checked_default = Instant::now();
        let mut sent_level = Instant::now();
        let mut peak = 0.0f32;

        while !self.stop.load(Ordering::Acquire) {
            let message = match messages.recv_timeout(TICK) {
                Ok(message) => Some(message),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            match message {
                Some(Message::Audio(samples)) => {
                    idle_from = Instant::now();
                    // A reopened device starts a new count.
                    let _ =
                        input
                            .queued
                            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |queued| {
                                Some(queued.saturating_sub(samples.len() as u64))
                            });
                    let samples = input.resampler.push(samples).map_err(capture_error)?;
                    peak = peak.max(loudness(&samples));
                    self.audio(&samples)?;
                    self.check_backlog(&input);
                    self.preview(&input);
                }
                Some(Message::Progress {
                    stream,
                    committed,
                    tentative,
                }) => self.progress(stream, committed, tentative),
                Some(Message::CaptureFailed(reason)) => {
                    warn!("Live Dictation capture failed: {reason}");
                    if last_failure.elapsed() > Duration::from_secs(30) {
                        failures = 0;
                    }
                    last_failure = Instant::now();
                    // A device that was replugged, or a new default.
                    input = loop {
                        failures += 1;
                        if failures > CAPTURE_ATTEMPTS {
                            return Err(error(LiveDictationErrorCode::CaptureFailed, reason));
                        }
                        std::thread::sleep(Duration::from_millis(700));
                        match self.open_input() {
                            Ok(input) => break input,
                            Err(e) => warn!("Couldn't reopen the device: {e:#}"),
                        }
                    };
                    self.announce(&input);
                }
                Some(Message::Stop) => break,
                None => {
                    let idle = idle_from.elapsed();
                    if idle >= GAP {
                        idle_from = Instant::now();
                        let samples = idle.as_millis() as usize * SAMPLE_RATE / 1000;
                        self.silence(samples)?;
                    }
                }
            }

            if sent_level.elapsed() >= LEVEL_INTERVAL {
                self.manager.set_level(peak);
                peak = 0.0;
                sent_level = Instant::now();
            }
            if self.settings.live_dictation.source_id.is_none()
                && checked_default.elapsed() >= DEFAULT_DEVICE_CHECK
            {
                checked_default = Instant::now();
                let default = capture::default_output_source();
                if default.is_some_and(|id| id != input.capture.device_id) {
                    info!("The default output changed; following it");
                    match self.open_input() {
                        Ok(new) => {
                            input = new;
                            self.announce(&input);
                        }
                        Err(e) => warn!("Couldn't follow the new default output: {e:#}"),
                    }
                }
            }
        }

        // Stop capturing, then finish the sentence in progress.
        drop(input);
        if self.segmenter.close() {
            self.end_segment()?;
        }
        Ok(())
    }

    fn audio(&mut self, samples: &[f32]) -> Result<(), LiveDictationError> {
        let size = self.vad.frame_samples();
        self.frame.extend_from_slice(samples);
        let mut taken = 0;
        while self.frame.len() - taken >= size {
            let frame = &self.frame[taken..taken + size];
            taken += size;
            let speech = match self.vad.push_frame(frame) {
                Ok(VadFrame::Speech(speech)) => Some(speech.to_vec()),
                Ok(VadFrame::Noise) => None,
                // As dictation does: when in doubt, keep the audio.
                Err(_) => Some(frame.to_vec()),
            };
            match speech {
                Some(speech) => self.speech(speech)?,
                None => self.segmenter.silence(size),
            }
            if self.segmenter.take_end() {
                self.end_segment()?;
            }
        }
        self.frame.drain(..taken);
        Ok(())
    }

    fn silence(&mut self, samples: usize) -> Result<(), LiveDictationError> {
        self.segmenter.silence(samples);
        if self.segmenter.take_end() {
            self.end_segment()?;
        }
        // Nothing before a long gap should count towards what follows it.
        if !self.segmenter.is_open() {
            self.vad.reset();
            self.frame.clear();
        }
        Ok(())
    }

    fn speech(&mut self, samples: Vec<f32>) -> Result<(), LiveDictationError> {
        if self.segmenter.speech(samples.len()) == Step::Start {
            self.begin_segment()?;
        }
        let Some(segment) = &mut self.segment else {
            return Ok(());
        };
        segment.audio.extend_from_slice(&samples);
        if let Some(stream) = &segment.stream {
            self.feeds_sent += 1;
            stream.feed(samples);
        }
        Ok(())
    }

    fn begin_segment(&mut self) -> Result<(), LiveDictationError> {
        self.streams += 1;
        let stream_id = self.streams;
        let stream = if self.plan.phrase_mode {
            None
        } else {
            let control = self.control.clone();
            let done = Arc::clone(&self.feeds_done);
            let on_progress = move |progress: StreamProgress| {
                done.fetch_add(1, Ordering::Relaxed);
                if let Some(text) = progress.text {
                    let _ = control.send(Message::Progress {
                        stream: stream_id,
                        committed: text.committed,
                        tentative: text.tentative,
                    });
                }
            };
            match self
                .engine
                .start_stream(self.run.clone(), StreamOptions::default(), on_progress)
            {
                Ok(stream) => Some(stream),
                Err(e) => {
                    // The segment is still transcribed in batch when it ends.
                    self.decode_failed(e)?;
                    None
                }
            }
        };
        self.segment = Some(Segment {
            audio: Vec::new(),
            stream,
            stream_id,
            emitted: String::new(),
            previewed: 0,
        });
        Ok(())
    }

    /// Text from the running stream: finished sentences become lines, the
    /// rest is shown as in progress.
    fn progress(&mut self, stream: u32, committed: String, tentative: String) {
        let Some(segment) = self.segment.as_mut().filter(|s| s.stream_id == stream) else {
            return;
        };
        let mut finished = None;
        if let Some(rest) = committed.strip_prefix(&segment.emitted) {
            let length = complete_sentences(rest);
            if length > 0 {
                finished = Some(rest[..length].to_string());
                segment.emitted.push_str(&rest[..length]);
            }
        }
        let heard = remainder(&committed, &segment.emitted)
            .trim_start()
            .to_string();
        // Text still to be translated isn't confirmed caption text.
        let partial = if self.translator.is_some() {
            LiveDictationPartial {
                committed: String::new(),
                tentative: heard + &tentative,
            }
        } else {
            LiveDictationPartial {
                committed: heard,
                tentative,
            }
        };
        if let Some(text) = finished {
            self.line(text, None);
        }
        self.manager.set_partial(self.generation, partial);
    }

    /// Live text from a model that can't stream: decode the sentence so far,
    /// again and again as it grows. A slow model previews less often, and
    /// never at the cost of falling behind.
    fn preview(&mut self, input: &Input) {
        if !self.plan.phrase_mode || self.stop.load(Ordering::Acquire) {
            return;
        }
        let Some(segment) = &mut self.segment else {
            return;
        };
        let queued = input.queued.load(Ordering::Relaxed) as f64 / input.capture.sample_rate as f64;
        let every = PREVIEW_EVERY.max(self.preview_cost * 2);
        let needed = (every.as_secs_f64() * SAMPLE_RATE as f64) as usize;
        if queued > PREVIEW_MAX_QUEUED || segment.audio.len() < segment.previewed + needed {
            return;
        }
        segment.previewed = segment.audio.len();
        // Read now, not at the start, so hiding drafts doesn't need a restart.
        if get_settings(&self.manager.app).live_dictation.draft == CaptionDraft::Hidden {
            return;
        }
        let mut audio = segment.audio.clone();
        audio.resize(audio.len().max(PADDED_PHRASE), 0.0);

        let started = Instant::now();
        let result = self.engine.transcribe(audio, self.run.clone());
        self.preview_cost = started.elapsed();
        let transcript = match result {
            Ok(transcript) => transcript,
            // The sentence's final decode reports a failure that matters.
            Err(e) => return warn!("Live Dictation preview failed: {e}"),
        };
        if echoes_vocabulary(&transcript.text, &self.run.vocabulary) {
            return;
        }
        // All of it may still change: the final decode can reword any part.
        let partial = LiveDictationPartial {
            committed: String::new(),
            tentative: transcript.text.trim_start().to_string(),
        };
        self.manager.set_partial(self.generation, partial);
    }

    fn end_segment(&mut self) -> Result<(), LiveDictationError> {
        let Some(mut segment) = self.segment.take() else {
            return Ok(());
        };
        let mut done = false;
        if let Some(stream) = segment.stream.take() {
            match stream.finalize(self.plan.language == "auto") {
                Ok(Some(result)) if !result.text.full.trim().is_empty() => {
                    self.decode_failures = 0;
                    let rest = remainder(&result.text.full, &segment.emitted).to_string();
                    self.line(rest, result.language);
                    done = true;
                }
                Ok(_) => {}
                Err(e) => warn!("Live Dictation stream stopped: {e}"),
            }
            // Its answers are all in, or never coming.
            self.feeds_done.store(self.feeds_sent, Ordering::Relaxed);
        }
        // Without a stream result, decode the segment whole, unless some of
        // it is already on screen.
        if !done && segment.emitted.is_empty() && segment.audio.len() >= MIN_PHRASE {
            if segment.audio.len() < PADDED_PHRASE {
                segment.audio.resize(PADDED_PHRASE, 0.0);
            }
            match self.engine.transcribe(segment.audio, self.run.clone()) {
                Ok(transcript) => {
                    self.decode_failures = 0;
                    if !echoes_vocabulary(&transcript.text, &self.run.vocabulary) {
                        self.line(transcript.text, transcript.language);
                    }
                }
                Err(e) => self.decode_failed(e)?,
            }
        }
        self.manager
            .set_partial(self.generation, LiveDictationPartial::default());
        Ok(())
    }

    /// One failed decode loses a caption; a model that is gone, or keeps
    /// failing, ends the session.
    fn decode_failed(&mut self, e: impl ToString) -> Result<(), LiveDictationError> {
        self.decode_failures += 1;
        let reason = e.to_string();
        warn!("Live Dictation couldn't transcribe: {reason}");
        if self.engine.loaded().is_none() || self.decode_failures >= DECODE_ATTEMPTS {
            return Err(error(LiveDictationErrorCode::EngineFailed, reason));
        }
        Ok(())
    }

    /// Finishes a line of transcript as dictation finishes its text.
    fn line(&mut self, text: String, detected_language: Option<String>) {
        let evidence = match &self.plan.route {
            Route::Model { target } if target == "en" => {
                OutputLanguageEvidence::TranslatedToEnglish
            }
            Route::Model { target } => OutputLanguageEvidence::UserSelected(target.clone()),
            _ => match (self.plan.language.as_str(), detected_language) {
                ("auto", Some(language)) => OutputLanguageEvidence::ModelDetected(language),
                ("auto", None) => OutputLanguageEvidence::Unknown,
                (language, _) => OutputLanguageEvidence::UserSelected(language.to_string()),
            },
        };
        let text = post_process_transcription_text(
            text,
            &self.settings,
            !self.run.vocabulary.is_empty(),
            &evidence,
            &self.info.capabilities.languages,
        );
        if text.is_empty() {
            return;
        }
        let id = self
            .manager
            .add_line(text.clone(), self.translator.is_some());
        if let Some(translator) = &self.translator {
            translator.queue(id, text);
        }
    }

    fn check_backlog(&mut self, input: &Input) {
        let queued = input.queued.load(Ordering::Relaxed) as f64 / input.capture.sample_rate as f64;
        let feeding = self
            .feeds_sent
            .saturating_sub(self.feeds_done.load(Ordering::Relaxed)) as f64
            * self.vad.frame_samples() as f64
            / SAMPLE_RATE as f64;
        let seconds = queued + feeding;
        // Two thresholds, so the warning doesn't flicker.
        let behind = if self.behind {
            seconds > 1.0
        } else {
            seconds > 5.0
        };
        if behind != self.behind {
            self.behind = behind;
            self.manager
                .update_status(self.generation, |status| status.behind = behind);
        }
    }
}

/// A block's level on a scale that moves visibly for quiet speech.
fn loudness(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let power = samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32;
    (power.sqrt() * 6.0).min(1.0)
}
