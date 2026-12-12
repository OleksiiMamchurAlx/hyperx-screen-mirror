#[cfg(all(windows, target_arch = "x86_64"))]
mod capture;
#[cfg(all(windows, target_arch = "x86_64"))]
mod usb;
#[cfg(all(windows, target_arch = "x86_64"))]
mod win_process;

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::process::ExitCode;

#[derive(Debug, Eq, PartialEq)]
enum Mode {
    GraphicsOnly,
    GeneratedUsbSmoke,
}

fn mode(mut args: impl Iterator<Item = OsString>) -> Result<Mode, &'static str> {
    match (args.next(), args.next()) {
        (None, None) => Ok(Mode::GraphicsOnly),
        (Some(flag), None) if flag == OsStr::new("--usb-generated-smoke") => {
            Ok(Mode::GeneratedUsbSmoke)
        }
        _ => Err("Usage: mirror-graphics-smoke [--usb-generated-smoke]"),
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    stage("PROCESS_ENTERED")?;
    let mode = mode(std::env::args_os().skip(1))?;
    stage(match mode {
        Mode::GraphicsOnly => "GRAPHICS_ONLY_ADMITTED",
        Mode::GeneratedUsbSmoke => "GENERATED_USB_ADMITTED",
    })?;
    win_process::disable_legacy_extension_points()?;
    stage("PROCESS_EXTENSION_POINTS_DISABLED")?;
    let capture = capture::run()?;
    stage("GPU_CAPTURE_COMPLETED")?;
    let conflicting_overlay = win_process::known_overlay_loaded()?;
    let (mode_name, submitted) = match mode {
        Mode::GraphicsOnly => {
            stage("HID_SKIPPED")?;
            ("GRAPHICS_ONLY", None)
        }
        Mode::GeneratedUsbSmoke => {
            if conflicting_overlay {
                return Err("a known conflicting overlay was loaded before the HID branch".into());
            }
            (
                "GENERATED_USB_SUBMITTED",
                Some(usb::generated_smoke(&capture.palette)?),
            )
        }
    };
    let (frames, feature_reports, visual_verification) = submitted
        .map(|receipt| (receipt.frames, receipt.feature_reports, "REQUIRED"))
        .unwrap_or((0, 0, "NOT_APPLICABLE"));
    stage("RECEIPT_BEGIN")?;
    let mut stdout = io::stdout().lock();
    writeln!(
        stdout,
        "{{\"mode\":\"{mode_name}\",\"capture\":\"Windows.Graphics.Capture\",\"target\":\"OWN_GENERATED_WINDOW\",\"gpu_backend\":\"D3D11_HARDWARE_COMPUTE\",\"source_width\":{},\"source_height\":{},\"readback_bytes\":{},\"cells_verified\":{},\"hid_frames_submitted\":{frames},\"hid_feature_reports_submitted\":{feature_reports},\"persistent_commands\":0,\"visual_verification\":\"{visual_verification}\"}}",
        capture.source_width, capture.source_height, capture.readback_bytes, capture.cells_verified
    )?;
    stdout.flush()?;
    stage("RECEIPT_COMPLETED")?;
    Ok(())
}

fn stage(name: &str) -> io::Result<()> {
    let mut stderr = io::stderr().lock();
    writeln!(stderr, "stage={name}")?;
    stderr.flush()
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    stage("PROCESS_ENTERED")?;
    mode(std::env::args_os().skip(1))?;
    Err("The GPU smoke test requires Windows x64.".into())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Mirror smoke stopped: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphics_only_is_the_default_and_writing_requires_a_single_exact_flag() {
        let parse = |args: &[&str]| mode(args.iter().map(OsString::from));
        assert_eq!(parse(&[]), Ok(Mode::GraphicsOnly));
        assert_eq!(
            parse(&["--usb-generated-smoke"]),
            Ok(Mode::GeneratedUsbSmoke)
        );
        assert!(parse(&["--usb"]).is_err());
        assert!(parse(&["--usb-generated-smoke", "extra"]).is_err());
    }
}
