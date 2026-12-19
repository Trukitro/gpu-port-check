//! Guided check for "I plugged a monitor in and nothing shows up".
//!
//! Windows can't see a port where no monitor answers, so a dead port looks the
//! same as an empty one. The only way to tell is to swap: if the same cable and
//! monitor work on another port, the port is the likely culprit.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use gpu_port_check::display::{ConnectorKind, PortKey};

/// How long to wait for a monitor to answer before asking for the swap.
pub const WAIT: Duration = Duration::from_secs(15);

/// What showed up while the user was swapping the cable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Swap {
    Nothing,
    /// A monitor appeared on a port that had already worked: cable and monitor are fine.
    KnownGood,
    /// A monitor appeared on a port not tested before: only the user knows which one it is.
    Untested,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Choose,
    Waiting {
        since: Instant,
    },
    Swapping(Swap),
    /// The monitor showed up while waiting: the port works after all.
    Appeared,
    PortFailed,
    CableSuspect,
}

pub struct NoSignal {
    /// GPU being checked.
    pub adapter: (u32, i32),
    pub kind: ConnectorKind,
    pub step: Step,
    /// Ports with a monitor, minus any unplugged since the check was opened.
    connected: BTreeSet<PortKey>,
    /// Ports that had already worked when the check was opened.
    good: BTreeSet<PortKey>,
}

impl NoSignal {
    pub fn new(
        adapter: (u32, i32),
        kind: ConnectorKind,
        connected: BTreeSet<PortKey>,
        good: BTreeSet<PortKey>,
    ) -> Self {
        Self {
            adapter,
            kind,
            step: Step::Choose,
            connected,
            good,
        }
    }

    /// Feeds the ports that have a monitor right now.
    pub fn update(&mut self, now: Instant, current: &BTreeSet<PortKey>) {
        let new: Vec<PortKey> = current.difference(&self.connected).copied().collect();
        self.connected = current.clone();
        let known_good = new.iter().any(|k| self.good.contains(k));
        let untested = new.iter().any(|k| !self.good.contains(k));
        self.step = match self.step {
            Step::Waiting { .. } if untested => Step::Appeared,
            // Back on a working port before the wait was over.
            Step::Waiting { .. } if known_good => Step::Swapping(Swap::KnownGood),
            Step::Waiting { since } if now.duration_since(since) >= WAIT => {
                Step::Swapping(Swap::Nothing)
            }
            Step::Swapping(_) if known_good => Step::Swapping(Swap::KnownGood),
            Step::Swapping(_) if untested => Step::Swapping(Swap::Untested),
            s => s,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(target: u32) -> PortKey {
        PortKey {
            adapter: (1, 0),
            target,
        }
    }
    fn set(t: &[u32]) -> BTreeSet<PortKey> {
        t.iter().map(|t| key(*t)).collect()
    }
    /// Monitor on port 1 (known good), waiting since `t`.
    fn waiting(t: Instant) -> NoSignal {
        let mut c = NoSignal::new((1, 0), ConnectorKind::DisplayPort, set(&[1]), set(&[1, 2]));
        c.step = Step::Waiting { since: t };
        c
    }

    #[test]
    fn nothing_appears_then_swap_to_known_good_port() {
        let t = Instant::now();
        let mut c = waiting(t);
        c.update(t + Duration::from_secs(14), &set(&[1]));
        assert_eq!(c.step, Step::Waiting { since: t });
        c.update(t + WAIT, &set(&[1]));
        assert_eq!(c.step, Step::Swapping(Swap::Nothing));
        c.update(t + WAIT, &set(&[1, 2]));
        assert_eq!(c.step, Step::Swapping(Swap::KnownGood));
    }

    #[test]
    fn late_monitor_means_the_port_works() {
        let t = Instant::now();
        let mut c = waiting(t);
        c.update(t + Duration::from_secs(5), &set(&[1, 9]));
        assert_eq!(c.step, Step::Appeared);
    }

    #[test]
    fn single_monitor_moved_away_and_back() {
        let t = Instant::now();
        let mut c = waiting(t);
        c.update(t + Duration::from_secs(2), &set(&[]));
        assert_eq!(c.step, Step::Waiting { since: t });
        c.update(t + Duration::from_secs(9), &set(&[1]));
        assert_eq!(c.step, Step::Swapping(Swap::KnownGood));
    }

    #[test]
    fn swap_to_untested_port_asks_the_user() {
        let t = Instant::now();
        let mut c = waiting(t);
        c.update(t + WAIT, &set(&[1]));
        c.update(t + WAIT, &set(&[1, 9]));
        assert_eq!(c.step, Step::Swapping(Swap::Untested));
    }
}
