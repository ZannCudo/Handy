//! The default output device's volume: one level per channel (or a single
//! master level), each in `0.0..=1.0`. Like the mute switch, this fails
//! silently where unsupported; `get` returns `None` so nothing is changed.

#[cfg(target_os = "windows")]
fn endpoint_volume() -> Option<windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume> {
    use windows::Win32::{
        Media::Audio::{
            eMultimedia, eRender, Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator,
            MMDeviceEnumerator,
        },
        System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED},
    };

    // SAFETY: plain COM calls; CoInitializeEx is a no-op if already initialized.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        devices
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .ok()?
            .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
            .ok()
    }
}

/// The master volume; Windows keeps the channel balance itself.
#[cfg(target_os = "windows")]
pub fn get() -> Option<Vec<f32>> {
    let volume = endpoint_volume()?;
    // SAFETY: a COM call on a live interface.
    unsafe { volume.GetMasterVolumeLevelScalar() }
        .ok()
        .map(|level| vec![level])
}

#[cfg(target_os = "windows")]
pub fn set(levels: &[f32]) {
    if let (Some(volume), Some(&level)) = (endpoint_volume(), levels.first()) {
        // SAFETY: a COM call on a live interface; a null event context is allowed.
        let _ = unsafe { volume.SetMasterVolumeLevelScalar(level, std::ptr::null()) };
    }
}

#[cfg(target_os = "macos")]
fn osascript(script: &str) -> Option<String> {
    let out = std::process::Command::new("osascript")
        .args(["-e", script])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(target_os = "macos")]
pub fn get() -> Option<Vec<f32>> {
    // Prints "missing value" for devices without a volume control (e.g. HDMI).
    let percent: f32 = osascript("output volume of (get volume settings)")?
        .parse()
        .ok()?;
    Some(vec![percent / 100.0])
}

#[cfg(target_os = "macos")]
pub fn set(levels: &[f32]) {
    if let Some(level) = levels.first() {
        let percent = (level * 100.0).round();
        let _ = osascript(&format!("set volume output volume {percent}"));
    }
}

/// `LC_ALL=C` keeps the output parseable on localized systems.
#[cfg(target_os = "linux")]
fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(program)
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Same backends, in the same order, as the mute switch.
#[cfg(target_os = "linux")]
pub fn get() -> Option<Vec<f32>> {
    run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .and_then(|out| parse_wpctl(&out))
        .or_else(|| {
            run("pactl", &["get-sink-volume", "@DEFAULT_SINK@"]).and_then(|out| parse_pactl(&out))
        })
        .or_else(|| run("amixer", &["get", "Master"]).and_then(|out| parse_amixer(&out)))
}

#[cfg(target_os = "linux")]
pub fn set(levels: &[f32]) {
    if levels.is_empty() {
        return;
    }

    // wpctl takes one level for the sink and keeps the balance itself.
    let loudest = levels.iter().copied().fold(0.0_f32, f32::max);
    let level = format!("{loudest:.2}");
    if run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &level]).is_some() {
        return;
    }

    // PulseAudio raw values (65536 = 100%), one per channel.
    let raw: Vec<String> = levels
        .iter()
        .map(|v| format!("{}", (v * 65536.0).round() as u32))
        .collect();
    let mut args = vec!["set-sink-volume", "@DEFAULT_SINK@"];
    args.extend(raw.iter().map(String::as_str));
    if run("pactl", &args).is_some() {
        return;
    }

    let percents: Vec<String> = levels
        .iter()
        .map(|v| format!("{}%", (v * 100.0).round()))
        .collect();
    let _ = run("amixer", &["set", "Master", &percents.join(",")]);
}

/// `Volume: 0.40` or `Volume: 0.40 [MUTED]`
#[cfg(target_os = "linux")]
fn parse_wpctl(out: &str) -> Option<Vec<f32>> {
    let level = out.strip_prefix("Volume:")?.split_whitespace().next()?;
    Some(vec![level.parse().ok()?])
}

/// `Volume: front-left: 26214 /  40% / -23.88 dB,   front-right: ...`
#[cfg(target_os = "linux")]
fn parse_pactl(out: &str) -> Option<Vec<f32>> {
    let line = out.lines().find(|line| line.starts_with("Volume:"))?;
    let levels: Vec<f32> = line
        .split(',')
        .filter_map(|channel| {
            let before_slash = channel.split('/').next()?;
            let raw: u32 = before_slash.split_whitespace().last()?.parse().ok()?;
            Some(raw as f32 / 65536.0)
        })
        .collect();
    (!levels.is_empty()).then_some(levels)
}

/// `  Front Left: Playback 55 [63%] [-24.00dB] [on]`
#[cfg(target_os = "linux")]
fn parse_amixer(out: &str) -> Option<Vec<f32>> {
    let levels: Vec<f32> = out
        .lines()
        .filter(|line| line.contains("Playback"))
        .filter_map(|line| {
            let percent = line.split('[').nth(1)?.split_once("%]")?.0;
            Some(percent.parse::<f32>().ok()? / 100.0)
        })
        .collect();
    (!levels.is_empty()).then_some(levels)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn parses_each_backend() {
        assert_eq!(parse_wpctl("Volume: 0.40\n"), Some(vec![0.4]));
        assert_eq!(parse_wpctl("Volume: 1.00 [MUTED]\n"), Some(vec![1.0]));

        let pactl = "Volume: front-left: 32768 /  50% / -18.06 dB,   front-right: 16384 /  25% / -36.12 dB\n        balance -0.50\n";
        assert_eq!(parse_pactl(pactl), Some(vec![0.5, 0.25]));

        let amixer = "Simple mixer control 'Master',0\n  Playback channels: Front Left - Front Right\n  Limits: Playback 0 - 87\n  Front Left: Playback 55 [63%] [-24.00dB] [on]\n  Front Right: Playback 44 [50%] [-32.25dB] [on]\n";
        assert_eq!(parse_amixer(amixer), Some(vec![0.63, 0.5]));
    }
}
