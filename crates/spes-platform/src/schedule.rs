use std::time::{Duration, Instant};

pub const DEFAULT_REFRESH_MILLIHERTZ: u32 = 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FramePacer {
    refresh_millihertz: u32,
    next_deadline: Option<Instant>,
}

impl Default for FramePacer {
    fn default() -> Self {
        Self::new(DEFAULT_REFRESH_MILLIHERTZ)
    }
}

impl FramePacer {
    pub fn new(refresh_millihertz: u32) -> Self {
        assert!(refresh_millihertz > 0, "a display refresh rate is positive");
        Self {
            refresh_millihertz,
            next_deadline: None,
        }
    }

    pub fn refresh_millihertz(&self) -> u32 {
        self.refresh_millihertz
    }

    pub fn period(&self) -> Duration {
        Duration::from_nanos(1_000_000_000_000 / u64::from(self.refresh_millihertz))
    }

    pub fn refresh(&mut self, refresh_millihertz: Option<u32>) {
        let next = refresh_millihertz
            .filter(|rate| *rate > 0)
            .unwrap_or(DEFAULT_REFRESH_MILLIHERTZ);
        if next != self.refresh_millihertz {
            self.refresh_millihertz = next;
            self.next_deadline = None;
        }
    }

    pub fn schedule(&mut self, now: Instant, animating: bool) {
        self.next_deadline = animating.then(|| now + self.period());
    }

    pub fn cancel(&mut self) {
        self.next_deadline = None;
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.next_deadline
    }

    pub fn is_due(&self, now: Instant) -> bool {
        self.next_deadline.is_some_and(|deadline| now >= deadline)
    }
}

pub fn earliest_deadline(deadlines: impl IntoIterator<Item = Option<Instant>>) -> Option<Instant> {
    deadlines.into_iter().flatten().min()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_refresh_rates_pace_views_separately() {
        let start = Instant::now();
        let mut sixty = FramePacer::new(60_000);
        let mut fast = FramePacer::new(144_000);
        assert_eq!(sixty.period(), Duration::from_nanos(16_666_666));
        assert_eq!(fast.period(), Duration::from_nanos(6_944_444));
        sixty.schedule(start, true);
        fast.schedule(start, true);
        let earliest = earliest_deadline([sixty.deadline(), fast.deadline()]).unwrap();
        assert_eq!(earliest, fast.deadline().unwrap());
        let fast_deadline = start + Duration::from_nanos(6_944_444);
        assert!(fast.is_due(fast_deadline));
        assert!(!sixty.is_due(fast_deadline));
        let sixty_deadline = start + Duration::from_nanos(16_666_666);
        assert!(sixty.is_due(sixty_deadline));
        sixty.schedule(sixty_deadline, true);
        assert_eq!(
            sixty.deadline().unwrap(),
            sixty_deadline + Duration::from_nanos(16_666_666)
        );
    }

    #[test]
    fn refresh_changes_reschedule_and_idle_cancels() {
        let start = Instant::now();
        let mut pacer = FramePacer::default();
        pacer.schedule(start, true);
        assert!(pacer.deadline().is_some());
        pacer.refresh(Some(120_000));
        assert_eq!(pacer.refresh_millihertz(), 120_000);
        assert_eq!(pacer.deadline(), None);
        pacer.refresh(Some(0));
        assert_eq!(pacer.refresh_millihertz(), DEFAULT_REFRESH_MILLIHERTZ);
        pacer.refresh(None);
        assert_eq!(pacer.refresh_millihertz(), DEFAULT_REFRESH_MILLIHERTZ);
        pacer.schedule(start, false);
        assert_eq!(pacer.deadline(), None);
        pacer.schedule(start, true);
        pacer.cancel();
        assert!(!pacer.is_due(start + Duration::from_secs(1)));
        assert_eq!(earliest_deadline([None, None]), None);
    }
}
