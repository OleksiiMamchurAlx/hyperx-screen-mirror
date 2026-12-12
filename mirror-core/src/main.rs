use mirror_core::{CaptureAdmission, CaptureResult, MirrorCore, Rgb8};
use std::num::{NonZeroU32, NonZeroUsize};
use std::time::Duration;

const CELLS: usize = 120;
const LEDS: usize = 104;
const INPUT_HZ: u32 = 60;
const SECONDS: u32 = 5;
const OUTPUT_HZ: u32 = 12;

fn main() {
    for (name, moving) in [("STATIC", false), ("MOVING", true)] {
        let updates = simulate(moving);
        println!(
            "{{\"scope\":\"SYNTHETIC\",\"scene\":\"{name}\",\"seconds\":{SECONDS},\"input_frames\":{},\"palette_updates\":{updates},\"output_cap_hz\":{OUTPUT_HZ}}}",
            INPUT_HZ * SECONDS,
        );
    }
    let (attempts, paused, updates) = simulate_failures();
    println!(
        "{{\"scope\":\"SYNTHETIC\",\"scene\":\"PERSISTENT_CAPTURE_FAILURE\",\"attempts_ms\":{attempts:?},\"paused\":{paused},\"palette_updates\":{updates}}}"
    );
}

fn fixture_core() -> MirrorCore {
    MirrorCore::new(
        NonZeroUsize::new(CELLS).unwrap(),
        (0..LEDS).collect(),
        NonZeroU32::new(OUTPUT_HZ).unwrap(),
        3,
    )
    .unwrap()
}

fn simulate(moving: bool) -> usize {
    let mut core = fixture_core();
    let period = core.period();
    let mut next_tick = Duration::ZERO;
    let mut updates = 0;
    for frame in 0..(INPUT_HZ * SECONDS) {
        let time = Duration::from_nanos(u64::from(frame) * 1_000_000_000 / u64::from(INPUT_HZ));
        while next_tick < time {
            updates += usize::from(core.poll(next_tick).unwrap().is_some());
            next_tick += period;
        }
        let phase = if moving { frame as u8 } else { 0 };
        let cells: [Rgb8; CELLS] =
            std::array::from_fn(|cell| Rgb8((cell as u8).wrapping_add(phase), 25, 105));
        let CaptureAdmission::Started(ticket) = core.begin_capture(time).unwrap() else {
            panic!("a successful synthetic capture must be admitted");
        };
        core.complete_capture(time, ticket, CaptureResult::Frame(&cells))
            .unwrap();
        if next_tick == time {
            updates += usize::from(core.poll(next_tick).unwrap().is_some());
            next_tick += period;
        }
    }
    while next_tick < Duration::from_secs(u64::from(SECONDS)) {
        updates += usize::from(core.poll(next_tick).unwrap().is_some());
        next_tick += period;
    }
    updates
}

fn simulate_failures() -> (Vec<u64>, bool, usize) {
    let mut core = fixture_core();
    let mut attempts = Vec::new();
    let mut updates = 0;
    for tick_ms in (0..=1000).step_by(5) {
        let time = Duration::from_millis(tick_ms);
        if let CaptureAdmission::Started(ticket) = core.begin_capture(time).unwrap() {
            attempts.push(tick_ms);
            core.complete_capture(time, ticket, CaptureResult::Failed)
                .unwrap();
        }
        updates += usize::from(core.poll(time).unwrap().is_some());
    }
    let paused = core.begin_capture(Duration::from_secs(2)).unwrap() == CaptureAdmission::Paused;
    (attempts, paused, updates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_and_moving_sixty_hertz_fixtures() {
        assert_eq!(simulate(false), 1);
        assert_eq!(simulate(true), (OUTPUT_HZ * SECONDS) as usize);
    }

    #[test]
    fn persistent_failure_admits_three_attempts_without_palette_updates() {
        assert_eq!(simulate_failures(), (vec![0, 125, 375], true, 0));
    }
}
