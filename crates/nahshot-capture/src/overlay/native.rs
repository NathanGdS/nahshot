//! Native full-screen capture overlay spanning every monitor (Windows and Linux).
//!
//! A dedicated thread runs a winit event loop for the app's lifetime. Each capture
//! grabs all monitors, shows one borderless topmost window per monitor and shares a
//! single [`Session`] between them, so a selection can cross monitors. All
//! coordinates are physical pixels of the virtual desktop.
//!
//! On Linux the loop always talks X11 (XWayland under Wayland): Wayland lets no
//! client place its windows, which one window per monitor needs, and the global
//! hotkeys are X11-only too.

use super::session::{Key, Monitor, Outcome, Session};
use super::window::{self, Context, MonitorWindow};
use super::{await_reply, deliver, panic_message, Action, CaptureResult, MainThread};
use crate::font::Font;
use crate::geom::PxRect;
use crate::grab::grab_all;
use crate::hotkey::{HotkeyConfig, Hotkeys};
use crate::render::compose;
use crate::CaptureError;
use chrono::Local;
use log::{error, info, warn};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::mpsc::{sync_channel, SyncSender};
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, DeviceEvents, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::WindowId;

/// Requests sent to the overlay thread.
#[derive(Debug)]
pub(crate) enum UserEvent {
    Capture,
    /// New triggers, and where to report whether they could be installed.
    SetHotkeys(HotkeyConfig, SyncSender<Result<(), CaptureError>>),
    /// A global hotkey event, forwarded from global-hotkey's own thread (Linux).
    #[cfg(not(windows))]
    Hotkey(u32, global_hotkey::HotKeyState),
}

/// Cloneable, `Send` handle to the overlay thread.
#[derive(Clone)]
pub struct OverlayHandle {
    /// `None` when the overlay could not start (no display): every request fails.
    proxy: Option<EventLoopProxy<UserEvent>>,
}

impl OverlayHandle {
    /// Freezes the screen and opens the overlay (ignored if it is already open).
    pub fn trigger(&self) {
        let sent = self
            .proxy
            .as_ref()
            .is_some_and(|p| p.send_event(UserEvent::Capture).is_ok());
        if !sent {
            error!("overlay thread is gone; capture request dropped");
        }
    }

    /// Replaces the keys that open the overlay (none until the first call) and waits
    /// for the outcome. If the alternative hotkey cannot be registered, the previous
    /// one stays active and the error is returned.
    pub fn set_hotkeys(&self, cfg: HotkeyConfig) -> Result<(), CaptureError> {
        let (tx, rx) = sync_channel(1);
        self.proxy
            .as_ref()
            .ok_or_else(|| CaptureError::Hotkey("the overlay is not running".into()))?
            .send_event(UserEvent::SetHotkeys(cfg, tx))
            .map_err(|_| CaptureError::Hotkey("overlay thread is gone".into()))?;
        await_reply(&rx)
    }
}

/// Starts the overlay thread, which lives for the rest of the process.
///
/// `on_result` runs on that thread after each capture closes. `_main` is only used
/// on macOS. If the event loop cannot start (no display to talk to), the error is
/// logged and the handle refuses every request instead of bringing the app down.
///
/// # Panics
/// If the thread cannot be created.
pub fn spawn_overlay(
    on_result: impl Fn(CaptureResult) + Send + 'static,
    _main: MainThread,
) -> OverlayHandle {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("nahshot-overlay".into())
        .spawn(move || {
            // winit panics (rather than erring) when a library it loads at run time
            // is missing, e.g. libxkbcommon-x11 on Linux.
            let built = catch_unwind(build_event_loop)
                .unwrap_or_else(|panic| Err(panic_message(&*panic)))
                .map_err(|e| error!("overlay unavailable, no event loop: {e}"));
            let Ok(event_loop) = built else {
                let _ = tx.send(None);
                return;
            };
            // Raw input is registered per process, and while any window of a process
            // that registered it has focus, Windows skips that process's low-level
            // keyboard hook: Print Screen would do nothing over our own windows.
            // Nothing here reads device events, so turn them off.
            event_loop.listen_device_events(DeviceEvents::Never);
            tx.send(Some(event_loop.create_proxy()))
                .expect("spawn_overlay is waiting");
            let proxy = event_loop.create_proxy();
            #[cfg(not(windows))]
            forward_hotkey_events(event_loop.create_proxy());
            let hotkeys = Hotkeys::new(move || {
                let _ = proxy.send_event(UserEvent::Capture);
            });
            let mut app = Overlay::new(Box::new(on_result), hotkeys);
            if let Err(e) = event_loop.run_app(&mut app) {
                error!("overlay event loop stopped: {e}");
            }
        })
        .expect("spawn overlay thread");
    OverlayHandle {
        proxy: rx.recv().ok().flatten(),
    }
}

/// The overlay's event loop, on a thread other than the main one.
#[cfg(windows)]
fn build_event_loop() -> Result<EventLoop<UserEvent>, String> {
    use winit::platform::windows::EventLoopBuilderExtWindows;
    // DPI awareness (per-monitor v2) is set by winit here, before any grab.
    EventLoop::<UserEvent>::with_user_event()
        .with_any_thread(true)
        .with_dpi_aware(true)
        .build()
        .map_err(|e| e.to_string())
}

/// The overlay's event loop, on a thread other than the main one, always on X11.
#[cfg(not(windows))]
fn build_event_loop() -> Result<EventLoop<UserEvent>, String> {
    use winit::platform::x11::EventLoopBuilderExtX11;
    EventLoop::<UserEvent>::with_user_event()
        .with_x11()
        .with_any_thread(true)
        .build()
        .map_err(|e| e.to_string())
}

/// global-hotkey reports X11 hotkeys from a thread of its own; wake the overlay
/// loop with each one, since nothing else would.
#[cfg(not(windows))]
fn forward_hotkey_events(proxy: EventLoopProxy<UserEvent>) {
    global_hotkey::GlobalHotKeyEvent::set_event_handler(Some(
        move |e: global_hotkey::GlobalHotKeyEvent| {
            let _ = proxy.send_event(UserEvent::Hotkey(e.id(), e.state()));
        },
    ));
}

/// The event-loop side: windows, context and the open session.
struct Overlay {
    on_result: Box<dyn Fn(CaptureResult)>,
    hotkeys: Hotkeys,
    font: Option<Rc<Font>>,
    context: Option<Context>,
    windows: Vec<MonitorWindow>,
    session: Option<Session>,
    modifiers: ModifiersState,
    ime: bool,
}

impl Overlay {
    fn new(on_result: Box<dyn Fn(CaptureResult)>, hotkeys: Hotkeys) -> Self {
        let font = Font::system()
            .inspect_err(|e| warn!("no system font, text tool disabled: {e}"))
            .ok()
            .map(Rc::new);
        Overlay {
            on_result,
            hotkeys,
            font,
            context: None,
            windows: Vec::new(),
            session: None,
            modifiers: ModifiersState::default(),
            ime: false,
        }
    }

    fn capture(&mut self, event_loop: &ActiveEventLoop) {
        if self.session.is_some() {
            return;
        }
        crate::toast::dismiss();
        let started = Instant::now();
        let captured_at = Local::now().naive_local();
        let shots = match grab_all() {
            Ok(s) if !s.is_empty() => s,
            Ok(_) => return error!("capture failed: no monitors"),
            Err(e) => return error!("capture failed: {e}"),
        };
        let desktop = compose(&shots);
        let monitors: Vec<Monitor> = shots
            .iter()
            .map(|s| Monitor {
                area: PxRect {
                    x: s.origin.x,
                    y: s.origin.y,
                    w: s.image.width(),
                    h: s.image.height(),
                },
                scale: s.scale,
            })
            .collect();
        let ids: Vec<u32> = shots.iter().map(|s| s.id).collect();
        drop(shots);

        self.windows.retain(|w| ids.contains(&w.monitor));
        for (&id, m) in ids.iter().zip(&monitors) {
            match self.windows.iter_mut().find(|w| w.monitor == id) {
                Some(w) => w.place(m.area, event_loop),
                None => match MonitorWindow::create(event_loop, id, m.area) {
                    Ok(w) => self.windows.push(w),
                    Err(e) => error!("overlay window for monitor {id}: {e}"),
                },
            }
        }
        let context = match &self.context {
            Some(c) => c,
            None => match Context::new(event_loop.owned_display_handle()) {
                Ok(c) => self.context.insert(c),
                Err(e) => return error!("softbuffer context: {e}"),
            },
        };
        let mut session = Session::new(
            desktop,
            monitors,
            self.font.clone(),
            captured_at,
            window::double_click_time(),
        );
        // A click before the first mouse move must still start a selection.
        if let Some(p) = window::cursor_pos() {
            session.moved(p);
        }
        // Every window is painted in full below; start damage tracking from that frame.
        session.take_damage();
        let mut shown = 0;
        for w in &mut self.windows {
            if let Err(e) = w.prepare(context, session.desktop()) {
                error!("overlay surface: {e}");
                continue;
            }
            w.window().set_cursor(session.cursor_icon());
            w.show();
            match w.present(&session.scene()) {
                Ok(()) => shown += 1,
                Err(e) => error!("overlay present: {e}"),
            }
        }
        if shown == 0 {
            self.windows.iter_mut().for_each(MonitorWindow::release);
            return error!("capture failed: no overlay window could be shown");
        }
        info!("overlay_visible_ms={}", started.elapsed().as_millis());
        if let Some(w) = self.windows.first() {
            w.focus();
        }
        self.session = Some(session);
    }

    fn apply(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Nothing => {}
            Outcome::Redraw => self.invalidate(),
            Outcome::Finish(action) => self.finish(action),
        }
    }

    /// Repaints only the windows touched by what changed.
    fn invalidate(&mut self) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        if let Some(damage) = session.take_damage() {
            for w in self
                .windows
                .iter()
                .filter(|w| w.area.intersect(&damage).is_some())
            {
                w.request_redraw();
            }
        }
        let editing = session.editing();
        if editing != self.ime {
            self.ime = editing;
            self.windows
                .iter()
                .for_each(|w| w.window().set_ime_allowed(editing));
        }
    }

    fn finish(&mut self, action: Action) {
        let Some(session) = self.session.take() else {
            return;
        };
        self.close_windows();
        deliver(&*self.on_result, session.finish(action));
    }

    /// Hides every window and frees the capture's pixel buffers.
    fn close_windows(&mut self) {
        for w in &mut self.windows {
            w.release();
        }
        if self.ime {
            self.ime = false;
            self.windows
                .iter()
                .for_each(|w| w.window().set_ime_allowed(false));
        }
    }

    /// Runs `f`; a panic inside it is logged and aborts the open capture instead of
    /// unwinding, which would kill the overlay thread and every future capture.
    fn guarded(&mut self, what: &str, f: impl FnOnce(&mut Self)) {
        if let Err(panic) = catch_unwind(AssertUnwindSafe(|| f(self))) {
            error!(
                "overlay {what} handler panicked, capture aborted: {}",
                panic_message(&*panic)
            );
            self.session = None;
            self.close_windows();
        }
    }

    fn on_window_event(&mut self, id: WindowId, event: WindowEvent) {
        let Some(idx) = self.windows.iter().position(|w| w.id() == id) else {
            return;
        };
        if let WindowEvent::ScaleFactorChanged {
            mut inner_size_writer,
            ..
        } = event
        {
            // Keep covering the monitor exactly, in physical pixels, whatever the DPI.
            let area = self.windows[idx].area;
            let _ = inner_size_writer.request_inner_size(PhysicalSize::new(area.w, area.h));
            return;
        }
        if let WindowEvent::ModifiersChanged(m) = event {
            self.modifiers = m.state();
            return;
        }
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let outcome = match event {
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.windows[idx].present(&session.scene()) {
                    error!("overlay present: {e}");
                }
                Outcome::Nothing
            }
            WindowEvent::CursorMoved { position, .. } => {
                let w = &self.windows[idx];
                let outcome = session.moved(w.to_desktop(position));
                w.window().set_cursor(session.cursor_icon());
                outcome
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => session.pressed(),
                ElementState::Released => session.released(),
            },
            WindowEvent::KeyboardInput { event, .. } => {
                decode_key(&event, self.modifiers).map_or(Outcome::Nothing, |k| session.key(k))
            }
            WindowEvent::Ime(Ime::Commit(text)) if session.editing() => {
                session.key(Key::Text(text))
            }
            WindowEvent::CloseRequested => Outcome::Finish(Action::Close),
            _ => Outcome::Nothing,
        };
        self.apply(outcome);
    }
}

/// Maps a key press to an overlay command.
fn decode_key(event: &KeyEvent, modifiers: ModifiersState) -> Option<Key> {
    if event.state != ElementState::Pressed {
        return None;
    }
    match event.logical_key {
        WinitKey::Named(NamedKey::Escape) => return Some(Key::Escape),
        WinitKey::Named(NamedKey::Enter) => return Some(Key::Enter),
        WinitKey::Named(NamedKey::Backspace) => return Some(Key::Backspace),
        _ => {}
    }
    // AltGr arrives as Ctrl+Alt on Windows: treat it as typing, not a shortcut.
    if modifiers.control_key() && !modifiers.alt_key() {
        let WinitKey::Character(c) = event.key_without_modifiers() else {
            return None;
        };
        return match c.to_lowercase().as_str() {
            "c" => Some(Key::Copy),
            "s" => Some(Key::SaveAs),
            "z" => Some(Key::Undo),
            _ => None,
        };
    }
    let text = event.text.as_ref()?;
    (!text.is_empty() && !text.chars().any(char::is_control)).then(|| Key::Text(text.to_string()))
}

impl ApplicationHandler<UserEvent> for Overlay {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {}

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        self.guarded("request", |o| match event {
            UserEvent::Capture => o.capture(event_loop),
            UserEvent::SetHotkeys(cfg, reply) => {
                // The caller may have stopped waiting; nothing to do then.
                let _ = reply.send(o.hotkeys.apply(&cfg));
            }
            #[cfg(not(windows))]
            UserEvent::Hotkey(id, state) => {
                if o.hotkeys.triggers(id, state) {
                    o.capture(event_loop);
                }
            }
        });
    }

    #[cfg(windows)]
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // The hotkey's hidden window lives on this thread, so its WM_HOTKEY was just
        // dispatched by this loop; the event sits in global-hotkey's channel.
        if self.hotkeys.poll() {
            self.guarded("hotkey", |o| o.capture(event_loop));
        }
    }

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.guarded("input", |o| o.on_window_event(id, event));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDateTime;
    use image::RgbaImage;
    use std::time::Duration;

    fn session() -> Session {
        let area = PxRect {
            x: 0,
            y: 0,
            w: 4,
            h: 4,
        };
        let desktop = crate::render::Desktop {
            origin: crate::geom::PxPoint { x: 0, y: 0 },
            image: RgbaImage::new(4, 4),
        };
        let monitors = vec![Monitor { area, scale: 1.0 }];
        Session::new(
            desktop,
            monitors,
            None,
            NaiveDateTime::default(),
            Duration::from_millis(500),
        )
    }

    #[test]
    fn panic_in_a_handler_aborts_the_capture_and_keeps_the_overlay_alive() {
        let mut overlay = Overlay::new(Box::new(|_| {}), Hotkeys::new(|| {}));
        overlay.session = Some(session());
        overlay.guarded("test", |_| panic!("paint bug"));
        assert!(overlay.session.is_none());
        let mut ran = false;
        overlay.guarded("test", |_| ran = true);
        assert!(ran);
    }
}
