//! Audio capture for Live Dictation: what an output device plays (loopback),
//! or a microphone.
//!
//! - Windows: WASAPI loopback, which CPAL turns on for a render device.
//! - macOS: a CoreAudio process tap (macOS 14.6+), also through CPAL.
//! - Linux: the PulseAudio / pipewire-pulse monitor source of a sink, which is
//!   an ordinary input to handy-recorder.
//!
//! Every path delivers mono `f32` blocks, at [`Capture::sample_rate`].

use anyhow::{anyhow, Result};
use cpal::traits::{DeviceTrait, HostTrait};
use handy_recorder::{AudioChunk, Recorder, RecorderConfig, Sink};
use serde::Serialize;
use specta::Type;
use std::sync::Arc;

use super::segmenter::SAMPLE_RATE;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum AudioSourceKind {
    Output,
    Input,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct AudioSource {
    /// Saved as `LiveDictationSettings::source_id`.
    pub id: String,
    pub name: String,
    pub kind: AudioSourceKind,
    pub is_default: bool,
}

/// What a capture reports, on its own thread.
pub enum CaptureEvent {
    Audio(Vec<f32>),
    /// The capture is over; open a new one to carry on.
    Failed(String),
}

pub type CaptureCallback = Arc<dyn Fn(CaptureEvent) + Send + Sync + 'static>;

const OUTPUT_PREFIX: &str = "output:";
const INPUT_PREFIX: &str = "input:";

/// An open capture; dropping it stops it.
pub struct Capture {
    _stream: Stream,
    pub name: String,
    /// The device actually opened, to notice the default changing.
    pub device_id: String,
    pub sample_rate: u32,
}

/// Held only to keep the capture running.
#[allow(dead_code)]
enum Stream {
    Cpal(cpal::Stream),
    Recorder(Box<Recorder<CallbackSink>>),
}

struct CallbackSink(CaptureCallback);

impl Sink for CallbackSink {
    fn process_chunk(&mut self, chunk: AudioChunk<'_>) {
        let real = chunk.valid_frames * chunk.channels as usize;
        (self.0)(CaptureEvent::Audio(chunk.samples[..real].to_vec()));
    }
}

/// Every device Live Dictation can listen to, outputs first.
pub fn list_sources() -> Result<Vec<AudioSource>> {
    let mut sources = list_outputs().unwrap_or_else(|e| {
        log::warn!("Failed to list output devices for Live Dictation: {e:#}");
        Vec::new()
    });
    match handy_recorder::list_input_devices() {
        Ok(devices) => {
            sources.extend(
                devices
                    .into_iter()
                    .filter(|d| !d.is_monitor)
                    .map(|d| AudioSource {
                        id: format!("{INPUT_PREFIX}{}", d.id),
                        name: d.name,
                        kind: AudioSourceKind::Input,
                        is_default: d.is_default,
                    }),
            )
        }
        Err(e) => log::warn!("Failed to list microphones for Live Dictation: {e}"),
    }
    Ok(sources)
}

/// Opens `source_id`, or the default output for `None`, and starts capturing.
pub fn open(source_id: Option<&str>, callback: CaptureCallback) -> Result<Capture> {
    let id = match source_id {
        Some(id) => id.to_string(),
        None => {
            default_output_source().ok_or_else(|| anyhow!("No default output device was found"))?
        }
    };
    if let Some(device) = id.strip_prefix(INPUT_PREFIX) {
        open_recorder(&id, device, callback)
    } else if let Some(device) = id.strip_prefix(OUTPUT_PREFIX) {
        open_output(&id, device, callback)
    } else {
        Err(anyhow!("Unknown audio source: {id}"))
    }
}

fn open_recorder(source_id: &str, device: &str, callback: CaptureCallback) -> Result<Capture> {
    let config = RecorderConfig {
        device: Some(device.to_string()),
        ..RecorderConfig::speech()
    };
    let on_failure = Arc::clone(&callback);
    let recorder = Recorder::open_with_failure_handler(config, move |error| {
        on_failure(CaptureEvent::Failed(error.to_string()))
    })?;
    let name = recorder.info().device.name.clone();
    recorder
        .start(CallbackSink(callback))
        .map_err(|e| anyhow!(e.error.to_string()))?;
    Ok(Capture {
        _stream: Stream::Recorder(Box::new(recorder)),
        name: monitor_name(&name).to_string(),
        device_id: source_id.to_string(),
        sample_rate: SAMPLE_RATE as u32,
    })
}

/// PulseAudio calls a sink's capture "Monitor of <sink>".
fn monitor_name(name: &str) -> &str {
    name.strip_prefix("Monitor of ").unwrap_or(name)
}

// ───────────────────────────── Linux ─────────────────────────────

#[cfg(target_os = "linux")]
fn list_outputs() -> Result<Vec<AudioSource>> {
    let default = default_output_source();
    Ok(handy_recorder::list_input_devices()?
        .into_iter()
        .filter(|d| d.is_monitor)
        .map(|d| {
            let id = format!("{OUTPUT_PREFIX}{}", d.id);
            AudioSource {
                is_default: default.as_deref() == Some(id.as_str()),
                id,
                name: monitor_name(&d.name).to_string(),
                kind: AudioSourceKind::Output,
            }
        })
        .collect())
}

/// The monitor of the default sink.
#[cfg(target_os = "linux")]
pub fn default_output_source() -> Option<String> {
    let sink = cpal::default_host().default_output_device()?.id().ok()?;
    Some(format!("{OUTPUT_PREFIX}{sink}.monitor"))
}

#[cfg(target_os = "linux")]
fn open_output(source_id: &str, device: &str, callback: CaptureCallback) -> Result<Capture> {
    open_recorder(source_id, device, callback)
}

// ─────────────────────── Windows and macOS ───────────────────────

/// CoreAudio process taps, which loopback capture uses, need macOS 14.6.
/// Below that the call doesn't exist at all, so it must not be reached.
#[cfg(target_os = "macos")]
fn loopback_supported() -> bool {
    matches!(
        tauri_plugin_os::version(),
        tauri_plugin_os::Version::Semantic(major, minor, _)
            if major > 14 || (major == 14 && minor >= 6)
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn loopback_supported() -> bool {
    true
}

#[cfg(not(target_os = "linux"))]
fn list_outputs() -> Result<Vec<AudioSource>> {
    if !loopback_supported() {
        return Ok(Vec::new());
    }
    let host = cpal::default_host();
    let default = default_output_source();
    Ok(host
        .output_devices()?
        .filter(can_tap)
        .filter_map(|device| {
            let id = format!("{OUTPUT_PREFIX}{}", device.id().ok()?);
            Some(AudioSource {
                is_default: default.as_deref() == Some(id.as_str()),
                id,
                name: device.description().ok()?.name().to_owned(),
                kind: AudioSourceKind::Output,
            })
        })
        .collect())
}

/// CPAL records a macOS device that has inputs from those inputs, not from
/// what it plays, so such a device can't be offered as an output.
#[cfg(target_os = "macos")]
fn can_tap(device: &cpal::Device) -> bool {
    !device.supports_input()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn can_tap(_device: &cpal::Device) -> bool {
    true
}

#[cfg(not(target_os = "linux"))]
pub fn default_output_source() -> Option<String> {
    let device = cpal::default_host().default_output_device()?;
    Some(format!("{OUTPUT_PREFIX}{}", device.id().ok()?))
}

#[cfg(not(target_os = "linux"))]
fn open_output(source_id: &str, device_id: &str, callback: CaptureCallback) -> Result<Capture> {
    use cpal::traits::StreamTrait;
    use cpal::SampleFormat;

    if !loopback_supported() {
        return Err(anyhow!("Capturing system audio needs macOS 14.6 or newer"));
    }
    let host = cpal::default_host();
    let device = host
        .output_devices()?
        .find(|d| d.id().is_ok_and(|id| id.to_string() == device_id))
        .ok_or_else(|| anyhow!("The output device is not connected"))?;
    if !can_tap(&device) {
        return Err(anyhow!(
            "This device also has a microphone, so macOS can't capture what it plays. \
             Choose a different output device."
        ));
    }
    let name = device.description()?.name().to_owned();
    // Loopback runs at the device's playback format.
    let supported = device.default_output_config()?;
    let config = supported.config();
    let channels = config.channels as usize;

    let stream = match supported.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, config, channels, callback)?,
        SampleFormat::I16 => build::<i16>(&device, config, channels, callback)?,
        SampleFormat::I24 => build::<cpal::I24>(&device, config, channels, callback)?,
        SampleFormat::I32 => build::<i32>(&device, config, channels, callback)?,
        SampleFormat::U16 => build::<u16>(&device, config, channels, callback)?,
        other => return Err(anyhow!("Unsupported sample format: {other:?}")),
    };
    stream.play()?;
    Ok(Capture {
        _stream: Stream::Cpal(stream),
        name,
        device_id: source_id.to_string(),
        sample_rate: config.sample_rate,
    })
}

#[cfg(not(target_os = "linux"))]
fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    channels: usize,
    callback: CaptureCallback,
) -> Result<cpal::Stream>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    let on_error = Arc::clone(&callback);
    Ok(device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let mono = downmix(data.iter().map(|&s| cpal::Sample::to_sample(s)), channels);
            callback(CaptureEvent::Audio(mono));
        },
        move |error: cpal::Error| {
            // An overrun loses a moment of audio; the stream carries on.
            if matches!(
                error.kind(),
                cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied
            ) {
                log::debug!("Live Dictation capture: {error}");
            } else {
                on_error(CaptureEvent::Failed(error.to_string()));
            }
        },
        None,
    )?)
}

/// Interleaved frames to mono. Surround speech is in the front channels
/// (left, right, center), and averaging in silent ones would only make it
/// quieter.
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn downmix(samples: impl Iterator<Item = f32>, channels: usize) -> Vec<f32> {
    let channels = channels.max(1);
    let used = channels.min(if channels > 2 { 3 } else { 2 });
    let mut out = Vec::new();
    let mut sum = 0.0;
    for (index, sample) in samples.enumerate() {
        let channel = index % channels;
        if channel < used {
            sum += sample;
        }
        if channel == channels - 1 {
            out.push(sum / used as f32);
            sum = 0.0;
        }
    }
    out
}

// ─────────────────────────── resampling ──────────────────────────

/// Streaming conversion of mono audio to 16 kHz.
pub struct Resampler {
    stage: Option<Stage>,
}

struct Stage {
    resampler: rubato::Fft<f32>,
    pending: Vec<f32>,
    scratch: Vec<f32>,
}

impl Resampler {
    pub fn new(rate: u32) -> Result<Self> {
        use rubato::{Fft, FixedSync, Resampler as _};

        if rate as usize == SAMPLE_RATE {
            return Ok(Self { stage: None });
        }
        let resampler = Fft::<f32>::new(rate as usize, SAMPLE_RATE, 1024, 1, FixedSync::Input)
            .map_err(|e| anyhow!("Failed to set up resampling from {rate} Hz: {e}"))?;
        Ok(Self {
            stage: Some(Stage {
                scratch: vec![0.0; resampler.output_frames_max()],
                pending: Vec::new(),
                resampler,
            }),
        })
    }

    pub fn push(&mut self, samples: Vec<f32>) -> Result<Vec<f32>> {
        use rubato::audioadapter_buffers::direct::InterleavedSlice;
        use rubato::{Indexing, Resampler as _};

        let Some(stage) = &mut self.stage else {
            return Ok(samples);
        };
        stage.pending.extend(samples);
        let mut out = Vec::new();
        let mut taken = 0;
        while stage.pending.len() - taken >= stage.resampler.input_frames_next() {
            let input = InterleavedSlice::new(&stage.pending[..], 1, stage.pending.len())
                .map_err(|e| anyhow!("Failed to resample: {e}"))?;
            let len = stage.scratch.len();
            let mut output = InterleavedSlice::new_mut(&mut stage.scratch[..], 1, len)
                .map_err(|e| anyhow!("Failed to resample: {e}"))?;
            let indexing = Indexing::new().input_offset(taken);
            let (used, produced) = stage
                .resampler
                .process_into_buffer(&input, &mut output, Some(&indexing))
                .map_err(|e| anyhow!("Failed to resample: {e}"))?;
            taken += used;
            out.extend_from_slice(&stage.scratch[..produced]);
        }
        stage.pending.drain(..taken);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_is_averaged() {
        let mono = downmix([1.0, 0.0, 0.5, 0.5].into_iter(), 2);
        assert_eq!(mono, vec![0.5, 0.5]);
    }

    #[test]
    fn surround_uses_the_front_channels() {
        // 5.1: L, R, C, LFE, Ls, Rs
        let mono = downmix([0.3, 0.3, 0.9, 1.0, 1.0, 1.0].into_iter(), 6);
        assert_eq!(mono.len(), 1);
        assert!((mono[0] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn resampling_keeps_duration() {
        let mut resampler = Resampler::new(48_000).unwrap();
        let mut total = 0;
        for _ in 0..100 {
            total += resampler.push(vec![0.1; 480]).unwrap().len();
        }
        // One second in, about one second out, less what is still buffered.
        assert!((15_000..=16_000).contains(&total), "{total}");
    }
}
