use hyperx_usb_output::{Frame, LED_POSITIONS, LiveOutput, REPORTS_PER_FRAME};
use mirror_core::Rgb8;
use std::io;
use std::time::{Duration, Instant};

const MAX_BRIGHTNESS: u16 = 64;
const WRITES_PER_CAPTURED_COLOR: usize = 3;
const WRITE_PERIOD: Duration = Duration::from_millis(125);
const SMOKE_BUDGET: Duration = Duration::from_secs(5);

pub struct UsbReceipt {
    pub frames: usize,
    pub feature_reports: usize,
}

pub fn generated_smoke(palette: &[Rgb8; crate::capture::CELL_COUNT]) -> io::Result<UsbReceipt> {
    crate::stage("HID_OPEN_BEGIN")?;
    let mut output = LiveOutput::open_exclusive()?;
    crate::stage("HID_OPEN_COMPLETED")?;
    let deadline = Instant::now() + SMOKE_BUDGET;
    let mut frames = 0;
    let mut last_write: Option<Instant> = None;
    for frame in uniform_frames(palette) {
        if let Some(previous) = last_write {
            let earliest = previous + WRITE_PERIOD;
            std::thread::sleep(earliest.saturating_duration_since(Instant::now()));
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "generated RGB smoke exceeded its write budget",
            ));
        }
        output.ensure_known_controllers_closed()?;
        last_write = Some(Instant::now());
        crate::stage(&format!("HID_FRAME_{}_BEGIN", frames + 1))?;
        output.send_frame(&frame, deadline)?;
        frames += 1;
        crate::stage(&format!("HID_FRAME_{frames}_COMPLETED"))?;
    }
    drop(output);
    crate::stage("HID_SESSION_CLOSED")?;
    Ok(UsbReceipt {
        frames,
        feature_reports: frames * REPORTS_PER_FRAME,
    })
}

fn uniform_frames(palette: &[Rgb8]) -> impl Iterator<Item = Frame> + '_ {
    palette
        .iter()
        .copied()
        .flat_map(|color| std::iter::repeat_n(uniform_frame(color), WRITES_PER_CAPTURED_COLOR))
}

fn uniform_frame(Rgb8(red, green, blue): Rgb8) -> Frame {
    let rgb =
        [red, green, blue].map(|value| ((u16::from(value) * MAX_BRIGHTNESS + 127) / 255) as u8);
    [rgb; LED_POSITIONS]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_smoke_expands_each_color_to_every_slot_and_caps_brightness() {
        let palette = [Rgb8(255, 128, 0), Rgb8(0, 0, 255)];
        let frames: Vec<_> = uniform_frames(&palette).collect();
        assert_eq!(frames.len(), 6);
        assert_eq!(frames[..3], [[[64, 32, 0]; LED_POSITIONS]; 3]);
        assert_eq!(frames[3..], [[[0, 0, 64]; LED_POSITIONS]; 3]);
    }

    #[test]
    fn eight_captured_colors_plan_twenty_four_frames_and_240_reports() {
        let palette = [Rgb8(200, 0, 0); crate::capture::CELL_COUNT];
        let planned = uniform_frames(&palette).count();
        assert_eq!(planned, 24);
        assert_eq!(planned * REPORTS_PER_FRAME, 240);
        assert!(WRITE_PERIOD * (planned as u32 - 1) < SMOKE_BUDGET);
    }
}
