use std::num::{NonZeroU32, NonZeroUsize};
use std::time::Duration;

const MAX_PALETTE_HZ: u32 = 12;
const NANOS_PER_SECOND: u64 = 1_000_000_000;
const FIRST_RETRY_DELAY: Duration = Duration::from_millis(125);
const SECOND_RETRY_DELAY: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Rgb8(pub u8, pub u8, pub u8);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MirrorError {
    InvalidLayout,
    RateAboveLimit,
    FrameSize,
    NonMonotonicTime,
    StaleCapture,
    CaptureIdsExhausted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CaptureTicket(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaptureAdmission {
    Started(CaptureTicket),
    InFlight,
    RetryAt(Duration),
    Paused,
}

pub enum CaptureResult<'a> {
    Frame(&'a [Rgb8]),
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaptureOutcome {
    FrameQueued,
    RetryAt(Duration),
    Paused,
}

#[derive(Clone, Copy)]
enum CaptureAttempt {
    First,
    FirstRetry,
    SecondRetry,
}

#[derive(Clone, Copy)]
enum CaptureState {
    Ready,
    InFlight(CaptureTicket, CaptureAttempt),
    Backoff(Duration, CaptureAttempt),
    Paused,
}

pub struct MirrorCore {
    source_cells: usize,
    led_cells: Vec<usize>,
    period: Duration,
    deadband: u8,
    latest: Vec<Rgb8>,
    pending: bool,
    previous_observation: Option<Duration>,
    previous_evaluation: Option<Duration>,
    sent: Vec<Rgb8>,
    scratch: Vec<Rgb8>,
    has_sent: bool,
    capture: CaptureState,
    next_ticket: u64,
}

impl MirrorCore {
    pub fn new(
        source_cells: NonZeroUsize,
        led_cells: Vec<usize>,
        updates_per_second: NonZeroU32,
        deadband: u8,
    ) -> Result<Self, MirrorError> {
        let source_cells = source_cells.get();
        if led_cells.is_empty() || led_cells.iter().any(|&cell| cell >= source_cells) {
            return Err(MirrorError::InvalidLayout);
        }
        if updates_per_second.get() > MAX_PALETTE_HZ {
            return Err(MirrorError::RateAboveLimit);
        }
        let period =
            Duration::from_nanos(NANOS_PER_SECOND.div_ceil(u64::from(updates_per_second.get())));
        let led_count = led_cells.len();
        Ok(Self {
            source_cells,
            led_cells,
            period,
            deadband,
            latest: vec![Rgb8::default(); source_cells],
            pending: false,
            previous_observation: None,
            previous_evaluation: None,
            sent: vec![Rgb8::default(); led_count],
            scratch: vec![Rgb8::default(); led_count],
            has_sent: false,
            capture: CaptureState::Ready,
            next_ticket: 0,
        })
    }

    pub fn period(&self) -> Duration {
        self.period
    }

    /// Reserve one acquisition before starting work on the capture device.
    pub fn begin_capture(&mut self, elapsed: Duration) -> Result<CaptureAdmission, MirrorError> {
        self.observe(elapsed)?;
        let attempt = match self.capture {
            CaptureState::Ready => CaptureAttempt::First,
            CaptureState::InFlight(..) => return Ok(CaptureAdmission::InFlight),
            CaptureState::Backoff(deadline, _) if elapsed < deadline => {
                return Ok(CaptureAdmission::RetryAt(deadline));
            }
            CaptureState::Backoff(_, attempt) => attempt,
            CaptureState::Paused => return Ok(CaptureAdmission::Paused),
        };
        self.next_ticket = self
            .next_ticket
            .checked_add(1)
            .ok_or(MirrorError::CaptureIdsExhausted)?;
        let ticket = CaptureTicket(self.next_ticket);
        self.capture = CaptureState::InFlight(ticket, attempt);
        Ok(CaptureAdmission::Started(ticket))
    }

    pub fn complete_capture(
        &mut self,
        elapsed: Duration,
        ticket: CaptureTicket,
        result: CaptureResult<'_>,
    ) -> Result<CaptureOutcome, MirrorError> {
        let CaptureState::InFlight(active, attempt) = self.capture else {
            return Err(MirrorError::StaleCapture);
        };
        if active != ticket {
            return Err(MirrorError::StaleCapture);
        }
        self.observe(elapsed)?;
        if let CaptureResult::Frame(cells) = result
            && self.submit(cells).is_ok()
        {
            self.capture = CaptureState::Ready;
            return Ok(CaptureOutcome::FrameQueued);
        }

        self.pending = false;
        let next_retry = match attempt {
            CaptureAttempt::First => Some((FIRST_RETRY_DELAY, CaptureAttempt::FirstRetry)),
            CaptureAttempt::FirstRetry => Some((SECOND_RETRY_DELAY, CaptureAttempt::SecondRetry)),
            CaptureAttempt::SecondRetry => None,
        };
        if let Some((delay, retry_attempt)) = next_retry
            && let Some(deadline) = elapsed.checked_add(delay)
        {
            self.capture = CaptureState::Backoff(deadline, retry_attempt);
            return Ok(CaptureOutcome::RetryAt(deadline));
        }
        self.capture = CaptureState::Paused;
        Ok(CaptureOutcome::Paused)
    }

    /// Call after an explicit restart or a change of the selected source.
    pub fn reset_capture(&mut self, elapsed: Duration) -> Result<(), MirrorError> {
        self.observe(elapsed)?;
        self.pending = false;
        self.capture = CaptureState::Ready;
        Ok(())
    }

    fn submit(&mut self, cells: &[Rgb8]) -> Result<(), MirrorError> {
        if cells.len() != self.source_cells {
            return Err(MirrorError::FrameSize);
        }
        self.latest.copy_from_slice(cells);
        self.pending = true;
        Ok(())
    }

    /// Evaluate at most one frame per configured period on a monotonic clock.
    pub fn poll(&mut self, elapsed: Duration) -> Result<Option<&[Rgb8]>, MirrorError> {
        self.observe(elapsed)?;
        if self
            .previous_evaluation
            .is_some_and(|last| elapsed - last < self.period)
        {
            return Ok(None);
        }
        if !std::mem::take(&mut self.pending) {
            return Ok(None);
        }
        self.previous_evaluation = Some(elapsed);
        for (color, &cell) in self.scratch.iter_mut().zip(&self.led_cells) {
            *color = self.latest[cell];
        }
        if self.has_sent
            && !self
                .sent
                .iter()
                .zip(&self.scratch)
                .any(|(old, new)| old.differs(*new, self.deadband))
        {
            return Ok(None);
        }

        std::mem::swap(&mut self.sent, &mut self.scratch);
        self.has_sent = true;
        Ok(Some(&self.sent))
    }

    fn observe(&mut self, elapsed: Duration) -> Result<(), MirrorError> {
        if self.previous_observation.is_some_and(|last| elapsed < last) {
            return Err(MirrorError::NonMonotonicTime);
        }
        self.previous_observation = Some(elapsed);
        Ok(())
    }
}

impl Rgb8 {
    fn differs(self, other: Self, deadband: u8) -> bool {
        self.0.abs_diff(other.0) > deadband
            || self.1.abs_diff(other.1) > deadband
            || self.2.abs_diff(other.2) > deadband
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn core() -> MirrorCore {
        MirrorCore::new(
            NonZeroUsize::new(2).unwrap(),
            vec![1, 0],
            NonZeroU32::new(12).unwrap(),
            3,
        )
        .unwrap()
    }

    fn start(core: &mut MirrorCore, time: Duration) -> CaptureTicket {
        match core.begin_capture(time).unwrap() {
            CaptureAdmission::Started(ticket) => ticket,
            outcome => panic!("expected capture admission, got {outcome:?}"),
        }
    }

    fn fail(core: &mut MirrorCore, time: Duration) -> CaptureOutcome {
        let ticket = start(core, time);
        core.complete_capture(time, ticket, CaptureResult::Failed)
            .unwrap()
    }

    #[test]
    fn maps_cells_and_coalesces_into_latest_frame() {
        let mut core = core();
        let red = Rgb8(255, 0, 0);
        let green = Rgb8(0, 255, 0);
        let blue = Rgb8(0, 0, 255);
        core.submit(&[red, green]).unwrap();
        assert_eq!(core.poll(Duration::ZERO).unwrap(), Some(&[green, red][..]));
        core.submit(&[green, blue]).unwrap();
        core.submit(&[blue, red]).unwrap();
        let period = core.period();
        assert_eq!(core.poll(period - Duration::from_nanos(1)).unwrap(), None);
        assert_eq!(core.poll(period).unwrap(), Some(&[red, blue][..]));
        assert_eq!(core.poll(period * 2).unwrap(), None);
    }

    #[test]
    fn bounds_evaluation_and_compares_to_last_published_palette() {
        let mut core = core();
        let period = core.period();
        core.submit(&[Rgb8::default(); 2]).unwrap();
        assert!(core.poll(Duration::ZERO).unwrap().is_some());
        core.submit(&[Rgb8(0, 0, 3); 2]).unwrap();
        assert_eq!(core.poll(period).unwrap(), None);
        core.submit(&[Rgb8(0, 0, 4); 2]).unwrap();
        assert_eq!(core.poll(period + Duration::from_nanos(1)).unwrap(), None);
        assert_eq!(
            core.poll(period * 2).unwrap(),
            Some(&[Rgb8(0, 0, 4); 2][..])
        );
    }

    #[test]
    fn rejects_invalid_frame_and_clock_without_dropping_pending_frame() {
        let mut core = core();
        let period = core.period();
        core.submit(&[Rgb8::default(); 2]).unwrap();
        assert!(core.poll(period).unwrap().is_some());
        core.submit(&[Rgb8(20, 20, 20); 2]).unwrap();
        assert_eq!(core.submit(&[]), Err(MirrorError::FrameSize));
        assert_eq!(
            core.poll(Duration::ZERO),
            Err(MirrorError::NonMonotonicTime)
        );
        assert_eq!(
            core.poll(period * 2).unwrap(),
            Some(&[Rgb8(20, 20, 20); 2][..])
        );
    }

    #[test]
    fn rejects_bad_layout_and_rates_above_twelve() {
        let cells = NonZeroUsize::new(2).unwrap();
        let twelve = NonZeroU32::new(12).unwrap();
        assert!(matches!(
            MirrorCore::new(cells, vec![2], twelve, 0),
            Err(MirrorError::InvalidLayout)
        ));
        assert!(matches!(
            MirrorCore::new(cells, vec![1], NonZeroU32::new(13).unwrap(), 0),
            Err(MirrorError::RateAboveLimit)
        ));
    }

    #[test]
    fn pauses_after_two_delayed_retries_until_reset() {
        let mut core = core();
        let first = Duration::ZERO;
        let second = Duration::from_millis(125);
        let third = Duration::from_millis(375);
        assert_eq!(fail(&mut core, first), CaptureOutcome::RetryAt(second));
        assert_eq!(
            core.begin_capture(second - Duration::from_millis(1))
                .unwrap(),
            CaptureAdmission::RetryAt(second)
        );
        assert_eq!(fail(&mut core, second), CaptureOutcome::RetryAt(third));
        assert_eq!(
            core.begin_capture(third - Duration::from_millis(1))
                .unwrap(),
            CaptureAdmission::RetryAt(third)
        );
        assert_eq!(fail(&mut core, third), CaptureOutcome::Paused);
        assert_eq!(
            core.begin_capture(Duration::from_secs(30)).unwrap(),
            CaptureAdmission::Paused
        );
        core.reset_capture(Duration::from_secs(30)).unwrap();
        start(&mut core, Duration::from_secs(30));
    }

    #[test]
    fn capture_success_resets_count_and_failure_discards_pending_palette() {
        let mut core = core();
        let period = core.period();
        let dark = [Rgb8::default(); 2];
        let red = [Rgb8(255, 0, 0); 2];
        let initial = start(&mut core, Duration::ZERO);
        assert_eq!(
            core.complete_capture(Duration::ZERO, initial, CaptureResult::Frame(&dark)),
            Ok(CaptureOutcome::FrameQueued)
        );
        assert_eq!(core.poll(Duration::ZERO).unwrap(), Some(&dark[..]));
        let pending = start(&mut core, Duration::ZERO);
        assert_eq!(
            core.complete_capture(Duration::ZERO, pending, CaptureResult::Frame(&red)),
            Ok(CaptureOutcome::FrameQueued)
        );
        assert_eq!(
            fail(&mut core, Duration::ZERO),
            CaptureOutcome::RetryAt(FIRST_RETRY_DELAY)
        );
        assert_eq!(core.poll(period).unwrap(), None);

        let retry = start(&mut core, FIRST_RETRY_DELAY);
        assert_eq!(
            core.complete_capture(FIRST_RETRY_DELAY, retry, CaptureResult::Frame(&dark)),
            Ok(CaptureOutcome::FrameQueued)
        );
        assert_eq!(core.poll(FIRST_RETRY_DELAY).unwrap(), None);
        assert_eq!(
            fail(&mut core, FIRST_RETRY_DELAY),
            CaptureOutcome::RetryAt(FIRST_RETRY_DELAY * 2)
        );
    }

    #[test]
    fn reset_invalidates_an_in_flight_capture() {
        let mut core = core();
        let time = Duration::ZERO;
        let stale = start(&mut core, time);
        assert_eq!(
            core.begin_capture(time).unwrap(),
            CaptureAdmission::InFlight
        );
        core.reset_capture(time).unwrap();
        let active = start(&mut core, time);
        assert_eq!(
            core.complete_capture(time, stale, CaptureResult::Frame(&[Rgb8(255, 0, 0); 2])),
            Err(MirrorError::StaleCapture)
        );
        assert_eq!(core.poll(time).unwrap(), None);
        assert_eq!(
            core.complete_capture(time, active, CaptureResult::Failed),
            Ok(CaptureOutcome::RetryAt(FIRST_RETRY_DELAY))
        );
    }
}
