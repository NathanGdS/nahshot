//! macOS captures: the system's interactive `screencapture`.
//!
//! winit only runs on the main thread on macOS and Tauri owns it, so nahshot's own
//! overlay cannot open here. A worker thread runs `screencapture -i` for each
//! capture instead: the user drags a region (Space switches to picking a window,
//! Esc cancels) and the selection comes back as a PNG, which is copied to the
//! clipboard and saved to the gallery like an overlay "copy". There are no
//! annotation tools on this path.
//!
//! Global hotkeys are Carbon ones, which belong on the main thread: they are
//! (un)registered there and their events arrive there.

use super::{await_reply, deliver, Action, CaptureResult, MainThread};
use crate::hotkey::{HotkeyConfig, Hotkeys};
use crate::CaptureError;
use chrono::Local;
use global_hotkey::GlobalHotKeyEvent;
use log::{error, info, warn};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

/// The system screenshot tool.
const SCREENCAPTURE: &str = "/usr/sbin/screencapture";

/// Cloneable, `Send` handle to the capture worker.
#[derive(Clone)]
pub struct OverlayHandle {
    requests: Sender<()>,
    hotkeys: Arc<Mutex<Hotkeys>>,
    main: Arc<MainThread>,
}

impl OverlayHandle {
    /// Starts an interactive capture (ignored while one is open).
    pub fn trigger(&self) {
        if self.requests.send(()).is_err() {
            error!("capture worker is gone; capture request dropped");
        }
    }

    /// Replaces the keys that start a capture (none until the first call) and waits
    /// for the outcome. If the alternative hotkey cannot be registered, the previous
    /// one stays active and the error is returned.
    pub fn set_hotkeys(&self, cfg: HotkeyConfig) -> Result<(), CaptureError> {
        let hotkeys = Arc::clone(&self.hotkeys);
        let apply = move || lock(&hotkeys).apply(&cfg);
        // Waiting on the main thread for a job queued to the main thread would hang.
        if on_main_thread() {
            return apply();
        }
        let (tx, rx) = sync_channel(1);
        (self.main)(Box::new(move || {
            let _ = tx.send(apply());
        }));
        await_reply(&rx)
    }
}

/// Starts the capture worker, which lives for the rest of the process.
///
/// `on_result` runs on that thread after each capture; `main` runs jobs on the main
/// thread, where the hotkeys are managed.
///
/// # Panics
/// If the thread cannot be created.
pub fn spawn_overlay(
    on_result: impl Fn(CaptureResult) + Send + 'static,
    main: MainThread,
) -> OverlayHandle {
    let (requests, rx) = channel();
    let hotkeys = Arc::new(Mutex::new(Hotkeys::new(|| {})));
    let events = Arc::clone(&hotkeys);
    let wake = requests.clone();
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        if lock(&events).triggers(e.id(), e.state()) {
            let _ = wake.send(());
        }
    }));
    std::thread::Builder::new()
        .name("nahshot-capture".into())
        .spawn(move || run(&rx, &on_result))
        .expect("spawn capture thread");
    OverlayHandle {
        requests,
        hotkeys,
        main: Arc::new(main),
    }
}

fn run(requests: &Receiver<()>, on_result: &dyn Fn(CaptureResult)) {
    while requests.recv().is_ok() {
        if let Some(result) = capture() {
            deliver(on_result, result);
        }
        // Presses that came in while the capture was open must not start another.
        while requests.try_recv().is_ok() {}
    }
}

/// Runs one interactive capture; `None` if it could not run at all.
fn capture() -> Option<CaptureResult> {
    let captured_at = Local::now().naive_local();
    let path = temp_png();
    // -i: interactive selection, -x: no shutter sound, -o: no shadow around windows.
    let status = Command::new(SCREENCAPTURE)
        .args(["-i", "-x", "-o"])
        .arg(&path)
        .status();
    if let Err(e) = status {
        error!("running {SCREENCAPTURE}: {e}");
        return None;
    }
    let image = read_selection(&path);
    let action = if image.is_some() {
        Action::Copy
    } else {
        info!("capture cancelled");
        Action::Close
    };
    Some(CaptureResult {
        action,
        image,
        captured_at,
    })
}

/// The image `screencapture` wrote, deleting the file; `None` if it wrote nothing
/// (cancelled) or the file cannot be read.
fn read_selection(path: &Path) -> Option<image::RgbaImage> {
    if !path.exists() {
        return None;
    }
    let image = image::open(path)
        .inspect_err(|e| error!("reading the capture {}: {e}", path.display()))
        .ok()
        .map(|i| i.to_rgba8());
    if let Err(e) = std::fs::remove_file(path) {
        warn!("deleting {}: {e}", path.display());
    }
    image
}

/// A fresh temporary path for one capture.
fn temp_png() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("nahshot-{}-{n}.png", std::process::id()))
}

fn on_main_thread() -> bool {
    // SAFETY: no arguments; only reads which thread is calling.
    unsafe { libc::pthread_main_np() == 1 }
}

fn lock(hotkeys: &Mutex<Hotkeys>) -> std::sync::MutexGuard<'_, Hotkeys> {
    hotkeys.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_paths_never_repeat() {
        assert_ne!(temp_png(), temp_png());
    }

    #[test]
    fn a_cancelled_capture_has_no_image() {
        assert!(read_selection(&temp_png()).is_none());
    }

    #[test]
    fn the_selection_is_read_and_its_file_deleted() {
        let path = temp_png();
        image::RgbaImage::new(3, 2).save(&path).unwrap();
        let img = read_selection(&path).expect("image");
        assert_eq!((img.width(), img.height()), (3, 2));
        assert!(!path.exists());
    }

    #[test]
    fn set_hotkeys_on_the_main_thread_runs_inline() {
        // The test harness thread is not the main one, so the job goes through
        // `main`; running it right there stands in for the main thread.
        let handle = spawn_overlay(|_| {}, Box::new(|job| job()));
        handle.set_hotkeys(HotkeyConfig::default()).unwrap();
    }
}
