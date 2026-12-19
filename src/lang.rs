//! English / Spanish texts. Both versions sit side by side at the place they're used.

use std::sync::atomic::{AtomicBool, Ordering};

static SPANISH: AtomicBool = AtomicBool::new(false);

pub fn spanish() -> bool {
    SPANISH.load(Ordering::Relaxed)
}

pub fn set_spanish(on: bool) {
    SPANISH.store(on, Ordering::Relaxed);
}

/// Whether Windows itself is displayed in Spanish (any country).
pub fn system_is_spanish() -> bool {
    const LANG_SPANISH: u16 = 0x0A;
    let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    id & 0x3FF == LANG_SPANISH
}

/// Picks the text for the current language.
pub fn tr(en: &'static str, es: &'static str) -> &'static str {
    if spanish() { es } else { en }
}

/// `format!` with one template per language.
#[macro_export]
macro_rules! trf {
    ($en:literal, $es:literal $(, $($args:tt)*)?) => {
        if $crate::lang::spanish() {
            format!($es $(, $($args)*)?)
        } else {
            format!($en $(, $($args)*)?)
        }
    };
}
