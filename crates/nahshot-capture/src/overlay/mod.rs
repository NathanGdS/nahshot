//! The capture overlay: freezes the screen, lets the user select and annotate, and
//! reports what they chose.
//!
//! Windows and Linux (X11) run nahshot's own overlay on a winit event loop of its
//! own thread ([`native`]). macOS cannot: winit wants the main thread there, and
//! Tauri owns it. So on macOS a capture runs the system's interactive
//! `screencapture` instead ([`macos`]), without nahshot's annotation tools.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(target_os = "macos"))]
mod native;
#[cfg(not(target_os = "macos"))]
mod paint;
#[cfg(not(target_os = "macos"))]
mod session;
#[cfg(not(target_os = "macos"))]
pub mod toolbar;
#[cfg(not(target_os = "macos"))]
mod window;

use crate::CaptureError;
use chrono::NaiveDateTime;
use image::RgbaImage;
use log::error;
use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

#[cfg(target_os = "macos")]
pub use macos::{spawn_overlay, OverlayHandle};
#[cfg(not(target_os = "macos"))]
pub use native::{spawn_overlay, OverlayHandle};

/// Runs a job on the process's main thread (Tauri's `run_on_main_thread`).
///
/// Only macOS uses it: its global hotkeys must be registered there.
pub type MainThread = Box<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

/// What the user chose to do with the capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Copy,
    SaveAs,
    Close,
}

/// The outcome of one capture.
#[derive(Debug)]
pub struct CaptureResult {
    pub action: Action,
    /// The selection with annotations applied; `None` only for `Close` without a selection.
    pub image: Option<RgbaImage>,
    pub captured_at: NaiveDateTime,
}

/// Hands `result` to the caller's callback. A panic there is logged instead of
/// unwinding, since it would kill the overlay thread and with it every future capture.
pub(crate) fn deliver(on_result: &dyn Fn(CaptureResult), result: CaptureResult) {
    if let Err(panic) = catch_unwind(AssertUnwindSafe(|| on_result(result))) {
        error!(
            "capture result handler panicked: {}",
            panic_message(&*panic)
        );
    }
}

/// The text of a panic payload, when it has one.
pub(crate) fn panic_message(panic: &(dyn Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "non-string panic payload".into())
}

/// How long `OverlayHandle::set_hotkeys` waits for the hotkeys' owner to answer.
const HOTKEY_REPLY_TIMEOUT: Duration = Duration::from_secs(2);

/// Waits for the outcome of a hotkey change made on another thread.
pub(crate) fn await_reply(rx: &Receiver<Result<(), CaptureError>>) -> Result<(), CaptureError> {
    match rx.recv_timeout(HOTKEY_REPLY_TIMEOUT) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => Err(CaptureError::Hotkey(
            "overlay thread did not answer in time".into(),
        )),
        Err(RecvTimeoutError::Disconnected) => Err(CaptureError::Hotkey(
            "overlay thread dropped the request".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn result() -> CaptureResult {
        CaptureResult {
            action: Action::Close,
            image: None,
            captured_at: NaiveDateTime::default(),
        }
    }

    #[test]
    fn panicking_result_handler_does_not_unwind_into_the_overlay() {
        let calls = Cell::new(0);
        let handler = |_: CaptureResult| {
            calls.set(calls.get() + 1);
            panic!("caller bug");
        };
        deliver(&handler, result());
        deliver(&handler, result());
        assert_eq!(calls.get(), 2);
    }
}
