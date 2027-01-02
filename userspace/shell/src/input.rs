//! Eingabegeräte direkt über evdev (/dev/input/event*) – ohne libinput.
//!
//! Unterstützt Tastaturen, Mäuse, Touchpads (Bewegung, Tippen zum Klicken, Zwei-Finger-Scrollen)
//! und absolute Zeigegeräte (z. B. das Tablet in QEMU). Neue Geräte werden per inotify erkannt.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use lsys::{ioc, ioctl, iow};

pub const EV_SYN: u16 = 0;
pub const EV_KEY: u16 = 1;
pub const EV_REL: u16 = 2;
pub const EV_ABS: u16 = 3;

const REL_X: u16 = 0;
const REL_Y: u16 = 1;
const REL_HWHEEL: u16 = 6;
const REL_WHEEL: u16 = 8;
const REL_WHEEL_HI_RES: u16 = 11;
const REL_HWHEEL_HI_RES: u16 = 12;

const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const ABS_MT_POSITION_X: u16 = 0x35;

pub const BTN_LEFT: u16 = 0x110;
pub const BTN_RIGHT: u16 = 0x111;
pub const BTN_MIDDLE: u16 = 0x112;
const BTN_MODE: u16 = 0x13c;
const BTN_TOUCH: u16 = 0x14a;
const BTN_TOOL_FINGER: u16 = 0x145;
const BTN_TOOL_DOUBLETAP: u16 = 0x14d;
const BTN_TOOL_TRIPLETAP: u16 = 0x14e;

#[derive(Clone, Copy, Debug)]
pub enum Event {
    /// Relative Bewegung in Pixeln, dahinter roh (ohne Tempo und Beschleunigung) für Spiele
    Motion(f32, f32, f32, f32),
    /// Absolute Position, 0..1
    Absolute(f32, f32),
    Button(u16, bool),
    /// Scrollen in „Zeilen“ (positiv = nach unten / rechts)
    Scroll(f32, f32),
    Key(u16, bool),
    /// Home-Taste eines Controllers
    Guide(bool),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Keyboard,
    Mouse,
    Touchpad,
    Tablet,
    /// Nur für die Home-Taste, alles andere filtert der Kernel (siehe `only_guide`)
    Gamepad,
    Other,
}

struct Device {
    fd: i32,
    path: String,
    kind: Kind,
    abs_x: (i32, i32, i32), // min, max, Auflösung
    abs_y: (i32, i32, i32),
    // Zustand während eines Ereignisblocks
    dx: f32,
    dy: f32,
    sx: f32,
    sy: f32,
    /// Feine Scrollwerte (1/120 Raste), z. B. vom Mac-Trackpad in der Mac-App
    hx: f32,
    hy: f32,
    ax: Option<i32>,
    ay: Option<i32>,
    // Touchpad
    touching: bool,
    fingers: u8,
    last: Option<(i32, i32)>,
    touch_start_ms: u64,
    touch_moved: f32,
    max_fingers: u8,
}

pub struct Input {
    devices: Vec<Device>,
    /// Geprüft und uninteressant (HDMI-Ton, Controller …): Pfad und Kennung der Gerätedatei.
    /// Nicht noch einmal öffnen, solange es dieselbe ist (siehe `close_later`).
    ignored: Vec<(String, (u64, u64, i64, i64))>,
    pub notify_fd: i32,
    pub natural_scroll: bool,
    pub speed: f32,
}

fn eviocgbit(ev: u16, len: usize) -> usize {
    ioc(2, b'E', 0x20 + ev as u8, len)
}
fn eviocgabs(abs: u16) -> usize {
    ioc(2, b'E', 0x40 + abs as u8, 24)
}
const EVIOCGRAB: usize = iow(b'E', 0x90, 4);
fn eviocgprop(len: usize) -> usize {
    ioc(2, b'E', 0x09, len)
}

fn bit(bits: &[u8], n: u16) -> bool {
    bits.get(n as usize / 8).map(|b| b & (1 << (n % 8)) != 0).unwrap_or(false)
}

impl Input {
    pub fn new() -> Input {
        let notify_fd = lsys::inotify_init().unwrap_or(-1);
        if notify_fd >= 0 {
            let _ = lsys::inotify_add_watch(notify_fd, "/dev/input", lsys::IN_CREATE | lsys::IN_DELETE | lsys::IN_ATTRIB);
        }
        let mut i = Input { devices: Vec::new(), ignored: Vec::new(), notify_fd, natural_scroll: false, speed: 1.0 };
        i.rescan();
        i
    }

    pub fn fds(&self) -> Vec<i32> {
        self.devices.iter().map(|d| d.fd).collect()
    }

    /// Neue Geräte öffnen, verschwundene schließen.
    pub fn rescan(&mut self) {
        let mut present = Vec::new();
        if let Ok(rd) = std::fs::read_dir("/dev/input") {
            for e in rd.flatten() {
                let p = e.path().to_string_lossy().into_owned();
                if p.contains("event") {
                    present.push(p);
                }
            }
        }
        self.devices.retain(|d| {
            let keep = present.contains(&d.path);
            if !keep {
                close_later(d.fd);
            }
            keep
        });
        self.ignored.retain(|(p, _)| present.contains(p));
        for p in present {
            if self.devices.iter().any(|d| d.path == p) {
                continue;
            }
            let Some(id) = file_id(&p) else { continue };
            if self.ignored.iter().any(|(q, i)| *q == p && *i == id) {
                continue;
            }
            self.ignored.retain(|(q, _)| *q != p);
            match open_device(&p) {
                Opened::Ours(d) => {
                    eprintln!("lucent-shell: {} bereit ({:?}), {} s nach dem Einschalten", p.trim_start_matches("/dev/input/"), d.kind, uptime());
                    self.devices.push(*d);
                }
                Opened::Other => self.ignored.push((p, id)),
                // Rechte fehlen noch: beim nächsten IN_ATTRIB wieder versuchen
                Opened::NotYet => {}
            }
        }
    }

    pub fn device_hotplug(&mut self) {
        let _ = lsys::inotify_drain(self.notify_fd);
        // Neue Geräte gehören erst root. Sobald init die Rechte setzt, kommt die nächste
        // Meldung (IN_ATTRIB) und das Gerät lässt sich öffnen – egal, wie lange das dauert.
        self.rescan();
    }

    /// Alle Ereignisse eines Geräts lesen.
    pub fn read(&mut self, fd: i32, now_ms: u64, out: &mut Vec<Event>) {
        let Some(idx) = self.devices.iter().position(|d| d.fd == fd) else { return };
        let mut buf = [0u8; 24 * 64];
        loop {
            let n = match lsys::read(fd, &mut buf) {
                Ok(n) if n > 0 => n,
                Ok(_) => break,
                Err(e) if e == lsys::Errno::EAGAIN => break,
                Err(_) => {
                    // Gerät entfernt
                    let d = self.devices.remove(idx);
                    close_later(d.fd);
                    return;
                }
            };
            for ev in buf[..n].chunks_exact(24) {
                let ty = u16::from_ne_bytes([ev[16], ev[17]]);
                let code = u16::from_ne_bytes([ev[18], ev[19]]);
                let value = i32::from_ne_bytes([ev[20], ev[21], ev[22], ev[23]]);
                let speed = self.speed;
                let natural = self.natural_scroll;
                self.devices[idx].event(ty, code, value, now_ms, speed, natural, out);
            }
            if n < buf.len() {
                break;
            }
        }
    }
}

/// Sekunden seit dem Start des Kernels
fn uptime() -> String {
    std::fs::read_to_string("/proc/uptime").ok().and_then(|t| t.split(' ').next().map(String::from)).unwrap_or_default()
}

/// Eingabegerät schließen, ohne zu warten: Der Kernel lässt `close` hier 10 bis 30 ms hängen
/// (synchronize_rcu). Legt Steam einen virtuellen Controller an, kam das früher für jedes
/// uninteressante Gerät zusammen: Maus und Bild standen rund 400 ms still.
fn close_later(fd: i32) {
    if std::thread::Builder::new().name("geraet-zu".into()).spawn(move || lsys::close(fd)).is_err() {
        lsys::close(fd);
    }
}

/// Kennung einer Gerätedatei. Ein neues Gerät unter altem Namen hat eine andere.
fn file_id(path: &str) -> Option<(u64, u64, i64, i64)> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(path).ok()?;
    Some((m.ino(), m.rdev(), m.mtime(), m.mtime_nsec()))
}

enum Opened {
    Ours(Box<Device>),
    Other,
    NotYet,
}

fn open_device(path: &str) -> Opened {
    let Ok(fd) = lsys::open(path, lsys::O_RDWR | lsys::O_NONBLOCK | lsys::O_CLOEXEC, 0).or_else(|_| lsys::open(path, lsys::O_RDONLY | lsys::O_NONBLOCK | lsys::O_CLOEXEC, 0)) else {
        return Opened::NotYet;
    };
    let mut evbits = [0u8; 4];
    let mut keybits = [0u8; 96];
    let mut relbits = [0u8; 4];
    let mut absbits = [0u8; 8];
    let mut props = [0u8; 4];
    unsafe {
        let _ = ioctl(fd, eviocgbit(0, evbits.len()), evbits.as_mut_ptr() as usize);
        let _ = ioctl(fd, eviocgbit(EV_KEY, keybits.len()), keybits.as_mut_ptr() as usize);
        let _ = ioctl(fd, eviocgbit(EV_REL, relbits.len()), relbits.as_mut_ptr() as usize);
        let _ = ioctl(fd, eviocgbit(EV_ABS, absbits.len()), absbits.as_mut_ptr() as usize);
        let _ = ioctl(fd, eviocgprop(props.len()), props.as_mut_ptr() as usize);
    }
    let has_keys = bit(&keybits, 30) && bit(&keybits, 28); // A und Enter
    let has_rel = bit(&evbits, EV_REL) && bit(&relbits, REL_X);
    let has_abs = bit(&evbits, EV_ABS) && bit(&absbits, ABS_X);
    let is_pad = has_abs && bit(&keybits, BTN_TOOL_FINGER) && !bit(&props, 1 /* INPUT_PROP_DIRECT */);
    let kind = if is_pad {
        Kind::Touchpad
    } else if has_rel && bit(&keybits, BTN_LEFT) {
        Kind::Mouse
    } else if has_abs && (bit(&keybits, BTN_LEFT) || bit(&keybits, BTN_TOUCH)) {
        Kind::Tablet
    } else if has_keys {
        Kind::Keyboard
    } else if bit(&evbits, EV_REL) && (bit(&relbits, REL_WHEEL) || bit(&relbits, REL_HWHEEL)) {
        // Nur Scrollrad (manche virtuelle Zeiger melden es als eigenes Gerät)
        Kind::Mouse
    } else {
        Kind::Other
    };
    // Spielecontroller gehören den Spielen – nie exklusiv übernehmen
    let gamepad = has_abs && !has_rel && !has_keys && bit(&keybits, 0x130);
    if gamepad && only_guide(fd, &keybits) {
        return Opened::Ours(Box::new(Device::new(fd, path, Kind::Gamepad)));
    }
    if kind == Kind::Other || gamepad {
        close_later(fd);
        return Opened::Other;
    }
    let absinfo = |code: u16| -> (i32, i32, i32) {
        let mut a = [0i32; 6];
        unsafe {
            let _ = ioctl(fd, eviocgabs(code), a.as_mut_ptr() as usize);
        }
        (a[1], a[2], a[5].max(1))
    };
    let (abs_x, abs_y) = if has_abs { (absinfo(ABS_X), absinfo(ABS_Y)) } else { ((0, 1, 1), (0, 1, 1)) };
    // Exklusiv übernehmen: Die Textkonsole bekommt keine Tasten mehr.
    unsafe {
        let _ = ioctl(fd, EVIOCGRAB, 1);
    }
    Opened::Ours(Box::new(Device { abs_x, abs_y, ..Device::new(fd, path, kind) }))
}

/// Vom Controller nur die Home-Taste durchlassen: Sonst weckt jede Stickbewegung im Spiel die Shell.
/// false = keine Home-Taste oder der virtuelle Controller von Steam
fn only_guide(fd: i32, keys: &[u8]) -> bool {
    #[repr(C)]
    struct Mask {
        ty: u32,
        size: u32,
        ptr: u64,
    }
    let mut id = [0u16; 4];
    unsafe {
        let _ = ioctl(fd, ioc(2, b'E', 0x02, 8), id.as_mut_ptr() as usize);
    }
    if !bit(keys, BTN_MODE) || (id[1], id[2]) == (0x28de, 0x11ff) {
        return false;
    }
    let mut only = [0u8; 96];
    only[BTN_MODE as usize / 8] = 1 << (BTN_MODE % 8);
    let none = [0u8; 96];
    [(EV_KEY, &only), (EV_ABS, &none), (4 /* EV_MSC */, &none)].iter().all(|(ty, bits)| {
        let m = Mask { ty: *ty as u32, size: bits.len() as u32, ptr: bits.as_ptr() as u64 };
        unsafe { ioctl(fd, iow(b'E', 0x93, 16), &m as *const Mask as usize).is_ok() }
    })
}

impl Device {
    fn new(fd: i32, path: &str, kind: Kind) -> Device {
        Device {
            fd,
            path: path.to_string(),
            kind,
            abs_x: (0, 1, 1),
            abs_y: (0, 1, 1),
            dx: 0.0,
            dy: 0.0,
            sx: 0.0,
            hx: 0.0,
            hy: 0.0,
            sy: 0.0,
            ax: None,
            ay: None,
            touching: false,
            fingers: 0,
            last: None,
            touch_start_ms: 0,
            touch_moved: 0.0,
            max_fingers: 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn event(&mut self, ty: u16, code: u16, value: i32, now: u64, speed: f32, natural: bool, out: &mut Vec<Event>) {
        match (ty, self.kind) {
            (EV_KEY, Kind::Keyboard) => {
                if value != 2 {
                    // 2 = Wiederholung des Kernels; Wiederholung macht der Compositor selbst.
                    out.push(Event::Key(code, value == 1));
                }
            }
            (EV_KEY, Kind::Touchpad) => match code {
                BTN_TOUCH => {
                    if value == 1 {
                        self.touching = true;
                        self.touch_start_ms = now;
                        self.touch_moved = 0.0;
                        self.max_fingers = self.fingers.max(1);
                        self.last = None;
                    } else {
                        self.touching = false;
                        self.last = None;
                        // Tippen zum Klicken: kurz und ohne Bewegung.
                        if now.saturating_sub(self.touch_start_ms) < 180 && self.touch_moved < 6.0 {
                            let btn = if self.max_fingers >= 2 { BTN_RIGHT } else { BTN_LEFT };
                            out.push(Event::Button(btn, true));
                            out.push(Event::Button(btn, false));
                        }
                    }
                }
                BTN_TOOL_FINGER if value == 1 => self.set_fingers(1),
                BTN_TOOL_DOUBLETAP if value == 1 => self.set_fingers(2),
                BTN_TOOL_TRIPLETAP if value == 1 => self.set_fingers(3),
                BTN_LEFT | BTN_RIGHT | BTN_MIDDLE => {
                    let btn = if code == BTN_LEFT && self.fingers >= 2 { BTN_RIGHT } else { code };
                    out.push(Event::Button(btn, value != 0));
                }
                _ => {}
            },
            (EV_KEY, Kind::Gamepad) => {
                if code == BTN_MODE && value != 2 {
                    out.push(Event::Guide(value == 1));
                }
            }
            (EV_KEY, _) => {
                if matches!(code, BTN_LEFT | BTN_RIGHT | BTN_MIDDLE) {
                    out.push(Event::Button(code, value != 0));
                } else if code == BTN_TOUCH && self.kind == Kind::Tablet {
                    out.push(Event::Button(BTN_LEFT, value != 0));
                }
            }
            (EV_REL, _) => match code {
                REL_X => self.dx += value as f32,
                REL_Y => self.dy += value as f32,
                REL_WHEEL => self.sy -= value as f32,
                REL_HWHEEL => self.sx += value as f32,
                REL_WHEEL_HI_RES => self.hy -= value as f32 / 120.0,
                REL_HWHEEL_HI_RES => self.hx += value as f32 / 120.0,
                _ => {}
            },
            (EV_ABS, _) => match code {
                ABS_X => self.ax = Some(value),
                ABS_Y => self.ay = Some(value),
                ABS_MT_POSITION_X => {}
                _ => {}
            },
            (EV_SYN, _) => self.flush(speed, natural, out),
            _ => {}
        }
    }

    /// Scrollrad: feine Werte bevorzugen (weicher), sonst ganze Rasten
    fn push_scroll(&self, natural: bool, out: &mut Vec<Event>) {
        let (x, y) = if self.hx != 0.0 || self.hy != 0.0 { (self.hx, self.hy) } else { (self.sx, self.sy) };
        if x != 0.0 || y != 0.0 {
            let f = if natural { -1.0 } else { 1.0 } * scroll_factor();
            out.push(Event::Scroll(x * f, y * f));
        }
    }

    fn set_fingers(&mut self, n: u8) {
        self.fingers = n;
        self.max_fingers = self.max_fingers.max(n);
    }

    fn flush(&mut self, speed: f32, natural: bool, out: &mut Vec<Event>) {
        match self.kind {
            Kind::Mouse => {
                if self.dx != 0.0 || self.dy != 0.0 {
                    let (dx, dy) = accelerate(self.dx, self.dy, speed);
                    out.push(Event::Motion(dx, dy, self.dx, self.dy));
                }
                self.push_scroll(natural, out);
            }
            Kind::Tablet => {
                // Tablets mit Scrollrad (USB-Zeiger der Mac-App, Mac-Trackpad)
                self.push_scroll(natural, out);
                if let (Some(x), Some(y)) = (self.ax, self.ay) {
                    let nx = (x - self.abs_x.0) as f32 / (self.abs_x.1 - self.abs_x.0).max(1) as f32;
                    let ny = (y - self.abs_y.0) as f32 / (self.abs_y.1 - self.abs_y.0).max(1) as f32;
                    out.push(Event::Absolute(nx, ny));
                }
            }
            Kind::Touchpad => {
                if self.touching {
                    if let (Some(x), Some(y)) = (self.ax, self.ay) {
                        if let Some((lx, ly)) = self.last {
                            // Einheiten → Millimeter → Pixel (etwa 4 px pro mm)
                            let mx = (x - lx) as f32 / self.abs_x.2 as f32 * 4.0;
                            let my = (y - ly) as f32 / self.abs_y.2 as f32 * 4.0;
                            self.touch_moved += mx.abs() + my.abs();
                            if self.fingers >= 2 {
                                let f = if natural { -1.0 } else { 1.0 } * scroll_factor();
                                out.push(Event::Scroll(mx / 12.0 * f, my / 12.0 * f));
                            } else {
                                let (dx, dy) = accelerate(mx, my, speed);
                                out.push(Event::Motion(dx, dy, mx, my));
                            }
                        }
                        self.last = Some((x, y));
                    }
                }
            }
            _ => {}
        }
        self.dx = 0.0;
        self.dy = 0.0;
        self.sx = 0.0;
        self.sy = 0.0;
        self.hx = 0.0;
        self.hy = 0.0;
        if self.kind != Kind::Touchpad {
            self.ax = None;
            self.ay = None;
        }
    }
}

/// Einfache adaptive Beschleunigung: langsame Bewegungen präzise, schnelle weit.
/// Zeigerbeschleunigung (Einstellung „input.accel“) und Scrollfaktor („input.scroll_speed“)
static ACCEL: AtomicBool = AtomicBool::new(true);
static SCROLL: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0

pub fn set_prefs(accel: bool, scroll: f32) {
    ACCEL.store(accel, Ordering::Relaxed);
    SCROLL.store(scroll.clamp(0.25, 4.0).to_bits(), Ordering::Relaxed);
}

fn scroll_factor() -> f32 {
    f32::from_bits(SCROLL.load(Ordering::Relaxed))
}

fn accelerate(dx: f32, dy: f32, speed: f32) -> (f32, f32) {
    if !ACCEL.load(Ordering::Relaxed) {
        return (dx * speed, dy * speed);
    }
    let v = (dx * dx + dy * dy).sqrt();
    let f = speed * (1.0 + (v / 8.0).min(1.5) * 0.6);
    (dx * f, dy * f)
}

#[cfg(test)]
mod hotplug_tests {
    use super::*;

    /// Kommt ein Gerät dazu, darf das Nachsehen die Oberfläche nicht aufhalten
    #[test]
    fn nachsehen_blockiert_nicht() {
        let mut i = Input { devices: Vec::new(), ignored: Vec::new(), notify_fd: -1, natural_scroll: false, speed: 1.0 };
        // Nur uninteressante Geräte prüfen: Tastatur und Maus dieses PCs nicht an sich reißen
        let others: Vec<String> = std::fs::read_dir("/sys/class/input")
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| std::fs::read_to_string(e.path().join("device/name")).is_ok_and(|n| n.contains("HDMI")))
            .map(|e| format!("/dev/input/{}", e.file_name().to_string_lossy()))
            .collect();
        let t = std::time::Instant::now();
        for p in &others {
            if let (Some(id), Opened::Other) = (file_id(p), open_device(p)) {
                i.ignored.push((p.clone(), id));
            }
        }
        assert!(t.elapsed().as_millis() < 40, "{:?} für {} Geräte", t.elapsed(), others.len());
        assert!(i.ignored.iter().all(|(p, id)| file_id(p) == Some(*id)));
    }
}
