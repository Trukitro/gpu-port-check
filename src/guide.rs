//! Decides what the test result is so far and what the user should do next.

use std::collections::BTreeMap;

use gpu_port_check::display::{ConnectorKind, PortKey};

/// What we know about the picture on a port that Windows drove a signal through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortState {
    /// Windows sends a signal; nobody confirmed the picture (e.g. already plugged at start).
    Unconfirmed,
    /// The "Can you see this?" prompt is open on that monitor.
    Waiting,
    /// The user confirmed the picture.
    Confirmed,
    /// Windows sends a signal but nobody confirmed a picture: the monitor probably
    /// shows "no signal" (rejected mode, bad cable/adapter, wrong input selected).
    NoPicture,
    /// The user saw a picture but marked it as bad.
    Problem,
}

impl PortState {
    /// A monitor answered and nothing looks wrong so far.
    pub fn has_signal(self) -> bool {
        matches!(self, Self::Unconfirmed | Self::Confirmed)
    }
    pub fn bad(self) -> bool {
        matches!(self, Self::NoPicture | Self::Problem)
    }
}

/// Result so far for one type of port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tally {
    pub kind: ConnectorKind,
    pub expected: u32,
    /// Somebody saw the picture.
    pub confirmed: u32,
    /// Windows sends a signal, but nobody confirmed the picture.
    pub unconfirmed: u32,
    pub bad: u32,
}

impl Tally {
    pub fn left(&self) -> u32 {
        self.expected.saturating_sub(self.confirmed + self.bad)
    }
}

/// Counts the card's sockets by type. A dead port counts as `NoPicture`.
pub fn tally(slots: &[(ConnectorKind, Option<PortState>)]) -> Vec<Tally> {
    let mut by_kind: BTreeMap<ConnectorKind, Tally> = BTreeMap::new();
    for (kind, state) in slots {
        let t = by_kind.entry(*kind).or_insert(Tally {
            kind: *kind,
            expected: 0,
            confirmed: 0,
            unconfirmed: 0,
            bad: 0,
        });
        t.expected += 1;
        match state {
            None => {}
            Some(PortState::Confirmed) => t.confirmed += 1,
            Some(PortState::Unconfirmed | PortState::Waiting) => t.unconfirmed += 1,
            Some(PortState::NoPicture | PortState::Problem) => t.bad += 1,
        }
    }
    by_kind.into_values().collect()
}

/// A port that has a monitor right now.
#[derive(Clone, Copy, Debug)]
pub struct Plugged {
    pub key: PortKey,
    /// Windows sends a picture to it (false = disabled or duplicated display).
    pub active: bool,
    pub state: Option<PortState>,
}

/// The one thing to do now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// The prompt is open on this port's monitor.
    Answer(PortKey),
    /// The port has a signal but nobody confirmed the picture.
    Confirm(PortKey),
    /// Nobody saw the picture: fix something and ask again.
    Retry(PortKey),
    /// Windows sees the monitor but doesn't use it.
    TurnOn(PortKey),
    /// No monitor on this card, but there's one on another one (motherboard ports).
    WrongCard,
    Plug {
        kind: ConnectorKind,
        left: u32,
    },
    Done {
        bad: u32,
    },
    /// Every port count is zero.
    SetPorts,
}

pub fn next_step(
    plugged: &[Plugged],
    tally: &[Tally],
    total_bad: u32,
    on_other_card: bool,
) -> Next {
    let find = |f: &dyn Fn(&Plugged) -> bool| plugged.iter().find(|p| f(p)).map(|p| p.key);
    if let Some(k) = find(&|p| p.state == Some(PortState::Waiting)) {
        return Next::Answer(k);
    }
    if let Some(k) = find(&|p| p.active && p.state == Some(PortState::Unconfirmed)) {
        return Next::Confirm(k);
    }
    if let Some(k) = find(&|p| p.active && p.state == Some(PortState::NoPicture)) {
        return Next::Retry(k);
    }
    if let Some(k) = find(&|p| !p.active && p.state.is_none()) {
        return Next::TurnOn(k);
    }
    if tally.iter().all(|t| t.expected == 0) {
        return Next::SetPorts;
    }
    match tally.iter().find(|t| t.left() > 0) {
        None => Next::Done { bad: total_bad },
        Some(_) if plugged.is_empty() && on_other_card => Next::WrongCard,
        Some(t) => Next::Plug {
            kind: t.kind,
            left: t.left(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ConnectorKind::*;
    use PortState::*;

    fn key(target: u32) -> PortKey {
        PortKey {
            adapter: (1, 0),
            target,
        }
    }
    fn plugged(target: u32, state: PortState) -> Plugged {
        Plugged {
            key: key(target),
            active: true,
            state: Some(state),
        }
    }
    /// 3 DisplayPort + 1 HDMI with these results.
    fn card(dp: [Option<PortState>; 3], hdmi: Option<PortState>) -> Vec<Tally> {
        let mut slots: Vec<_> = dp.into_iter().map(|s| (DisplayPort, s)).collect();
        slots.push((Hdmi, hdmi));
        tally(&slots)
    }

    #[test]
    fn a_signal_alone_is_not_a_confirmed_port() {
        let t = card([Some(Unconfirmed), None, None], Some(Confirmed));
        assert_eq!((t[0].confirmed, t[0].unconfirmed, t[0].left()), (0, 1, 3));
        assert_eq!((t[1].confirmed, t[1].left()), (1, 0));
        let next = next_step(
            &[plugged(1, Unconfirmed), plugged(2, Confirmed)],
            &t,
            0,
            false,
        );
        assert_eq!(next, Next::Confirm(key(1)));
    }

    #[test]
    fn walks_through_the_ports_until_done() {
        let here = [plugged(1, Confirmed)];
        let t = card([Some(Confirmed), Some(NoPicture), None], None);
        let next = next_step(&here, &t, 1, false);
        assert_eq!(
            next,
            Next::Plug {
                kind: DisplayPort,
                left: 1
            }
        );
        let t = card(
            [Some(Confirmed), Some(NoPicture), Some(Problem)],
            Some(Confirmed),
        );
        assert_eq!(next_step(&here, &t, 2, false), Next::Done { bad: 2 });
    }

    #[test]
    fn monitor_on_the_motherboard() {
        let t = card([None; 3], None);
        assert_eq!(next_step(&[], &t, 0, true), Next::WrongCard);
        let next = next_step(&[], &t, 0, false);
        assert_eq!(
            next,
            Next::Plug {
                kind: DisplayPort,
                left: 3
            }
        );
    }

    #[test]
    fn no_ports_expected_is_not_a_pass() {
        assert_eq!(next_step(&[], &tally(&[]), 0, false), Next::SetPorts);
    }
}
