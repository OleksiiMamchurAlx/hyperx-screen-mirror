#[cfg(not(all(windows, target_arch = "x86_64")))]
compile_error!("hyperx-usb-output requires Windows x64");

use hyperx_usb_output::{LED_POSITIONS, LiveOutput, probe};
use std::io;
use std::time::{Duration, Instant};

fn run() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next();
    if args.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Unexpected argument",
        ));
    }

    match command.as_deref() {
        Some("--probe") => {
            let device = probe()?;
            println!(
                "{{\"status\":\"PROBE_PASS\",\"vid\":\"{:04X}\",\"pid\":\"{:04X}\",\"revision\":\"{:04X}\",\"interface\":\"MI_03\",\"usage_page\":\"{:04X}\",\"usage\":\"{:04X}\",\"feature_bytes\":{},\"hid_writes\":0}}",
                device.vendor,
                device.product,
                device.revision,
                device.usage_page,
                device.usage,
                device.feature_bytes
            );
            Ok(())
        }
        Some("--smoke-volatile-only") => {
            let mut output = LiveOutput::open_exclusive()?;
            let deadline = Instant::now() + Duration::from_secs(4);
            for rgb in [[40, 0, 0], [0, 40, 0], [0, 0, 40]] {
                output.ensure_known_controllers_closed()?;
                let frame = [rgb; LED_POSITIONS];
                for _ in 0..8 {
                    output.send_frame(&frame, deadline)?;
                    std::thread::sleep(Duration::from_millis(40));
                }
            }
            drop(output);
            println!(
                "{{\"status\":\"VOLATILE_SMOKE_SUBMITTED\",\"frames\":24,\"feature_reports\":240,\"persistent_commands\":0,\"visual_verification\":\"REQUIRED\"}}"
            );
            Ok(())
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Usage: hyperx-usb-output --probe | --smoke-volatile-only",
        )),
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("HyperX USB output stopped: {error}");
        std::process::exit(2);
    }
}
