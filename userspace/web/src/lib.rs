//! Browser-Vorschau von LucentOS Core. Hier läuft derselbe Code wie im System: der Desktop
//! aus lucent-shell (Leiste, Startmenü, Suche, Fenster, Sperrbildschirm, Mitteilungen) und die
//! Einstellungs-App. Nur was ein Browser nicht kann (Prozesse, Dateien, Hardware), fehlt.
//!
//! Schnittstelle für JavaScript (alles im linearen Speicher):
//!   alloc(n) → Zeiger · font(name, len, data, len) · init(w, h, zone_min)
//!   frame(ms) → 1, wenn sich das Bild geändert hat · pixels() → Zeiger auf w*h u32 (0xAARRGGBB)
//!   pointer(x, y) · button(code, gedrückt) · key(evdev-code, gedrückt) · scroll(dx, dy)
//! Importiert: env.lucent_now_ms() (Date.now()).

#![cfg(target_arch = "wasm32")]
#![allow(dead_code, unused_imports, clippy::all)]

#[path = "../../shell/src/apps.rs"]
mod apps;
#[path = "../../shell/src/calc.rs"]
mod calc;
#[path = "../../shell/src/desktop.rs"]
mod desktop;
#[path = "../../shell/src/lock.rs"]
mod lock;
#[path = "../../shell/src/notify.rs"]
mod notify;
#[path = "../../settings/src/main.rs"]
mod settings_app;

use desktop::{Action, Desktop};
use lucent_ui::canvas::Image;
use settings_app::web::SettingsApp;
use std::cell::RefCell;

#[link(wasm_import_module = "env")]
extern "C" {
    fn lucent_now_ms() -> f64;
}

struct Settings {
    id: u32,
    app: SettingsApp,
    size: (i32, i32),
}

struct Web {
    desk: Desktop,
    frame: Image,
    start: f64,
    settings: Option<Settings>,
    changed: bool,
    next_status: u64,
}

thread_local! {
    static WEB: RefCell<Option<Web>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Web) -> R) -> Option<R> {
    WEB.with(|w| w.borrow_mut().as_mut().map(f))
}

impl Web {
    fn now(&self) -> u64 {
        (unsafe { lucent_now_ms() } - self.start).max(0.0) as u64
    }

    fn open_settings(&mut self, now: u64) {
        if let Some(s) = &self.settings {
            let id = s.id;
            self.desk.actions.push(Action::Focus(Some(id)));
            return;
        }
        let k = self.desk.s;
        let (lw, lh) = settings_app::web::SIZE;
        let (w, h) = ((lw as f32 * k) as i32, (lh as f32 * k) as i32);
        let id = self.desk.add_window("Einstellungen", "lucent-settings", w, h, true, now);
        let mut app = SettingsApp::new();
        app.set_scale(k);
        self.settings = Some(Settings { id, app, size: (w, h) });
        self.redraw_settings();
    }

    fn redraw_settings(&mut self) {
        let Some(s) = &mut self.settings else { return };
        let (w, h) = s.size;
        if w <= 0 || h <= 0 {
            return;
        }
        let mut img = Image::new(w, h);
        s.app.draw(&mut img.px, w, h);
        let id = s.id;
        self.desk.set_content(id, img);
        // Geänderte Einstellungen gelten sofort auch für den Desktop (wie im System).
        if s.app.settings() != &self.desk.settings {
            self.desk.settings = s.app.settings().clone();
            self.desk.reload_settings();
            self.desk.damage_all();
        }
    }

    /// Aufträge des Desktops ausführen – im System erledigt das lucent-shell mit Wayland
    fn actions(&mut self, now: u64) {
        let acts = std::mem::take(&mut self.desk.actions);
        for a in acts {
            let sid = self.settings.as_ref().map(|s| s.id);
            match a {
                Action::Launch(exec) => {
                    if exec.contains("lucent-settings") {
                        self.open_settings(now);
                    } else {
                        let name = exec.split_whitespace().next().unwrap_or("").rsplit('/').next().unwrap_or("").to_string();
                        self.desk.notify("system", "Im Browser nicht verfügbar", &format!("„{name}“ läuft nur im echten System"), now);
                    }
                }
                Action::Close(id) => {
                    if sid == Some(id) {
                        self.settings = None;
                    }
                    self.desk.remove_window(id, now);
                }
                Action::Configure(id, w, h, _) if sid == Some(id) => {
                    if let Some(s) = &mut self.settings {
                        s.size = (w, h);
                    }
                    self.redraw_settings();
                }
                Action::PointerToClient(id, x, y) if sid == Some(id) => {
                    let k = self.desk.s;
                    if let Some(s) = &mut self.settings {
                        s.app.motion(x / k, y / k);
                    }
                }
                Action::ButtonToClient(id, code, pressed) if sid == Some(id) && code == 0x110 => {
                    if let Some(s) = &mut self.settings {
                        s.app.button(pressed);
                    }
                }
                Action::ScrollToClient(id, _, dy) if sid == Some(id) => {
                    let k = self.desk.s;
                    if let Some(s) = &mut self.settings {
                        let vh = s.size.1 as f32 / k;
                        s.app.scroll(dy, vh);
                    }
                }
                Action::KeyToClient(id, code, pressed) if sid == Some(id) => {
                    if let Some(s) = &mut self.settings {
                        s.app.key(code, pressed);
                    }
                }
                Action::Focus(Some(id)) if sid != Some(id) => {}
                Action::Focus(None) => {
                    if let Some(s) = &mut self.settings {
                        s.app.leave();
                    }
                }
                Action::Unlock(_) => self.desk.unlock_result("ok", now),
                Action::Lock => {
                    let animate = self.desk.settings.bool("anim.enabled");
                    self.desk.lock(true, now, animate);
                }
                Action::PowerOff | Action::Reboot | Action::Sleep => {
                    self.desk.notify("system", "Vorschau", "Ausschalten, Neustart und Ruhemodus gibt es nur im echten System", now)
                }
                _ => {}
            }
        }
        if self.settings.as_mut().is_some_and(|s| s.app.take_dirty()) {
            self.redraw_settings();
        }
    }
}

#[no_mangle]
pub extern "C" fn alloc(n: usize) -> *mut u8 {
    let mut v = vec![0u8; n];
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// Schrift übergeben (Speicher stammt aus `alloc` und wird übernommen)
#[no_mangle]
pub unsafe extern "C" fn font(name: *mut u8, name_len: usize, data: *mut u8, len: usize) {
    let name = String::from_utf8_lossy(std::slice::from_raw_parts(name, name_len)).into_owned();
    let data = Vec::from_raw_parts(data, len, len);
    lucent_ui::font::register(&name, data);
}

#[no_mangle]
pub extern "C" fn init(w: i32, h: i32, zone_minutes: i32) {
    lucent_ui::time::FALLBACK_OFFSET.store(zone_minutes * 60, std::sync::atomic::Ordering::Relaxed);
    let mut desk = Desktop::new(w, h, "/usr/share/fonts/lucent");
    let s = desktop::scale_for(&desk.settings, h);
    desk.set_scale(s);
    let start = unsafe { lucent_now_ms() };
    let mut web = Web { desk, frame: Image::new(w, h), start, settings: None, changed: true, next_status: 0 };
    let now = web.now();
    web.desk.notify("system", "Willkommen bei LucentOS Core", "Browser-Vorschau – derselbe Code wie im System", now);
    WEB.with(|x| *x.borrow_mut() = Some(web));
}

#[no_mangle]
pub extern "C" fn frame(_ms: f64) -> i32 {
    with(|web| {
        let now = web.now();
        lucent_ui::time::TICKS.store(now, std::sync::atomic::Ordering::Relaxed);
        if now >= web.next_status {
            let secs = web.desk.refresh_status();
            web.next_status = now + secs.clamp(1, 60) * 1000;
        }
        web.actions(now);
        let animating = web.desk.animating(now);
        if web.desk.has_damage() || animating {
            let dmg = web.desk.take_damage();
            let mut cv = web.frame.canvas();
            web.desk.render(&mut cv, dmg, now);
            web.actions(now);
            return 1;
        }
        0
    })
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn pixels() -> *const u32 {
    with(|w| w.frame.px.as_ptr()).unwrap_or(std::ptr::null())
}

#[no_mangle]
pub extern "C" fn pointer(x: f32, y: f32) {
    with(|w| {
        let now = w.now();
        w.desk.tick(now);
        w.desk.pointer_motion(x, y);
        w.actions(now);
    });
}

#[no_mangle]
pub extern "C" fn button(code: u32, pressed: i32) {
    with(|w| {
        let now = w.now();
        w.desk.button(code as u16, pressed != 0, now);
        w.actions(now);
    });
}

#[no_mangle]
pub extern "C" fn key(code: u32, pressed: i32) {
    with(|w| {
        let now = w.now();
        w.desk.key(code as u16, pressed != 0, now);
        w.actions(now);
    });
}

#[no_mangle]
pub extern "C" fn scroll(dx: f32, dy: f32) {
    with(|w| {
        w.desk.scroll(dx, dy);
        let now = w.now();
        w.actions(now);
    });
}
