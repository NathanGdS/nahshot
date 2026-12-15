//! The "screenshot saved" toast: a small native card shown after a capture is saved.
//!
//! Only Windows has the drawn card. Elsewhere [`show`] does nothing and the app
//! posts a system notification with the same texts instead.

mod model;
#[cfg(windows)]
mod paint;
#[cfg(windows)]
mod window;

pub use model::ToastKind;
#[cfg(windows)]
pub use window::{dismiss, show};

/// Whether [`show`] draws a toast on this system.
pub const NATIVE: bool = cfg!(windows);

/// No drawn toast on this system: the app notifies instead (see [`NATIVE`]).
#[cfg(not(windows))]
pub fn show(kind: ToastKind, _dark: bool) {
    log::debug!("no native toast here: {kind:?}");
}

/// No drawn toast on this system, so nothing to close.
#[cfg(not(windows))]
pub fn dismiss() {}
