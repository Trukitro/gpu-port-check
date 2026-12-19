//! Usual port layout per GeForce model, GTX 10 to RTX 50.
//!
//! Windows can't tell how many physical ports a card has (the driver reports more
//! outputs than that), so this is a starting point the user can correct. Founders
//! Edition / reference layouts are used where they exist; board makers often differ.

use std::collections::BTreeMap;

use crate::display::{ConnectorKind, VENDOR_NVIDIA};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub ports: BTreeMap<ConnectorKind, u32>,
    /// False when the model isn't in the table and this is only a generic guess.
    pub known: bool,
}

/// The model number in a name like "NVIDIA GeForce RTX 2070 SUPER".
fn model_number(name: &str) -> Option<u32> {
    let mut words = name.split_whitespace();
    words.find(|w| ["GTX", "RTX", "GT"].contains(&w.to_ascii_uppercase().as_str()))?;
    words.next()?.parse().ok()
}

pub fn layout_for(vendor: u32, name: &str) -> Layout {
    let upper = name.to_ascii_uppercase();
    let is_super = upper.contains("SUPER");
    let laptop = upper.contains("LAPTOP") || upper.contains("MAX-Q");
    let model = if vendor == VENDOR_NVIDIA && !laptop {
        model_number(&upper)
    } else {
        None
    };

    // (DisplayPort, HDMI, DVI, USB-C)
    let known = match model {
        Some(1010 | 1030) => Some((0, 1, 1, 0)),
        Some(1050 | 1630 | 1650) => Some((1, 1, 1, 0)),
        Some(1080) if upper.contains("TI") => Some((3, 1, 0, 0)),
        Some(1060 | 1070 | 1080) => Some((3, 1, 1, 0)),
        Some(1660) => Some((3, 1, 0, 0)),
        Some(2060) => Some((2, 1, 1, 1)),
        Some(2070) if !is_super => Some((2, 1, 1, 1)),
        Some(2070 | 2080) => Some((3, 1, 0, 1)),
        Some(3050..=3090 | 4060..=4090 | 5050..=5090) => Some((3, 1, 0, 0)),
        _ => None,
    };
    let (dp, hdmi, dvi, usbc) = known.unwrap_or(if laptop { (0, 1, 0, 0) } else { (3, 1, 0, 0) });
    let ports = [
        (ConnectorKind::DisplayPort, dp),
        (ConnectorKind::Hdmi, hdmi),
        (ConnectorKind::Dvi, dvi),
        (ConnectorKind::UsbC, usbc),
    ]
    .into_iter()
    .filter(|(_, n)| *n > 0)
    .collect();
    Layout {
        ports,
        known: known.is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ConnectorKind::*;

    fn ports(name: &str) -> Vec<(ConnectorKind, u32)> {
        layout_for(VENDOR_NVIDIA, name).ports.into_iter().collect()
    }

    #[test]
    fn every_geforce_from_gtx_10_to_rtx_50_is_known() {
        for m in [
            "GT 1010",
            "GT 1030",
            "GTX 1050",
            "GTX 1050 Ti",
            "GTX 1060 3GB",
            "GTX 1060 6GB",
            "GTX 1070",
            "GTX 1070 Ti",
            "GTX 1080",
            "GTX 1080 Ti",
            "GTX 1630",
            "GTX 1650",
            "GTX 1650 SUPER",
            "GTX 1660",
            "GTX 1660 SUPER",
            "GTX 1660 Ti",
            "RTX 2060",
            "RTX 2060 SUPER",
            "RTX 2070",
            "RTX 2070 SUPER",
            "RTX 2080",
            "RTX 2080 SUPER",
            "RTX 2080 Ti",
            "RTX 3050",
            "RTX 3060",
            "RTX 3060 Ti",
            "RTX 3070",
            "RTX 3070 Ti",
            "RTX 3080",
            "RTX 3080 Ti",
            "RTX 3090",
            "RTX 3090 Ti",
            "RTX 4060",
            "RTX 4060 Ti",
            "RTX 4070",
            "RTX 4070 SUPER",
            "RTX 4070 Ti",
            "RTX 4070 Ti SUPER",
            "RTX 4080",
            "RTX 4080 SUPER",
            "RTX 4090",
            "RTX 4090 D",
            "RTX 5050",
            "RTX 5060",
            "RTX 5060 Ti",
            "RTX 5070",
            "RTX 5070 Ti",
            "RTX 5080",
            "RTX 5090",
        ] {
            let l = layout_for(VENDOR_NVIDIA, &format!("NVIDIA GeForce {m}"));
            assert!(l.known, "{m}");
            assert!(!l.ports.is_empty(), "{m}");
        }
    }

    #[test]
    fn layouts_differ_where_the_cards_do() {
        assert_eq!(
            ports("NVIDIA GeForce RTX 4060 Ti"),
            [(DisplayPort, 3), (Hdmi, 1)]
        );
        assert_eq!(
            ports("NVIDIA GeForce GTX 1080"),
            [(DisplayPort, 3), (Hdmi, 1), (Dvi, 1)]
        );
        assert_eq!(
            ports("NVIDIA GeForce GTX 1080 Ti"),
            [(DisplayPort, 3), (Hdmi, 1)]
        );
        assert_eq!(
            ports("NVIDIA GeForce RTX 2080"),
            [(DisplayPort, 3), (Hdmi, 1), (UsbC, 1)]
        );
    }

    #[test]
    fn other_cards_get_an_unconfirmed_guess() {
        for (v, n) in [
            (VENDOR_NVIDIA, "NVIDIA GeForce RTX 4070 Laptop GPU"),
            (VENDOR_NVIDIA, "NVIDIA RTX A2000"),
            (0x1002, "AMD Radeon RX 7800 XT"),
        ] {
            let l = layout_for(v, n);
            assert!(!l.known, "{n}");
            assert!(!l.ports.is_empty(), "{n}");
        }
    }
}
