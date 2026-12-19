//! Which socket on the back of the card each tested port is.
//!
//! Windows can't tell where a port physically is. The app suggests a socket to use
//! next, assumes the next monitor goes there, and lets the user correct it.

use std::collections::BTreeMap;

use gpu_port_check::display::{ConnectorKind, PortKey};

/// What was tested on a socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Occupant {
    Live(PortKey),
    /// Id of a port where nothing was ever detected.
    Dead(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub kind: ConnectorKind,
    pub occupant: Option<Occupant>,
    /// The user was told to use this socket, or clicked it. Otherwise it's a guess.
    pub sure: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Bracket {
    pub slots: Vec<Slot>,
    /// Empty socket the user clicked: "I'm using this one next".
    pub target: Option<usize>,
    /// Socket the app is pointing at as the next one to use.
    pub suggested: Option<usize>,
    /// Tested socket being moved: the next click says where it really is.
    pub moving: Option<usize>,
}

impl Bracket {
    /// Brings the sockets in line with the port counts and the ports tested so far.
    pub fn sync(
        &mut self,
        layout: &BTreeMap<ConnectorKind, u32>,
        tested: &[(Occupant, ConnectorKind)],
    ) {
        // 1. As many sockets of each type as the card has.
        let mut changed = false;
        let mut kinds: Vec<ConnectorKind> = self.slots.iter().map(|s| s.kind).collect();
        kinds.extend(layout.keys());
        kinds.sort();
        kinds.dedup();
        for kind in kinds {
            let want = layout.get(&kind).copied().unwrap_or(0) as usize;
            let mut have = self.slots.iter().filter(|s| s.kind == kind).count();
            while have > want {
                let last = |free: bool| {
                    self.slots
                        .iter()
                        .rposition(|s| s.kind == kind && (!free || s.occupant.is_none()))
                };
                let Some(i) = last(true).or_else(|| last(false)) else {
                    break;
                };
                self.slots.remove(i);
                have -= 1;
                changed = true;
            }
            while have < want {
                let after = self.slots.iter().rposition(|s| s.kind == kind);
                let at = after.map_or(self.slots.len(), |i| i + 1);
                self.slots.insert(
                    at,
                    Slot {
                        kind,
                        occupant: None,
                        sure: false,
                    },
                );
                have += 1;
                changed = true;
            }
        }
        if changed {
            self.target = None;
            self.suggested = None;
            self.moving = None;
        }

        // 2. Forget results that were cleared.
        for (i, s) in self.slots.iter_mut().enumerate() {
            if s.occupant.is_some_and(|o| !tested.iter().any(|t| t.0 == o)) {
                s.occupant = None;
                s.sure = false;
                if self.moving == Some(i) {
                    self.moving = None;
                }
            }
        }

        // 3. Give every new result a socket.
        for (occupant, kind) in tested {
            if self.slots.iter().any(|s| s.occupant == Some(*occupant)) {
                continue;
            }
            let free = |i: &usize| self.slots.get(*i).is_some_and(|s| s.occupant.is_none());
            let fits = |i: &usize| free(i) && accepts(self.slots[*i].kind, *kind);
            let expected = self
                .target
                .filter(fits)
                .or_else(|| self.suggested.filter(fits));
            let first = |k: ConnectorKind| {
                (0..self.slots.len()).find(|i| free(i) && self.slots[*i].kind == k)
            };
            let guess = first(*kind).or_else(|| match kind {
                // The USB-C port of RTX 20 cards can show up as one more DisplayPort.
                ConnectorKind::DisplayPort => first(ConnectorKind::UsbC),
                _ => None,
            });
            // No socket of that type left: the user is probably using an adapter on the
            // socket they clicked.
            let adapter = || self.target.filter(free);
            if let Some(i) = expected.or(guess).or_else(adapter) {
                self.slots[i].sure = expected == Some(i);
                self.slots[i].occupant = Some(*occupant);
                self.target = None;
                self.suggested = None;
            }
        }
    }

    /// The socket to use next for this type of port: a free one, or else one to repeat.
    pub fn suggest(&self, kind: ConnectorKind, repeat: impl Fn(Occupant) -> bool) -> Option<usize> {
        let find =
            |f: &dyn Fn(&Slot) -> bool| self.slots.iter().position(|s| s.kind == kind && f(s));
        find(&|s| s.occupant.is_none()).or_else(|| find(&|s| s.occupant.is_some_and(&repeat)))
    }

    pub fn click(&mut self, i: usize) {
        let Some(slot) = self.slots.get(i).copied() else {
            return;
        };
        if let Some(from) = self.moving.take() {
            let moved = self.slots[from];
            self.slots[from].occupant = slot.occupant;
            self.slots[from].sure = slot.occupant.is_some() && slot.sure;
            self.slots[i].occupant = moved.occupant;
            self.slots[i].sure = true;
        } else if slot.occupant.is_some() {
            self.moving = Some(i);
            self.target = None;
        } else {
            self.target = (self.target != Some(i)).then_some(i);
        }
    }

    /// The socket the arrows act on.
    pub fn selected(&self) -> Option<usize> {
        self.moving.or(self.target)
    }

    /// Moves the selected socket itself one place, to match the order on the card.
    pub fn shift(&mut self, right: bool) {
        let Some(i) = self.selected() else { return };
        let j = if right { i + 1 } else { i.wrapping_sub(1) };
        if j >= self.slots.len() {
            return;
        }
        self.slots.swap(i, j);
        let follow = |at: Option<usize>| match at {
            Some(x) if x == i => Some(j),
            Some(x) if x == j => Some(i),
            x => x,
        };
        self.target = follow(self.target);
        self.moving = follow(self.moving);
        self.suggested = follow(self.suggested);
    }

    /// Mirrors the drawing, for a card mounted the other way round.
    pub fn flip(&mut self) {
        self.slots.reverse();
        let n = self.slots.len();
        for at in [&mut self.target, &mut self.moving, &mut self.suggested] {
            *at = at.map(|i| n - 1 - i);
        }
    }

    /// Position counted from 1, and whether the user confirmed it.
    pub fn position(&self, o: Occupant) -> Option<(usize, bool)> {
        let i = self.slots.iter().position(|s| s.occupant == Some(o))?;
        Some((i + 1, self.slots[i].sure))
    }
}

/// Whether a monitor reported as `reported` can be on a socket of type `socket`
/// without an adapter.
fn accepts(socket: ConnectorKind, reported: ConnectorKind) -> bool {
    socket == reported || (socket == ConnectorKind::UsbC && reported == ConnectorKind::DisplayPort)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ConnectorKind::*;

    fn live(target: u32) -> Occupant {
        Occupant::Live(PortKey {
            adapter: (1, 0),
            target,
        })
    }
    fn card() -> BTreeMap<ConnectorKind, u32> {
        BTreeMap::from([(DisplayPort, 3), (Hdmi, 1)])
    }
    fn at(b: &Bracket, o: Occupant) -> Option<(usize, bool)> {
        b.position(o)
    }

    #[test]
    fn ports_found_at_start_are_only_a_guess() {
        let mut b = Bracket::default();
        b.sync(&card(), &[(live(1), DisplayPort), (live(2), Hdmi)]);
        assert_eq!(b.slots.len(), 4);
        assert_eq!(at(&b, live(1)), Some((1, false)));
        assert_eq!(at(&b, live(2)), Some((4, false)));
    }

    #[test]
    fn next_monitor_goes_to_the_suggested_or_clicked_socket() {
        let mut b = Bracket::default();
        let mut tested = vec![(live(1), DisplayPort)];
        b.sync(&card(), &tested);
        b.suggested = b.suggest(DisplayPort, |_| false);
        assert_eq!(b.suggested, Some(1));
        b.click(2);
        tested.push((live(9), DisplayPort));
        b.sync(&card(), &tested);
        assert_eq!(at(&b, live(9)), Some((3, true)));
        assert_eq!((b.target, b.suggested), (None, None));
    }

    #[test]
    fn plugging_another_type_than_clicked_uses_the_right_socket() {
        let mut b = Bracket::default();
        b.sync(&card(), &[]);
        b.click(1);
        b.sync(&card(), &[(live(5), Hdmi)]);
        assert_eq!(at(&b, live(5)), Some((4, false)));
    }

    #[test]
    fn adapter_on_the_clicked_socket() {
        let mut b = Bracket::default();
        let mut tested = vec![(live(5), Hdmi)];
        b.sync(&card(), &tested);
        b.click(1);
        tested.push((live(6), Hdmi));
        b.sync(&card(), &tested);
        assert_eq!(at(&b, live(6)).map(|p| p.0), Some(2));
        // Without a click nobody knows where it is.
        tested.push((live(7), Hdmi));
        b.sync(&card(), &tested);
        assert_eq!(at(&b, live(7)), None);
    }

    #[test]
    fn correcting_a_position_swaps_the_two_ports() {
        let mut b = Bracket::default();
        let tested = [(live(1), DisplayPort), (live(2), DisplayPort)];
        b.sync(&card(), &tested);
        b.click(0);
        b.click(1);
        assert_eq!(at(&b, live(1)), Some((2, true)));
        assert_eq!(at(&b, live(2)), Some((1, false)));
        // Clicking it twice confirms the place it already has.
        b.click(0);
        b.click(0);
        assert_eq!(at(&b, live(2)), Some((1, true)));
    }

    #[test]
    fn arrows_and_flip_keep_the_selection() {
        let mut b = Bracket::default();
        b.sync(&card(), &[(live(5), Hdmi)]);
        b.click(3);
        b.shift(false);
        assert_eq!((b.slots[2].kind, b.moving), (Hdmi, Some(2)));
        b.shift(true);
        b.shift(true);
        assert_eq!(b.moving, Some(3));
        b.flip();
        assert_eq!((b.slots[0].kind, b.moving), (Hdmi, Some(0)));
        b.shift(false);
        assert_eq!(b.moving, Some(0));
    }

    #[test]
    fn usb_c_reported_as_displayport_fills_the_usb_c_socket() {
        let rtx2080 = BTreeMap::from([(DisplayPort, 3), (Hdmi, 1), (UsbC, 1)]);
        let tested: Vec<_> = (0..4).map(|i| (live(i), DisplayPort)).collect();
        let mut b = Bracket::default();
        b.sync(&rtx2080, &tested);
        let i = at(&b, live(3)).unwrap().0 - 1;
        assert_eq!(b.slots[i].kind, UsbC);
    }

    #[test]
    fn changing_the_counts_keeps_tested_sockets_first() {
        let mut b = Bracket::default();
        let tested = [(live(1), DisplayPort)];
        b.sync(&card(), &tested);
        b.click(0);
        b.click(2);
        b.sync(&BTreeMap::from([(DisplayPort, 1), (Hdmi, 1)]), &tested);
        assert_eq!(b.slots.len(), 2);
        assert_eq!(at(&b, live(1)), Some((1, true)));
        // Cleared results leave the sockets empty.
        b.sync(&card(), &[]);
        assert!(b.slots.len() == 4 && b.slots.iter().all(|s| s.occupant.is_none()));
    }
}
