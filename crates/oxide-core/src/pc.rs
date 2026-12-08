//! PC control: lets an agent see the screen and drive the mouse and keyboard.
//!
//! Safety model, in layers:
//! 1. Off by default. Nothing here acts until the user arms it (settings or the HALT button
//!    area); arming is never remembered across restarts.
//! 2. Every input action (click, type, key, scroll) goes through the execution gate in ASK
//!    and AUTO-EDIT modes, so the user approves each one unless they chose FULL AUTO.
//! 3. Kill switches: the HALT PC button, `POST /api/pc-control/halt`, and the failsafe corner:
//!    moving the real mouse into the top-left corner of the primary screen disarms at once,
//!    even in the middle of a sequence.
//!
//! Coordinates the agent sees and sends are screenshot pixels (the primary monitor, scaled
//! down to at most [`SHOT_MAX_W`] wide); they are mapped back to real screen positions here.

// The headless server build keeps the shared types and checks but none of the backends.
#![cfg_attr(not(feature = "desktop"), allow(dead_code, unused_imports))]

#[cfg(feature = "desktop")]
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use oxide_protocol::OxideEvent;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;

/// Screenshots are scaled down to this width: enough to read UI text, small enough to send.
pub const SHOT_MAX_W: u32 = 1280;
/// The failsafe corner: the cursor within this many pixels of (0, 0) halts PC control.
const FAILSAFE_PX: i32 = 3;
/// Longest text one `type` action may send.
const MAX_TYPE_CHARS: usize = 2000;

#[derive(Debug, thiserror::Error)]
pub enum PcError {
    #[error("PC control is off. Turn it on in Settings → PC CONTROL first.")]
    NotArmed,
    #[error("PC control halted: the mouse is in the failsafe corner (top-left).")]
    Failsafe,
    #[error("PC control is locked to \"{0}\"; action refused outside that window.")]
    WindowLocked(String),
    #[error("{0}")]
    Other(String),
}

/// What every screen/input call answers in the headless server build.
#[cfg(not(feature = "desktop"))]
fn unavailable() -> PcError {
    PcError::Other("PC control is not available on the server".into())
}

fn other(e: impl std::fmt::Display) -> PcError {
    PcError::Other(e.to_string())
}

/// One screenshot, ready to show a person or a model.
#[derive(Debug, Clone, Serialize)]
pub struct Shot {
    /// Base64 JPEG.
    pub jpeg_b64: String,
    pub width: u32,
    pub height: u32,
    /// Real size of the captured screen, in physical pixels.
    pub screen_width: u32,
    pub screen_height: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct WindowInfo {
    pub title: String,
    pub app: String,
    pub focused: bool,
    pub minimized: bool,
    /// Position and size in screenshot pixels (so the agent can click inside it).
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct PcStatus {
    pub armed: bool,
    pub screen_width: u32,
    pub screen_height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked_app: Option<String>,
}

/// Where the primary monitor is and how screenshot pixels map onto it.
#[derive(Debug, Clone, Copy)]
struct Geometry {
    /// Monitor origin and size in physical pixels.
    mx: i32,
    my: i32,
    mw: u32,
    mh: u32,
    /// Screenshot size.
    sw: u32,
    sh: u32,
}

impl Geometry {
    fn of(mw: u32, mh: u32, mx: i32, my: i32) -> Self {
        let sw = mw.clamp(1, SHOT_MAX_W);
        let sh = ((u64::from(mh) * u64::from(sw)) / u64::from(mw.max(1))).max(1) as u32;
        Self { mx, my, mw, mh, sw, sh }
    }

    /// Screenshot pixel → physical screen pixel.
    fn to_screen(self, x: f64, y: f64) -> (i32, i32) {
        let x = x.clamp(0.0, f64::from(self.sw - 1));
        let y = y.clamp(0.0, f64::from(self.sh - 1));
        let fx = f64::from(self.mw) / f64::from(self.sw);
        let fy = f64::from(self.mh) / f64::from(self.sh);
        (self.mx + (x * fx).round() as i32, self.my + (y * fy).round() as i32)
    }

    /// Physical screen pixel → screenshot pixel.
    fn to_shot(self, x: i32, y: i32) -> (i32, i32) {
        let fx = f64::from(self.sw) / f64::from(self.mw);
        let fy = f64::from(self.sh) / f64::from(self.mh);
        (
            (f64::from(x - self.mx) * fx).round() as i32,
            (f64::from(y - self.my) * fy).round() as i32,
        )
    }
}

pub struct PcControl {
    armed: Arc<AtomicBool>,
    events: broadcast::Sender<OxideEvent>,
    /// Serializes input so two agents never interleave keystrokes.
    input: Mutex<()>,
    /// Optional window-scoped lock: when set, agents may only touch windows matching this app/title.
    locked_app: Mutex<Option<String>>,
}

impl PcControl {
    pub fn new(events: broadcast::Sender<OxideEvent>) -> Self {
        Self {
            armed: Arc::new(AtomicBool::new(false)),
            events,
            input: Mutex::new(()),
            locked_app: Mutex::new(None),
        }
    }

    pub fn locked_app(&self) -> Option<String> {
        self.locked_app.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_locked_app(&self, app: Option<String>) -> Option<String> {
        let cleaned = app.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let mut lock = self.locked_app.lock().unwrap_or_else(|e| e.into_inner());
        *lock = cleaned.clone();
        cleaned
    }

    pub fn is_armed(&self) -> bool {
        self.armed.load(Ordering::SeqCst)
    }

    /// Turns PC control on or off. Arming starts the failsafe-corner watcher.
    pub fn set_armed(&self, on: bool) -> bool {
        let was = self.armed.swap(on, Ordering::SeqCst);
        if on && !was {
            self.spawn_failsafe_watcher();
        }
        on
    }

    /// Disarms and tells every client why.
    pub fn halt(&self, reason: impl Into<String>) {
        self.armed.store(false, Ordering::SeqCst);
        *self.locked_app.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let _ = self.events.send(OxideEvent::PcControlHalted { reason: reason.into() });
    }

    /// Watches the real cursor while armed; the top-left corner disarms immediately.
    #[cfg(not(feature = "desktop"))]
    fn spawn_failsafe_watcher(&self) {}

    #[cfg(feature = "desktop")]
    fn spawn_failsafe_watcher(&self) {
        let armed = Arc::clone(&self.armed);
        let events = self.events.clone();
        let _ = std::thread::Builder::new().name("pc-failsafe".into()).spawn(move || {
            let Ok(enigo) = Enigo::new(&Settings::default()) else { return };
            while armed.load(Ordering::SeqCst) {
                if let Ok((x, y)) = enigo.location()
                    && x <= FAILSAFE_PX
                    && y <= FAILSAFE_PX
                {
                    armed.store(false, Ordering::SeqCst);
                    let _ = events.send(OxideEvent::PcControlHalted {
                        reason: "Mouse moved to the failsafe corner".into(),
                    });
                    break;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        });
    }

    pub async fn status(&self) -> PcStatus {
        let (w, h) = tokio::task::spawn_blocking(|| primary_geometry().map(|g| (g.mw, g.mh)).unwrap_or((0, 0)))
            .await
            .unwrap_or((0, 0));
        PcStatus {
            armed: self.is_armed(),
            screen_width: w,
            screen_height: h,
            locked_app: self.locked_app(),
        }
    }

    /// Read-only list of open windows for the Settings UI window-lock picker.
    pub async fn list_windows_preview(&self) -> Result<Vec<WindowInfo>, PcError> {
        tokio::task::spawn_blocking(list_windows).await.map_err(other)?
    }

    /// Screenshot of the primary monitor. Seeing is allowed only while armed too: the screen
    /// can show anything, so an agent sees it only after the user turned PC control on.
    pub async fn screenshot(&self) -> Result<Shot, PcError> {
        self.check_armed()?;
        tokio::task::spawn_blocking(capture_primary).await.map_err(other)?
    }

    /// Screenshot for the person at the settings panel (no arming needed: it's their screen).
    pub async fn preview(&self) -> Result<Shot, PcError> {
        tokio::task::spawn_blocking(capture_primary).await.map_err(other)?
    }

    /// Visible windows, top-most first, in screenshot coordinates.
    pub async fn windows(&self) -> Result<Vec<WindowInfo>, PcError> {
        self.check_armed()?;
        tokio::task::spawn_blocking(list_windows).await.map_err(other)?
    }

    #[cfg(feature = "desktop")]
    pub async fn click(&self, x: f64, y: f64, button: &str, double: bool) -> Result<String, PcError> {
        let btn = match button {
            "" | "left" => Button::Left,
            "right" => Button::Right,
            "middle" => Button::Middle,
            other => return Err(PcError::Other(format!("unknown button {other:?}"))),
        };
        self.with_input(Some((x, y)), move |enigo, g| {
            let (sx, sy) = g.to_screen(x, y);
            enigo.move_mouse(sx, sy, Coordinate::Abs).map_err(other)?;
            std::thread::sleep(Duration::from_millis(40));
            enigo.button(btn, Direction::Click).map_err(other)?;
            if double {
                std::thread::sleep(Duration::from_millis(60));
                enigo.button(btn, Direction::Click).map_err(other)?;
            }
            Ok(format!("{}clicked at ({x:.0}, {y:.0})", if double { "double-" } else { "" }))
        })
        .await
    }

    #[cfg(feature = "desktop")]
    pub async fn move_to(&self, x: f64, y: f64) -> Result<String, PcError> {
        self.with_input(Some((x, y)), move |enigo, g| {
            let (sx, sy) = g.to_screen(x, y);
            enigo.move_mouse(sx, sy, Coordinate::Abs).map_err(other)?;
            Ok(format!("moved to ({x:.0}, {y:.0})"))
        })
        .await
    }

    #[cfg(feature = "desktop")]
    pub async fn type_text(&self, text: &str) -> Result<String, PcError> {
        if text.chars().count() > MAX_TYPE_CHARS {
            return Err(PcError::Other(format!("text too long (max {MAX_TYPE_CHARS} characters)")));
        }
        let text = text.to_string();
        self.with_input(None, move |enigo, _| {
            enigo.text(&text).map_err(other)?;
            Ok(format!("typed {} characters", text.chars().count()))
        })
        .await
    }

    /// A key or combo such as `enter`, `ctrl+s`, `alt+tab`, `ctrl+shift+t`.
    #[cfg(feature = "desktop")]
    pub async fn key(&self, combo: &str) -> Result<String, PcError> {
        let keys = parse_combo(combo)?;
        let combo = combo.to_string();
        self.with_input(None, move |enigo, _| {
            let (mods, last) = keys.split_at(keys.len() - 1);
            for k in mods {
                enigo.key(*k, Direction::Press).map_err(other)?;
            }
            let res = enigo.key(last[0], Direction::Click).map_err(other);
            // Always release modifiers, even if the main key failed.
            for k in mods.iter().rev() {
                let _ = enigo.key(*k, Direction::Release);
            }
            res?;
            Ok(format!("pressed {combo}"))
        })
        .await
    }

    /// Scrolls at the cursor (or at x, y if given). Positive `dy` scrolls down, in notches.
    #[cfg(feature = "desktop")]
    pub async fn scroll(&self, dy: i32, at: Option<(f64, f64)>) -> Result<String, PcError> {
        let dy = dy.clamp(-50, 50);
        self.with_input(at, move |enigo, g| {
            if let Some((x, y)) = at {
                let (sx, sy) = g.to_screen(x, y);
                enigo.move_mouse(sx, sy, Coordinate::Abs).map_err(other)?;
            }
            enigo.scroll(dy, Axis::Vertical).map_err(other)?;
            Ok(format!("scrolled {dy}"))
        })
        .await
    }

    #[cfg(not(feature = "desktop"))]
    pub async fn click(&self, _x: f64, _y: f64, _button: &str, _double: bool) -> Result<String, PcError> {
        self.check_armed()?;
        Err(unavailable())
    }

    #[cfg(not(feature = "desktop"))]
    pub async fn move_to(&self, _x: f64, _y: f64) -> Result<String, PcError> {
        self.check_armed()?;
        Err(unavailable())
    }

    #[cfg(not(feature = "desktop"))]
    pub async fn type_text(&self, _text: &str) -> Result<String, PcError> {
        self.check_armed()?;
        Err(unavailable())
    }

    #[cfg(not(feature = "desktop"))]
    pub async fn key(&self, _combo: &str) -> Result<String, PcError> {
        self.check_armed()?;
        Err(unavailable())
    }

    #[cfg(not(feature = "desktop"))]
    pub async fn scroll(&self, _dy: i32, _at: Option<(f64, f64)>) -> Result<String, PcError> {
        self.check_armed()?;
        Err(unavailable())
    }

    fn check_armed(&self) -> Result<(), PcError> {
        if self.is_armed() { Ok(()) } else { Err(PcError::NotArmed) }
    }

    /// Runs one input action on a blocking thread, with the armed, window-lock, and failsafe
    /// checks immediately before it.
    #[cfg(feature = "desktop")]
    async fn with_input<F>(&self, point: Option<(f64, f64)>, f: F) -> Result<String, PcError>
    where
        F: FnOnce(&mut Enigo, Geometry) -> Result<String, PcError> + Send + 'static,
    {
        self.check_armed()?;
        let locked = self.locked_app();
        if locked.is_some() {
            let wins = tokio::task::spawn_blocking(list_windows).await.map_err(other)??;
            check_window_lock(locked.as_deref(), &wins, point)?;
        }
        let _guard = self.input.lock().unwrap_or_else(|e| e.into_inner());
        let armed = Arc::clone(&self.armed);
        let res = tokio::task::block_in_place(move || {
            let mut g = primary_geometry()?;
            let mut enigo = Enigo::new(&Settings::default()).map_err(other)?;
            // enigo works in this process's coordinate space, which is logical pixels when
            // the process is not DPI-aware; rescale the physical monitor size into it.
            if let Ok((dw, dh)) = enigo.main_display()
                && dw > 0
                && dh > 0
            {
                g.mx = (f64::from(g.mx) * f64::from(dw) / f64::from(g.mw)).round() as i32;
                g.my = (f64::from(g.my) * f64::from(dh) / f64::from(g.mh)).round() as i32;
                g.mw = dw as u32;
                g.mh = dh as u32;
            }
            if let Ok((x, y)) = enigo.location()
                && x <= FAILSAFE_PX
                && y <= FAILSAFE_PX
            {
                armed.store(false, Ordering::SeqCst);
                return Err(PcError::Failsafe);
            }
            f(&mut enigo, g)
        });
        if matches!(res, Err(PcError::Failsafe)) {
            self.halt("Mouse moved to the failsafe corner");
        }
        res
    }
}

#[cfg(feature = "desktop")]
fn primary_monitor() -> Result<xcap::Monitor, PcError> {
    let monitors = xcap::Monitor::all().map_err(other)?;
    let mut fallback = None;
    for m in monitors {
        if m.is_primary().unwrap_or(false) {
            return Ok(m);
        }
        fallback.get_or_insert(m);
    }
    fallback.ok_or_else(|| PcError::Other("no monitor found".into()))
}

#[cfg(not(feature = "desktop"))]
fn primary_geometry() -> Result<Geometry, PcError> {
    Err(unavailable())
}

#[cfg(not(feature = "desktop"))]
fn capture_primary() -> Result<Shot, PcError> {
    Err(unavailable())
}

#[cfg(not(feature = "desktop"))]
fn list_windows() -> Result<Vec<WindowInfo>, PcError> {
    Err(unavailable())
}

#[cfg(feature = "desktop")]
fn primary_geometry() -> Result<Geometry, PcError> {
    let m = primary_monitor()?;
    Ok(Geometry::of(
        m.width().map_err(other)?,
        m.height().map_err(other)?,
        m.x().map_err(other)?,
        m.y().map_err(other)?,
    ))
}

#[cfg(feature = "desktop")]
fn capture_primary() -> Result<Shot, PcError> {
    use base64::Engine as _;
    let m = primary_monitor()?;
    let img = m.capture_image().map_err(other)?;
    let g = Geometry::of(img.width(), img.height(), 0, 0);
    let small = if g.sw == img.width() {
        img
    } else {
        image::imageops::resize(&img, g.sw, g.sh, image::imageops::FilterType::Triangle)
    };
    let rgb = image::DynamicImage::ImageRgba8(small).to_rgb8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 70)
        .encode_image(&rgb)
        .map_err(other)?;
    Ok(Shot {
        jpeg_b64: base64::engine::general_purpose::STANDARD.encode(&jpeg),
        width: g.sw,
        height: g.sh,
        screen_width: g.mw,
        screen_height: g.mh,
    })
}

#[cfg(feature = "desktop")]
fn list_windows() -> Result<Vec<WindowInfo>, PcError> {
    let g = primary_geometry()?;
    let mut out = Vec::new();
    for w in xcap::Window::all().map_err(other)? {
        let title = w.title().unwrap_or_default();
        let (width, height) = (w.width().unwrap_or(0), w.height().unwrap_or(0));
        if title.trim().is_empty() || width < 40 || height < 40 {
            continue;
        }
        let (x, y) = g.to_shot(w.x().unwrap_or(0), w.y().unwrap_or(0));
        let (x2, y2) = g.to_shot(
            w.x().unwrap_or(0) + width as i32,
            w.y().unwrap_or(0) + height as i32,
        );
        out.push(WindowInfo {
            title,
            app: w.app_name().unwrap_or_default(),
            focused: w.is_focused().unwrap_or(false),
            minimized: w.is_minimized().unwrap_or(false),
            x,
            y,
            width: x2 - x,
            height: y2 - y,
        });
        if out.len() >= 60 {
            break;
        }
    }
    Ok(out)
}

/// `ctrl+shift+t` → [Control, Shift, Unicode('t')]. The last key is the one pressed.
#[cfg(feature = "desktop")]
fn parse_combo(combo: &str) -> Result<Vec<Key>, PcError> {
    let parts: Vec<&str> = combo.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() || parts.len() > 4 {
        return Err(PcError::Other(format!("bad key combo {combo:?}")));
    }
    parts.iter().map(|p| key_named(p)).collect()
}

#[cfg(feature = "desktop")]
fn key_named(name: &str) -> Result<Key, PcError> {
    let lower = name.to_ascii_lowercase();
    let k = match lower.as_str() {
        "ctrl" | "control" => Key::Control,
        "shift" => Key::Shift,
        "alt" | "option" => Key::Alt,
        "win" | "meta" | "cmd" | "super" => Key::Meta,
        "enter" | "return" => Key::Return,
        "tab" => Key::Tab,
        "esc" | "escape" => Key::Escape,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "space" => Key::Space,
        "up" => Key::UpArrow,
        "down" => Key::DownArrow,
        "left" => Key::LeftArrow,
        "right" => Key::RightArrow,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "pgup" => Key::PageUp,
        "pagedown" | "pgdn" => Key::PageDown,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        _ => {
            let mut chars = name.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => Key::Unicode(c.to_ascii_lowercase()),
                _ => return Err(PcError::Other(format!("unknown key {name:?}"))),
            }
        }
    };
    Ok(k)
}

/// Enforces the optional window-scoped PC control lock:
/// - If `locked` is `Some(target)`, pointer actions at `(x, y)` must land inside a visible
///   window whose app name or title contains `target` (case-insensitive).
/// - Keyboard actions (`point == None`) require a matching window to be focused.
pub fn check_window_lock(
    locked: Option<&str>,
    windows: &[WindowInfo],
    point: Option<(f64, f64)>,
) -> Result<(), PcError> {
    let Some(target) = locked.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    let needle = target.to_lowercase();
    let matching: Vec<&WindowInfo> = windows
        .iter()
        .filter(|w| {
            !w.minimized
                && (w.app.to_lowercase().contains(&needle)
                    || w.title.to_lowercase().contains(&needle))
        })
        .collect();
    if matching.is_empty() {
        return Err(PcError::WindowLocked(target.to_string()));
    }
    if let Some((px, py)) = point {
        let inside = matching.iter().any(|w| {
            let x0 = f64::from(w.x);
            let y0 = f64::from(w.y);
            let x1 = x0 + f64::from(w.width.max(0));
            let y1 = y0 + f64::from(w.height.max(0));
            px >= x0 && px <= x1 && py >= y0 && py <= y1
        });
        if !inside {
            return Err(PcError::WindowLocked(target.to_string()));
        }
    } else if !matching.iter().any(|w| w.focused) {
        return Err(PcError::WindowLocked(target.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_maps_both_ways() {
        let g = Geometry::of(2560, 1440, 0, 0);
        assert_eq!((g.sw, g.sh), (1280, 720));
        assert_eq!(g.to_screen(640.0, 360.0), (1280, 720));
        assert_eq!(g.to_shot(1280, 720), (640, 360));
        // Out-of-range coordinates are clamped onto the screen.
        assert_eq!(g.to_screen(-5.0, 99999.0), (0, 1438));
        // A secondary-monitor origin is added back.
        let g = Geometry::of(1920, 1080, -1920, 0);
        assert_eq!(g.to_screen(0.0, 0.0), (-1920, 0));
        // Small screens are not upscaled.
        let g = Geometry::of(1024, 768, 0, 0);
        assert_eq!((g.sw, g.sh), (1024, 768));
    }

    #[test]
    #[cfg(feature = "desktop")]
    fn key_combos_parse() {
        assert_eq!(parse_combo("ctrl+shift+T").unwrap(), vec![Key::Control, Key::Shift, Key::Unicode('t')]);
        assert_eq!(parse_combo("Enter").unwrap(), vec![Key::Return]);
        assert_eq!(parse_combo("alt + f4").unwrap(), vec![Key::Alt, Key::F4]);
        assert!(parse_combo("ctrl+banana").is_err());
        assert!(parse_combo("").is_err());
    }

    #[tokio::test]
    async fn nothing_acts_until_armed() {
        let (tx, _) = broadcast::channel(4);
        let pc = PcControl::new(tx);
        assert!(matches!(pc.screenshot().await, Err(PcError::NotArmed)));
        assert!(matches!(pc.windows().await, Err(PcError::NotArmed)));
        assert!(matches!(pc.click(1.0, 1.0, "left", false).await, Err(PcError::NotArmed)));
        assert!(matches!(pc.type_text("x").await, Err(PcError::NotArmed)));
        assert!(matches!(pc.key("enter").await, Err(PcError::NotArmed)));
    }

    #[tokio::test]
    async fn halt_disarms_and_announces() {
        let (tx, mut rx) = broadcast::channel(4);
        let pc = PcControl::new(tx);
        pc.armed.store(true, Ordering::SeqCst);
        pc.halt("test");
        assert!(!pc.is_armed());
        assert!(matches!(rx.recv().await, Ok(OxideEvent::PcControlHalted { .. })));
    }

    #[test]
    fn window_scope_lock_enforces_focus_and_bounds() {
        let wins = vec![
            WindowInfo {
                title: "Notes - Notepad".into(),
                app: "Notepad".into(),
                focused: true,
                minimized: false,
                x: 100,
                y: 100,
                width: 400,
                height: 300,
            },
            WindowInfo {
                title: "Browser".into(),
                app: "Chrome".into(),
                focused: false,
                minimized: false,
                x: 600,
                y: 100,
                width: 500,
                height: 400,
            },
        ];
        // Unlocked allows everything.
        assert!(check_window_lock(None, &wins, Some((700.0, 200.0))).is_ok());
        // Locked to Notepad: click inside Notepad passes, click inside Chrome is refused.
        assert!(check_window_lock(Some("notepad"), &wins, Some((200.0, 200.0))).is_ok());
        assert!(matches!(
            check_window_lock(Some("notepad"), &wins, Some((700.0, 200.0))),
            Err(PcError::WindowLocked(_))
        ));
        // Keyboard action passes when Notepad is focused, fails when locked to Chrome (unfocused).
        assert!(check_window_lock(Some("notepad"), &wins, None).is_ok());
        assert!(matches!(
            check_window_lock(Some("chrome"), &wins, None),
            Err(PcError::WindowLocked(_))
        ));
    }

    /// Captures the real screen and lists windows. No input is sent.
    #[tokio::test]
    #[ignore = "captures the real screen"]
    async fn pc_live_capture() {
        let (tx, _) = broadcast::channel(4);
        let pc = PcControl::new(tx);
        pc.armed.store(true, Ordering::SeqCst);
        let shot = pc.screenshot().await.expect("screenshot");
        assert!(shot.width > 0 && shot.jpeg_b64.len() > 1000);
        let wins = pc.windows().await.expect("windows");
        eprintln!("{}x{} → {}x{}, {} windows", shot.screen_width, shot.screen_height, shot.width, shot.height, wins.len());
        for w in wins.iter().take(8) {
            eprintln!("  {:?} [{}] at {},{} {}x{}", w.title, w.app, w.x, w.y, w.width, w.height);
        }
    }
}
