//! Live Dictation: captions, optionally translated, of what an audio device
//! plays (or a microphone hears).
//!
//! A session runs on its own thread with its own [`EngineSupervisor`], so it
//! has its own model in its own worker process. Microphone dictation and file
//! transcription carry on beside it, and neither can end the other's stream.
//!
//! - `capture`: the audio, per platform.
//! - `plan`: which model runs, and how the output language is reached.
//! - `segmenter`: where one caption ends.
//! - `translate`: translation by the AI provider.
//! - `session`: the thread that ties them together.
//! - `window`: the floating captions window.

pub mod capture;
pub mod plan;
mod segmenter;
mod session;
mod translate;
pub mod window;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::thread;

use log::{error, info, warn};
use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_specta::Event;

use crate::managers::model::ModelManager;
use crate::notices::{self, Notice, NoticeCode, NoticeSource};
use crate::settings::{get_settings, AppSettings, LiveDictationSettings};
use plan::{Plan, PlanError, Route};

/// Enough for many hours of speech; the oldest lines go first.
const MAX_LINES: usize = 5_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum LiveDictationState {
    #[default]
    Stopped,
    /// Loading the model and opening the device.
    Starting,
    Listening,
    Stopping,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum LiveDictationErrorCode {
    NoLiveModel,
    ModelUnsuitable,
    NoTranslator,
    PickSpokenLanguage,
    ModelLoadFailed,
    CaptureFailed,
    EngineFailed,
}

impl From<PlanError> for LiveDictationErrorCode {
    fn from(error: PlanError) -> Self {
        match error {
            PlanError::NoLiveModel => Self::NoLiveModel,
            PlanError::ModelUnsuitable => Self::ModelUnsuitable,
            PlanError::NoTranslator => Self::NoTranslator,
            PlanError::PickSpokenLanguage => Self::PickSpokenLanguage,
        }
    }
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct LiveDictationError {
    pub code: LiveDictationErrorCode,
    /// The raw error, when there is one.
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Type, tauri_specta::Event)]
pub struct LiveDictationStatus {
    pub state: LiveDictationState,
    pub source_name: Option<String>,
    pub model_name: Option<String>,
    /// Captions appear phrase by phrase, not word by word.
    pub phrase_mode: bool,
    /// The model can't keep up with the audio.
    pub behind: bool,
    /// Why the last session ended, or couldn't start.
    pub error: Option<LiveDictationError>,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct CaptionLine {
    pub id: u32,
    /// Unix time in milliseconds.
    pub time_ms: f64,
    pub text: String,
    pub translation: Option<String>,
    /// A translation is on its way.
    pub pending: bool,
}

/// A new line, or a new version of one.
#[derive(Clone, Debug, Serialize, Type, tauri_specta::Event)]
pub struct LiveDictationLine {
    pub line: CaptionLine,
}

/// What is heard and not yet a line. `committed` is final text in the caption
/// language; `tentative` may still change.
#[derive(Clone, Debug, Default, Serialize, Type, tauri_specta::Event)]
pub struct LiveDictationPartial {
    pub committed: String,
    pub tentative: String,
}

/// How loud the captured audio is, 0 to 1.
#[derive(Clone, Debug, Serialize, Type, tauri_specta::Event)]
pub struct LiveDictationLevel {
    pub level: f32,
}

#[derive(Clone, Debug, Serialize, Type, tauri_specta::Event)]
pub struct LiveDictationCleared {}

#[derive(Clone, Debug, Serialize, Type)]
pub struct LiveDictationSnapshot {
    pub settings: LiveDictationSettings,
    pub status: LiveDictationStatus,
    pub lines: Vec<CaptionLine>,
    pub partial: LiveDictationPartial,
}

/// What starting with the current settings would do.
#[derive(Clone, Debug, Serialize, Type)]
pub struct LiveDictationPreview {
    pub model_name: Option<String>,
    pub phrase_mode: bool,
    /// The speech model translates, on this computer.
    pub model_translates: bool,
    /// The AI provider that translates, if one is used.
    pub provider: Option<String>,
    pub problem: Option<LiveDictationErrorCode>,
}

/// What the session thread is told.
enum Message {
    Audio(Vec<f32>),
    CaptureFailed(String),
    /// Text of the stream numbered `stream`.
    Progress {
        stream: u32,
        committed: String,
        tentative: String,
    },
    Stop,
}

#[derive(Default)]
struct Inner {
    /// Which session may change the status.
    generation: u64,
    status: LiveDictationStatus,
    partial: LiveDictationPartial,
    lines: VecDeque<CaptionLine>,
    next_line: u32,
    control: Option<mpsc::Sender<Message>>,
    /// Raised to end the session ahead of any audio still queued for it.
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
    /// The model of the latest session.
    model_id: Option<String>,
    translation_failing: bool,
}

pub struct LiveDictationManager {
    app: AppHandle,
    inner: Mutex<Inner>,
}

impl LiveDictationManager {
    pub fn new(app: &AppHandle) -> Arc<Self> {
        Arc::new(Self {
            app: app.clone(),
            inner: Mutex::new(Inner::default()),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether a session is starting or listening.
    pub fn is_running(&self) -> bool {
        matches!(
            self.lock().status.state,
            LiveDictationState::Starting | LiveDictationState::Listening
        )
    }

    pub fn snapshot(&self) -> LiveDictationSnapshot {
        let settings = get_settings(&self.app).live_dictation;
        let inner = self.lock();
        LiveDictationSnapshot {
            settings,
            status: inner.status.clone(),
            lines: inner.lines.iter().cloned().collect(),
            partial: inner.partial.clone(),
        }
    }

    fn plan(&self, settings: &AppSettings) -> Result<Plan, PlanError> {
        let models = self.app.state::<Arc<ModelManager>>().get_available_models();
        plan::plan(
            &models,
            &settings.live_dictation,
            translate::provider_label(settings).is_some(),
        )
    }

    pub fn preview(&self) -> LiveDictationPreview {
        let settings = get_settings(&self.app);
        match self.plan(&settings) {
            Ok(plan) => LiveDictationPreview {
                model_name: Some(plan.model_name),
                phrase_mode: plan.phrase_mode,
                model_translates: matches!(plan.route, Route::Model { .. }),
                provider: matches!(plan.route, Route::Provider { .. })
                    .then(|| translate::provider_label(&settings))
                    .flatten(),
                problem: None,
            },
            Err(problem) => LiveDictationPreview {
                model_name: None,
                phrase_mode: false,
                model_translates: false,
                provider: None,
                problem: Some(problem.into()),
            },
        }
    }

    /// Starts a session with the current settings, unless one is running.
    /// Failures are reported through the status and a notice.
    pub fn start(self: &Arc<Self>) {
        let settings = get_settings(&self.app);
        let plan = self.plan(&settings);
        let status = {
            let mut inner = self.lock();
            if matches!(
                inner.status.state,
                LiveDictationState::Starting | LiveDictationState::Listening
            ) {
                return;
            }
            inner.generation += 1;
            inner.partial = LiveDictationPartial::default();
            match plan {
                Err(problem) => {
                    inner.status = LiveDictationStatus {
                        error: Some(LiveDictationError {
                            code: problem.into(),
                            detail: None,
                        }),
                        ..Default::default()
                    };
                }
                Ok(plan) => {
                    inner.status = LiveDictationStatus {
                        state: LiveDictationState::Starting,
                        model_name: Some(plan.model_name.clone()),
                        phrase_mode: plan.phrase_mode,
                        ..Default::default()
                    };
                    inner.model_id = Some(plan.model_id.clone());
                    let (control, messages) = mpsc::channel();
                    inner.control = Some(control.clone());
                    let stop = Arc::new(AtomicBool::new(false));
                    inner.stop = Arc::clone(&stop);
                    // A session still shutting down finishes first.
                    let previous = inner.thread.take();
                    let manager = Arc::clone(self);
                    let generation = inner.generation;
                    let spawned =
                        thread::Builder::new()
                            .name("live-dictation".into())
                            .spawn(move || {
                                if let Some(previous) = previous {
                                    let _ = previous.join();
                                }
                                let result = session::run(
                                    &manager, generation, plan, settings, stop, control, messages,
                                );
                                manager.finish(generation, result);
                            });
                    match spawned {
                        Ok(handle) => inner.thread = Some(handle),
                        Err(e) => {
                            inner.control = None;
                            inner.status = LiveDictationStatus {
                                error: Some(LiveDictationError {
                                    code: LiveDictationErrorCode::EngineFailed,
                                    detail: Some(e.to_string()),
                                }),
                                ..Default::default()
                            };
                        }
                    }
                }
            }
            inner.status.clone()
        };
        self.publish_status(&status);
        match &status.error {
            Some(error) => self.raise_failure(error),
            None => notices::clear(&self.app, NoticeSource::Live),
        }
    }

    pub fn stop(&self) {
        let status = {
            let mut inner = self.lock();
            let Some(control) = inner.control.take() else {
                return;
            };
            inner.stop.store(true, Ordering::Release);
            // Wakes a session that is waiting for audio.
            let _ = control.send(Message::Stop);
            inner.status.state = LiveDictationState::Stopping;
            inner.status.behind = false;
            inner.status.clone()
        };
        self.publish_status(&status);
    }

    /// Applies changed settings to a running session.
    pub fn restart_if_running(self: &Arc<Self>) {
        if self.is_running() {
            self.stop();
            self.start();
        }
    }

    /// Stops a session using `model_id` and waits for it to let go of the
    /// model's file.
    pub fn release_model(&self, model_id: &str) {
        if self.lock().model_id.as_deref() != Some(model_id) {
            return;
        }
        self.stop();
        let thread = self.lock().thread.take();
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }

    pub fn clear(&self) {
        {
            let mut inner = self.lock();
            inner.lines.clear();
        }
        let _ = LiveDictationCleared {}.emit(&self.app);
    }

    fn publish_status(&self, status: &LiveDictationStatus) {
        if let Err(e) = status.emit(&self.app) {
            warn!("Failed to emit the Live Dictation status: {e}");
        }
        crate::tray::update_tray_menu(&self.app);
    }

    fn raise_failure(&self, error: &LiveDictationError) {
        error!(
            "Live Dictation failed: {:?} {}",
            error.code,
            error.detail.as_deref().unwrap_or_default()
        );
        notices::raise_without_overlay(
            &self.app,
            Notice::new(NoticeCode::LiveDictationFailed, NoticeSource::Live)
                .with_detail(error.detail.clone()),
        );
    }

    /// Changes the status, if `generation` is still the session in charge.
    fn update_status(&self, generation: u64, change: impl FnOnce(&mut LiveDictationStatus)) {
        let status = {
            let mut inner = self.lock();
            // Stopping: nothing but the end of the session changes it.
            if inner.generation != generation || inner.control.is_none() {
                return;
            }
            change(&mut inner.status);
            inner.status.clone()
        };
        self.publish_status(&status);
    }

    fn finish(&self, generation: u64, result: Result<(), LiveDictationError>) {
        info!("Live Dictation session ended");
        let status = {
            let mut inner = self.lock();
            if inner.generation != generation {
                return;
            }
            inner.control = None;
            inner.partial = LiveDictationPartial::default();
            inner.status = LiveDictationStatus {
                error: result.err(),
                ..Default::default()
            };
            inner.status.clone()
        };
        let _ = LiveDictationPartial::default().emit(&self.app);
        let _ = LiveDictationLevel { level: 0.0 }.emit(&self.app);
        self.publish_status(&status);
        if let Some(error) = &status.error {
            self.raise_failure(error);
        }
    }

    fn set_partial(&self, generation: u64, partial: LiveDictationPartial) {
        {
            let mut inner = self.lock();
            if inner.generation != generation {
                return;
            }
            inner.partial = partial.clone();
        }
        let _ = partial.emit(&self.app);
    }

    fn set_level(&self, level: f32) {
        let _ = LiveDictationLevel { level }.emit(&self.app);
    }

    /// Adds a finished line and returns its id.
    fn add_line(&self, text: String, pending: bool) -> u32 {
        let line = {
            let mut inner = self.lock();
            inner.next_line += 1;
            let line = CaptionLine {
                id: inner.next_line,
                time_ms: chrono::Utc::now().timestamp_millis() as f64,
                text,
                translation: None,
                pending,
            };
            inner.lines.push_back(line.clone());
            while inner.lines.len() > MAX_LINES {
                inner.lines.pop_front();
            }
            line
        };
        let id = line.id;
        let _ = LiveDictationLine { line }.emit(&self.app);
        id
    }

    fn set_translation(&self, id: u32, result: Result<String, String>) {
        let (line, first_failure, recovered) = {
            let mut inner = self.lock();
            let was_failing = inner.translation_failing;
            inner.translation_failing = result.is_err();
            let line = inner
                .lines
                .iter_mut()
                .rev()
                .find(|l| l.id == id)
                .map(|line| {
                    line.pending = false;
                    line.translation = result.as_ref().ok().cloned();
                    line.clone()
                });
            (
                line,
                result.as_ref().err().filter(|_| !was_failing).cloned(),
                was_failing && result.is_ok(),
            )
        };
        if let Some(line) = line {
            let _ = LiveDictationLine { line }.emit(&self.app);
        }
        if let Some(detail) = first_failure {
            warn!("Live Dictation translation failed: {detail}");
            notices::raise_without_overlay(
                &self.app,
                Notice::new(NoticeCode::LiveTranslationFailed, NoticeSource::Live)
                    .with_detail(detail),
            );
        }
        if recovered {
            notices::clear_matching(
                &self.app,
                NoticeSource::Live,
                Some(NoticeCode::LiveTranslationFailed),
            );
        }
    }
}
