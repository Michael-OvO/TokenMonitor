//! The UI language, as Settings resolved it.
//!
//! The popover owns the string catalogs; Rust only needs the language for the
//! few strings it shows itself (the tray menu) and to tell the float ball,
//! which loads no settings of its own. Settings pushes it through
//! `set_language` at launch and whenever the user picks another one.

use std::sync::RwLock;

use tauri::menu::MenuItem;
use tauri::Wry;

/// Event the float ball listens to; the payload is the locale tag.
pub const LANGUAGE_CHANGED: &str = "language-changed";

/// A language with a catalog. Tags match the frontend's `Locale`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Locale {
    #[default]
    En,
    ZhHans,
}

impl Locale {
    pub fn parse(tag: &str) -> Option<Self> {
        match tag {
            "en" => Some(Self::En),
            "zh-Hans" => Some(Self::ZhHans),
            _ => None,
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::ZhHans => "zh-Hans",
        }
    }

    pub fn tray_menu(self) -> TrayMenuText {
        match self {
            Self::En => TrayMenuText {
                show: "Show TokenMonitor",
                quit: "Quit TokenMonitor",
            },
            Self::ZhHans => TrayMenuText {
                show: "显示 TokenMonitor",
                quit: "退出 TokenMonitor",
            },
        }
    }
}

pub struct TrayMenuText {
    pub show: &'static str,
    pub quit: &'static str,
}

/// The tray menu's items, kept so a language change can rename them.
pub struct TrayMenuItems {
    pub show: MenuItem<Wry>,
    pub quit: MenuItem<Wry>,
}

static LOCALE: RwLock<Locale> = RwLock::new(Locale::En);

pub fn current() -> Locale {
    *LOCALE.read().unwrap_or_else(|e| e.into_inner())
}

/// Store `locale`; true when it differs from the one held before.
pub fn set_current(locale: Locale) -> bool {
    let mut held = LOCALE.write().unwrap_or_else(|e| e.into_inner());
    std::mem::replace(&mut *held, locale) != locale
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_round_trip_and_unknown_ones_are_rejected() {
        for locale in [Locale::En, Locale::ZhHans] {
            assert_eq!(Locale::parse(locale.tag()), Some(locale));
        }
        assert_eq!(Locale::parse("zh"), None);
        assert_eq!(Locale::parse("auto"), None);
    }

    #[test]
    fn every_locale_names_the_tray_menu() {
        for locale in [Locale::En, Locale::ZhHans] {
            let text = locale.tray_menu();
            assert!(text.show.contains("TokenMonitor"));
            assert!(text.quit.contains("TokenMonitor"));
        }
        assert_ne!(Locale::En.tray_menu().quit, Locale::ZhHans.tray_menu().quit);
    }
}
