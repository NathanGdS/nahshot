//! Capture triggers: Print Screen and an alternative global hotkey.
//!
//! On Windows, Print Screen is taken with a low-level keyboard hook, which beats the
//! system's own use of the key. Elsewhere it is one more global hotkey: X11 grabs it
//! unless the desktop already holds it (then registering fails and is reported), and
//! on macOS it is the key with that code (F13 on extended keyboards).

#[cfg(windows)]
mod print_screen;

use crate::CaptureError;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
#[cfg(windows)]
use global_hotkey::GlobalHotKeyEvent;
use global_hotkey::{GlobalHotKeyManager, HotKeyState};
use log::{error, info};
#[cfg(windows)]
use print_screen::PrintScreenHook;
use std::sync::Arc;

/// Which keys open the overlay.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HotkeyConfig {
    /// Take Print Screen (without modifiers) away from Windows.
    pub intercept_print_screen: bool,
    /// An extra accelerator such as `"Ctrl+Shift+S"`.
    pub alt: Option<String>,
}

/// The installed capture triggers. On Windows it lives on the overlay thread: both
/// the hook and the hotkey's hidden window deliver through that thread's message
/// loop. On macOS it is only touched on the main thread, as Carbon wants.
pub(crate) struct Hotkeys {
    /// Called by the Print Screen hook; must only post work, never block.
    #[cfg_attr(not(windows), allow(dead_code))]
    on_print_screen: Arc<dyn Fn() + Send + Sync>,
    #[cfg(windows)]
    hook: Option<PrintScreenHook>,
    /// Bare Print Screen, registered as a global hotkey (not on Windows).
    #[cfg(not(windows))]
    print_screen: Option<HotKey>,
    /// Created on first use, since it owns a hidden window.
    manager: Option<GlobalHotKeyManager>,
    alt: Option<HotKey>,
}

impl Hotkeys {
    /// No triggers installed yet; `on_print_screen` runs on each intercepted Print Screen.
    pub(crate) fn new(on_print_screen: impl Fn() + Send + Sync + 'static) -> Self {
        Hotkeys {
            on_print_screen: Arc::new(on_print_screen),
            #[cfg(windows)]
            hook: None,
            #[cfg(not(windows))]
            print_screen: None,
            manager: None,
            alt: None,
        }
    }

    /// Installs, replaces or removes triggers to match `cfg`.
    ///
    /// A trigger that cannot be installed is reported; an alternative hotkey that fails
    /// to register (or does not parse) leaves the previous one in place.
    pub(crate) fn apply(&mut self, cfg: &HotkeyConfig) -> Result<(), CaptureError> {
        let mut result = self.set_print_screen(cfg.intercept_print_screen);
        let wanted = match cfg.alt.as_deref().map(parse_accelerator).transpose() {
            Ok(wanted) => wanted,
            Err(e) => {
                error!("alternative hotkey ignored: {e}");
                result = result.and(Err(e));
                self.alt
            }
        };
        if wanted != self.alt {
            if let Err(e) = self.set_alt(wanted) {
                error!("{e}");
                result = result.and(Err(e));
            }
        }
        info!(
            "hotkeys: print_screen={} alt={:?}",
            self.print_screen_active(),
            self.alt.map(HotKey::into_string)
        );
        result
    }

    /// Installs or removes the Print Screen keyboard hook.
    #[cfg(windows)]
    fn set_print_screen(&mut self, on: bool) -> Result<(), CaptureError> {
        if on == self.hook.is_some() {
            return Ok(());
        }
        self.hook = None;
        if !on {
            return Ok(());
        }
        match PrintScreenHook::install(Arc::clone(&self.on_print_screen)) {
            Ok(hook) => {
                self.hook = Some(hook);
                Ok(())
            }
            Err(e) => {
                error!("print screen hook not installed: {e}");
                Err(CaptureError::Hotkey(format!("print screen hook: {e}")))
            }
        }
    }

    /// Registers or unregisters bare Print Screen as a global hotkey.
    #[cfg(not(windows))]
    fn set_print_screen(&mut self, on: bool) -> Result<(), CaptureError> {
        if on == self.print_screen.is_some() {
            return Ok(());
        }
        if let Some(old) = self.print_screen.take() {
            if let Some(manager) = &self.manager {
                if let Err(e) = manager.unregister(old) {
                    error!("unregistering Print Screen: {e}");
                }
            }
            return Ok(());
        }
        let key = HotKey::new(None, Code::PrintScreen);
        match self.manager()?.register(key) {
            Ok(()) => {
                self.print_screen = Some(key);
                Ok(())
            }
            Err(e) => {
                error!("print screen not registered: {e}");
                Err(CaptureError::Hotkey(format!(
                    "registering PrintScreen: {e}"
                )))
            }
        }
    }

    #[cfg(windows)]
    fn print_screen_active(&self) -> bool {
        self.hook.is_some()
    }

    #[cfg(not(windows))]
    fn print_screen_active(&self) -> bool {
        self.print_screen.is_some()
    }

    /// The hotkey manager, created on first use since it owns OS resources (a hidden
    /// window on Windows, an X connection and thread on Linux).
    fn manager(&mut self) -> Result<&GlobalHotKeyManager, CaptureError> {
        if self.manager.is_none() {
            let m = GlobalHotKeyManager::new()
                .map_err(|e| CaptureError::Hotkey(format!("global hotkey manager: {e}")))?;
            self.manager = Some(m);
        }
        Ok(self.manager.as_ref().expect("just created"))
    }

    /// Swaps the alternative hotkey; on failure the previous one is registered again.
    fn set_alt(&mut self, wanted: Option<HotKey>) -> Result<(), CaptureError> {
        let old = self.alt.take();
        if let (Some(old), Some(manager)) = (old, &self.manager) {
            if let Err(e) = manager.unregister(old) {
                error!("unregistering hotkey {}: {e}", old.into_string());
            }
        }
        let Some(new) = wanted else { return Ok(()) };
        let manager = self.manager()?;
        match manager.register(new) {
            Ok(()) => {
                self.alt = Some(new);
                Ok(())
            }
            Err(e) => {
                if let Some(old) = old {
                    match manager.register(old) {
                        Ok(()) => self.alt = Some(old),
                        Err(e) => error!("restoring hotkey {}: {e}", old.into_string()),
                    }
                }
                Err(CaptureError::Hotkey(format!(
                    "registering {}: {e}",
                    new.into_string()
                )))
            }
        }
    }

    /// Drains pending hotkey events; `true` if the alternative hotkey was pressed.
    #[cfg(windows)]
    pub(crate) fn poll(&self) -> bool {
        GlobalHotKeyEvent::receiver()
            .try_iter()
            .filter(|e| self.triggers(e.id(), e.state()))
            .count()
            > 0
    }

    /// Whether a hotkey event with this id and state should open the overlay.
    pub(crate) fn triggers(&self, id: u32, state: HotKeyState) -> bool {
        #[cfg(not(windows))]
        let print_screen = self.print_screen.map(|h| h.id());
        #[cfg(windows)]
        let print_screen = None;
        state == HotKeyState::Pressed
            && (self.alt.map(|h| h.id()) == Some(id) || print_screen == Some(id))
    }
}

/// Parses `Ctrl|Alt|Shift|Win` modifiers plus one key (A–Z, 0–9, F1–F24, `PrintScreen`).
///
/// Matching is case-insensitive and ignores spaces around `+`.
pub fn parse_accelerator(s: &str) -> Result<HotKey, CaptureError> {
    let invalid = |why: &str| CaptureError::Hotkey(format!("invalid accelerator {s:?}: {why}"));
    let mut parts: Vec<&str> = s.split('+').map(str::trim).collect();
    let key = parts
        .pop()
        .filter(|k| !k.is_empty())
        .ok_or_else(|| invalid("missing key"))?;
    let mut mods = Modifiers::empty();
    for part in parts {
        let m = modifier(part).ok_or_else(|| invalid("unknown modifier"))?;
        if mods.contains(m) {
            return Err(invalid("repeated modifier"));
        }
        mods |= m;
    }
    let code = key_code(key).ok_or_else(|| invalid("unknown key"))?;
    Ok(HotKey::new((!mods.is_empty()).then_some(mods), code))
}

fn modifier(name: &str) -> Option<Modifiers> {
    match name.to_ascii_lowercase().as_str() {
        "ctrl" => Some(Modifiers::CONTROL),
        "alt" => Some(Modifiers::ALT),
        "shift" => Some(Modifiers::SHIFT),
        "win" => Some(Modifiers::META),
        _ => None,
    }
}

fn key_code(name: &str) -> Option<Code> {
    let upper = name.to_ascii_uppercase();
    // Spell the key as its W3C `Code` name, which `Code` already knows how to parse.
    let code = match upper.as_bytes() {
        [c @ b'A'..=b'Z'] => format!("Key{}", char::from(*c)),
        [c @ b'0'..=b'9'] => format!("Digit{}", char::from(*c)),
        _ if upper == "PRINTSCREEN" => "PrintScreen".to_owned(),
        [b'F', ..] => {
            let n: u8 = upper[1..].parse().ok()?;
            // Only canonical numbers ("F5", not "F05" or "F+5") name a key.
            if !(1..=24).contains(&n) || upper[1..] != n.to_string() {
                return None;
            }
            upper
        }
        _ => return None,
    };
    code.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use global_hotkey::hotkey::{Code, Modifiers};

    #[test]
    fn parse_accelerators() {
        assert!(parse_accelerator("Ctrl+Shift+S").is_ok());
        assert!(parse_accelerator("PrintScreen").is_ok());
        assert!(parse_accelerator("Ctrl+").is_err());
        assert!(parse_accelerator("Banana").is_err());
    }

    #[test]
    fn parsed_accelerator_has_expected_modifiers_and_key() {
        let hk = parse_accelerator("Ctrl+Shift+S").unwrap();
        assert_eq!(
            hk,
            HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyS)
        );
        let hk = parse_accelerator(" win + alt + f24 ").unwrap();
        assert_eq!(
            hk,
            HotKey::new(Some(Modifiers::META | Modifiers::ALT), Code::F24)
        );
        assert_eq!(
            parse_accelerator("7").unwrap(),
            HotKey::new(None, Code::Digit7)
        );
        assert_eq!(
            parse_accelerator("Shift+PrintScreen").unwrap(),
            HotKey::new(Some(Modifiers::SHIFT), Code::PrintScreen)
        );
    }

    #[test]
    fn only_pressed_capture_hotkeys_trigger() {
        let mut hotkeys = Hotkeys::new(|| {});
        let alt = parse_accelerator("Ctrl+Shift+S").unwrap();
        assert!(!hotkeys.triggers(alt.id(), HotKeyState::Pressed));
        hotkeys.alt = Some(alt);
        assert!(hotkeys.triggers(alt.id(), HotKeyState::Pressed));
        assert!(!hotkeys.triggers(alt.id(), HotKeyState::Released));
        let other = parse_accelerator("Ctrl+Shift+T").unwrap();
        assert!(!hotkeys.triggers(other.id(), HotKeyState::Pressed));
    }

    #[test]
    // Registers real hotkeys: needs a desktop session (an X display on Linux, the
    // main thread's event loop on macOS), which CI runners outside Windows lack.
    #[cfg_attr(not(windows), ignore = "needs a desktop session")]
    fn failed_registration_is_reported_and_keeps_the_previous_hotkey() {
        let cfg = |alt: &str| HotkeyConfig {
            intercept_print_screen: false,
            alt: Some(alt.into()),
        };
        // Obscure combinations, so the test does not collide with real shortcuts.
        let (first, taken) = ("Ctrl+Alt+Shift+Win+F21", "Ctrl+Alt+Shift+Win+F22");
        let mut other = Hotkeys::new(|| {});
        other
            .apply(&cfg(taken))
            .expect("register the blocking hotkey");

        let mut hotkeys = Hotkeys::new(|| {});
        hotkeys
            .apply(&cfg(first))
            .expect("register the first hotkey");
        assert!(matches!(
            hotkeys.apply(&cfg(taken)),
            Err(CaptureError::Hotkey(_))
        ));
        assert_eq!(hotkeys.alt, Some(parse_accelerator(first).unwrap()));
        assert!(hotkeys.apply(&cfg("Banana")).is_err());
        assert_eq!(hotkeys.alt, Some(parse_accelerator(first).unwrap()));
    }

    #[test]
    fn rejects_malformed_accelerators() {
        for bad in [
            "",
            "Ctrl",
            "Ctrl+Shift",
            "S+Ctrl",
            "Ctrl+S+T",
            "F25",
            "F0",
            "Ctrl++S",
            "Meta+S",
            "Ctrl+Ctrl+S",
            "F01",
            "F+5",
            "Ctrl+Fx",
        ] {
            assert!(
                parse_accelerator(bad).is_err(),
                "{bad:?} should be rejected"
            );
        }
    }
}
