//! Schlanker Wayland-Client für die eigenen Apps: ein Fenster, zwei Puffer, Eingaben.
//!
//! ```ignore
//! let mut win = Window::open("Terminal", "terminal", 640, 400)?;
//! loop {
//!     for ev in win.wait() { … }
//!     win.draw(|px, w, h| { … });
//! }
//! ```

use crate::proto::*;
use crate::wire::{Args, Conn, Msg};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// Neue Größe (0 = App entscheidet) und ob das Fenster aktiv ist
    Configure { w: i32, h: i32, active: bool },
    Close,
    Motion(f32, f32),
    Button(u32, bool),
    Scroll(f32, f32),
    Key(u32, bool),
    /// Bereit für das nächste Bild
    Frame,
    PointerLeave,
    /// Eigenes Ziehen (start_drag): über dem eigenen Fenster, wieder draußen, hier abgelegt, zu Ende
    DragMotion(f32, f32),
    DragLeave,
    DragDrop,
    DragEnd,
    Focus(bool),
    /// Neue Bildschirmskalierung (Breite/Höhe bleiben physische Pixel)
    Scale(f32),
}

struct Buf {
    id: u32,
    offset: usize,
    busy: bool,
}

pub struct Window {
    conn: Conn,
    next_id: u32,
    compositor: u32,
    shm: u32,
    wm_base: u32,
    seat: u32,
    surface: u32,
    xdg_surface: u32,
    toplevel: u32,
    pointer: u32,
    keyboard: u32,
    pool: u32,
    pool_fd: i32,
    map: *mut u8,
    map_len: usize,
    bufs: Vec<Buf>,
    pub width: i32,
    pub height: i32,
    buf_w: i32,
    buf_h: i32,
    pending_serial: Option<u32>,
    pending_size: (i32, i32),
    pending_active: bool,
    frame_cb: Option<u32>,
    pub configured: bool,
    /// Vollbild, wie es der Compositor zuletzt gemeldet hat
    pub fullscreen: bool,
    /// zwp_idle_inhibit_manager_v1 und die laufende Bitte, den Bildschirm anzulassen
    idle_mgr: u32,
    inhibitor: u32,
    events: Vec<Event>,
    /// Physische Pixel je logischem Pixel (vom Compositor, wp_fractional_scale)
    pub scale: f32,
    /// Logische Größe (wie der Compositor sie sieht)
    lw: i32,
    lh: i32,
    viewport: u32,
    frac: u32,
    dest_set: (i32, i32),
    /// Zwischenablage (wl_data_device)
    data_mgr: u32,
    data_dev: u32,
    /// Angebote des Compositors: (Objekt, Text möglich?)
    offers: Vec<(u32, bool)>,
    /// Aktuelle Auswahl eines anderen Programms
    selection: Option<u32>,
    /// Eigene Quelle und ihr Text
    source: u32,
    clip_text: String,
    /// Eigene Drag-Quelle und ihre Daten (URI-Liste der gezogenen Dateien)
    drag_source: u32,
    drag_text: String,
    /// Angebot, das gerade über dem eigenen Fenster schwebt
    dnd: Option<u32>,
    /// Seriennummer der letzten Taste/des letzten Klicks (für set_selection)
    serial: u32,
    /// wp_cursor_shape_device_v1 und zuletzt gesetzte Form
    shape_dev: u32,
    shape: u32,
    enter_serial: u32,
}

const TEXT_MIMES: [&str; 4] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING"];

/// Pfade als `text/uri-list` (RFC 2483): file://-Adressen, Sonderzeichen als %XX
pub fn uri_list<'a>(paths: impl IntoIterator<Item = &'a std::path::Path>) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::new();
    for p in paths {
        out.push_str("file://");
        for &b in p.as_os_str().as_bytes() {
            match b {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => out.push(b as char),
                _ => out.push_str(&format!("%{b:02X}")),
            }
        }
        out.push_str("\r\n");
    }
    out
}

fn socket_path() -> String {
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".into());
    let name = std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-0".into());
    if name.starts_with('/') {
        name
    } else {
        format!("{dir}/{name}")
    }
}

impl Window {
    /// Fenster öffnen; die App zeichnet in logischen Pixeln (bei Skalierung vergrößert
    /// der Compositor das Bild).
    pub fn open(title: &str, app_id: &str, w: i32, h: i32) -> Result<Window, String> {
        Window::open_with(title, app_id, w, h, false)
    }

    /// Wie `open`, aber mit `hidpi` zeichnet die App in physischen Pixeln (scharf) und
    /// bekommt `Event::Scale`; `width`/`height` sind dann physisch, `w`/`h` logisch.
    pub fn open_with(title: &str, app_id: &str, w: i32, h: i32, hidpi: bool) -> Result<Window, String> {
        let fd = lsys::socket(lsys::AF_UNIX, lsys::SOCK_STREAM | lsys::SOCK_CLOEXEC, 0).map_err(|e| e.to_string())?;
        let path = socket_path();
        lsys::connect_unix(fd, &path).map_err(|e| format!("{path}: {e}"))?;
        let mut win = Window {
            conn: Conn::new(fd),
            next_id: 2,
            compositor: 0,
            shm: 0,
            wm_base: 0,
            seat: 0,
            surface: 0,
            xdg_surface: 0,
            toplevel: 0,
            pointer: 0,
            keyboard: 0,
            pool: 0,
            pool_fd: -1,
            map: std::ptr::null_mut(),
            map_len: 0,
            bufs: Vec::new(),
            width: w,
            height: h,
            buf_w: 0,
            buf_h: 0,
            pending_serial: None,
            pending_size: (0, 0),
            pending_active: false,
            frame_cb: None,
            configured: false,
            fullscreen: false,
            idle_mgr: 0,
            inhibitor: 0,
            events: Vec::new(),
            scale: 1.0,
            lw: w,
            lh: h,
            viewport: 0,
            frac: 0,
            dest_set: (0, 0),
            data_mgr: 0,
            data_dev: 0,
            offers: Vec::new(),
            selection: None,
            source: 0,
            clip_text: String::new(),
            drag_source: 0,
            drag_text: String::new(),
            dnd: None,
            serial: 0,
            shape_dev: 0,
            shape: 0,
            enter_serial: 0,
        };

        // Registry abfragen und mit einem Sync auf die vollständige Liste warten.
        let registry = win.new_id();
        win.conn.send(1, display::REQ_GET_REGISTRY, Args::new().u(registry));
        let sync = win.new_id();
        win.conn.send(1, display::REQ_SYNC, Args::new().u(sync));
        win.conn.flush();
        let mut globals: Vec<(u32, String, u32)> = Vec::new();
        'outer: loop {
            win.block()?;
            while let Some(m) = win.conn.next() {
                if m.obj == registry && m.op == registry::EV_GLOBAL {
                    let mut r = m.reader();
                    let name = r.u();
                    let iface = r.s();
                    let ver = r.u();
                    globals.push((name, iface, ver));
                } else if m.obj == sync && m.op == callback::EV_DONE {
                    break 'outer;
                } else if m.obj == 1 && m.op == display::EV_ERROR {
                    let mut r = m.reader();
                    let _ = r.u();
                    let _ = r.u();
                    return Err(format!("Wayland-Fehler: {}", r.s()));
                }
            }
        }
        let bind = |win: &mut Window, iface: &str, max: u32| -> Result<u32, String> {
            let (name, _, ver) = globals.iter().find(|g| g.1 == iface).cloned().ok_or(format!("{iface} fehlt"))?;
            let id = win.new_id();
            win.conn.send(registry, registry::REQ_BIND, Args::new().u(name).s(iface).u(ver.min(max)).u(id));
            Ok(id)
        };
        win.compositor = bind(&mut win, compositor::NAME, 4)?;
        win.shm = bind(&mut win, shm::NAME, 1)?;
        win.wm_base = bind(&mut win, wm_base::NAME, 3)?;
        win.seat = bind(&mut win, seat::NAME, 5).unwrap_or(0);
        win.idle_mgr = bind(&mut win, "zwp_idle_inhibit_manager_v1", 1).unwrap_or(0);

        win.surface = win.new_id();
        win.conn.send(win.compositor, compositor::REQ_CREATE_SURFACE, Args::new().u(win.surface));
        win.xdg_surface = win.new_id();
        win.conn.send(win.wm_base, wm_base::REQ_GET_XDG_SURFACE, Args::new().u(win.xdg_surface).u(win.surface));
        win.toplevel = win.new_id();
        win.conn.send(win.xdg_surface, xdg_surface::REQ_GET_TOPLEVEL, Args::new().u(win.toplevel));
        win.conn.send(win.toplevel, toplevel::REQ_SET_TITLE, Args::new().s(title));
        win.conn.send(win.toplevel, toplevel::REQ_SET_APP_ID, Args::new().s(app_id));
        // Titelzeile und Rahmen zeichnet der Compositor (xdg-decoration, Modus „Server“)
        if let Ok(deco_mgr) = bind(&mut win, "zxdg_decoration_manager_v1", 1) {
            let deco = win.new_id();
            win.conn.send(deco_mgr, 1, Args::new().u(deco).u(win.toplevel));
            win.conn.send(deco, 1, Args::new().u(2));
        }
        // Scharfe Darstellung bei Skalierung: in physischen Pixeln zeichnen, Viewport auf
        // die logische Größe setzen
        let has = |n: &str| globals.iter().any(|g| g.1 == n);
        if !hidpi || !has("wp_viewporter") || !has("wp_fractional_scale_manager_v1") {
            // ohne HiDPI nichts binden
        } else if let (Ok(vp), Ok(fm)) = (bind(&mut win, "wp_viewporter", 1), bind(&mut win, "wp_fractional_scale_manager_v1", 1)) {
            win.viewport = win.new_id();
            win.conn.send(vp, 1, Args::new().u(win.viewport).u(win.surface));
            win.frac = win.new_id();
            win.conn.send(fm, 1, Args::new().u(win.frac).u(win.surface));
        }
        if win.seat != 0 {
            win.pointer = win.new_id();
            win.conn.send(win.seat, seat::REQ_GET_POINTER, Args::new().u(win.pointer));
            win.keyboard = win.new_id();
            win.conn.send(win.seat, seat::REQ_GET_KEYBOARD, Args::new().u(win.keyboard));
            if let Ok(sm) = bind(&mut win, "wp_cursor_shape_manager_v1", 1) {
                win.shape_dev = win.new_id();
                win.conn.send(sm, 1, Args::new().u(win.shape_dev).u(win.pointer));
            }
            if let Ok(dm) = bind(&mut win, "wl_data_device_manager", 3) {
                win.data_mgr = dm;
                win.data_dev = win.new_id();
                win.conn.send(dm, 1, Args::new().u(win.data_dev).u(win.seat));
            }
        }
        win.conn.send(win.surface, surface::REQ_COMMIT, Args::new());
        win.conn.flush();
        Ok(win)
    }

    fn new_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn fd(&self) -> i32 {
        self.conn.fd
    }

    fn block(&mut self) -> Result<(), String> {
        let mut p = [lsys::PollFd::new(self.conn.fd)];
        let _ = lsys::poll(&mut p, -1);
        if !self.conn.fill() {
            return Err("Verbindung zum Compositor verloren".into());
        }
        Ok(())
    }

    pub fn set_title(&mut self, title: &str) {
        self.conn.send(self.toplevel, toplevel::REQ_SET_TITLE, Args::new().s(title));
        self.conn.flush();
    }

    /// Wartet höchstens `timeout_ms` (−1 = unbegrenzt) auf Ereignisse und gibt sie zurück.
    /// Zusätzliche Dateideskriptoren (z. B. ein Terminal-PTY) können mitbeobachtet werden;
    /// ihr Zustand steht danach in `extra`.
    pub fn wait(&mut self, timeout_ms: i32, extra: &mut [lsys::PollFd]) -> Result<Vec<Event>, String> {
        let mut fds = vec![lsys::PollFd::new(self.conn.fd)];
        fds.extend_from_slice(extra);
        let _ = lsys::poll(&mut fds, timeout_ms);
        extra.copy_from_slice(&fds[1..]);
        if fds[0].readable() || fds[0].hangup() {
            if !self.conn.fill() {
                return Err("Verbindung zum Compositor verloren".into());
            }
        }
        self.dispatch();
        Ok(std::mem::take(&mut self.events))
    }

    fn dispatch(&mut self) {
        while let Some(m) = self.conn.next() {
            self.handle(m);
        }
        self.conn.flush();
    }

    fn handle(&mut self, m: Msg) {
        let mut r = m.reader();
        if m.obj == self.wm_base && m.op == wm_base::EV_PING {
            let serial = r.u();
            self.conn.send(self.wm_base, wm_base::REQ_PONG, Args::new().u(serial));
        } else if m.obj == self.toplevel {
            match m.op {
                toplevel::EV_CONFIGURE => {
                    let w = r.i();
                    let h = r.i();
                    let states = r.arr();
                    self.pending_size = (w, h);
                    let on = |s: u32| states.chunks_exact(4).any(|c| u32::from_ne_bytes(c.try_into().unwrap()) == s);
                    self.pending_active = on(toplevel::STATE_ACTIVATED);
                    self.fullscreen = on(toplevel::STATE_FULLSCREEN);
                }
                toplevel::EV_CLOSE => self.events.push(Event::Close),
                _ => {}
            }
        } else if m.obj == self.xdg_surface && m.op == xdg_surface::EV_CONFIGURE {
            let serial = r.u();
            self.conn.send(self.xdg_surface, xdg_surface::REQ_ACK_CONFIGURE, Args::new().u(serial));
            self.pending_serial = Some(serial);
            let (w, h) = self.pending_size;
            if w > 0 && h > 0 {
                self.lw = w;
                self.lh = h;
            }
            self.width = (self.lw as f32 * self.scale).round() as i32;
            self.height = (self.lh as f32 * self.scale).round() as i32;
            self.configured = true;
            self.events.push(Event::Configure { w: self.width, h: self.height, active: self.pending_active });
            self.events.push(Event::Focus(self.pending_active));
        } else if self.frac != 0 && m.obj == self.frac && m.op == 0 {
            let s = r.u() as f32 / 120.0;
            if (s - self.scale).abs() > 0.001 && s > 0.0 {
                self.scale = s;
                self.width = (self.lw as f32 * s).round() as i32;
                self.height = (self.lh as f32 * s).round() as i32;
                self.events.push(Event::Scale(s));
                if self.configured {
                    self.events.push(Event::Configure { w: self.width, h: self.height, active: self.pending_active });
                }
            }
        } else if Some(m.obj) == self.frame_cb && m.op == callback::EV_DONE {
            self.frame_cb = None;
            self.events.push(Event::Frame);
        } else if m.obj == 1 && m.op == display::EV_DELETE_ID {
            // IDs werden nicht wiederverwendet – nichts zu tun.
        } else if m.obj == 1 && m.op == display::EV_ERROR {
            let _ = r.u();
            let _ = r.u();
            eprintln!("Wayland-Fehler: {}", r.s());
        } else if self.data_dev != 0 && m.obj == self.data_dev {
            match m.op {
                // data_offer: neues Angebot
                0 => {
                    let id = r.u();
                    self.offers.push((id, false));
                }
                // enter: Nur eigenes Ziehen annehmen, Fremdes können diese Apps noch nicht
                1 => {
                    let serial = r.u();
                    let _surface = r.u();
                    let (x, y) = (r.fixed() as f32 * self.scale, r.fixed() as f32 * self.scale);
                    let id = r.u();
                    self.offers.retain(|o| o.0 != id);
                    self.dnd = (id != 0).then_some(id);
                    if self.drag_source != 0 && id != 0 {
                        self.conn.send(id, 0, Args::new().u(serial).s("text/uri-list"));
                        self.conn.send(id, 4, Args::new().u(1).u(1));
                        self.events.push(Event::DragMotion(x, y));
                    }
                }
                2 => {
                    if let Some(id) = self.dnd.take() {
                        self.conn.send(id, 2, Args::new());
                    }
                    if self.drag_source != 0 {
                        self.events.push(Event::DragLeave);
                    }
                }
                3 => {
                    let _ = r.u();
                    let (x, y) = (r.fixed() as f32 * self.scale, r.fixed() as f32 * self.scale);
                    if self.drag_source != 0 {
                        self.events.push(Event::DragMotion(x, y));
                    }
                }
                // drop: finish und das Angebot wegwerfen
                4 => {
                    if let Some(id) = self.dnd.take() {
                        self.conn.send(id, 3, Args::new());
                        self.conn.send(id, 2, Args::new());
                    }
                    self.events.push(Event::DragDrop);
                }
                // selection
                5 => {
                    let id = r.u();
                    // alte Angebote (außer dem neuen) verwerfen
                    let keep = if id == 0 { None } else { Some(id) };
                    for (o, _) in self.offers.iter().filter(|(o, _)| Some(*o) != keep) {
                        self.conn.send(*o, 2, Args::new());
                    }
                    self.offers.retain(|(o, _)| Some(*o) == keep);
                    self.selection = keep;
                }
                _ => {}
            }
        } else if let Some(o) = self.offers.iter_mut().find(|(o, _)| *o == m.obj) {
            if m.op == 0 {
                let mime = r.s();
                if TEXT_MIMES.contains(&mime.as_str()) {
                    o.1 = true;
                }
            }
        } else if self.source != 0 && m.obj == self.source {
            match m.op {
                // send: Text in die Pipe schreiben
                1 => {
                    let _ = r.s();
                    if let Some(fd) = self.conn.take_fd() {
                        let mut d = self.clip_text.as_bytes();
                        while !d.is_empty() {
                            match lsys::write(fd, d) {
                                Ok(n) if n > 0 => d = &d[n..],
                                _ => break,
                            }
                        }
                        lsys::close(fd);
                    }
                }
                // cancelled: ein anderes Programm hat kopiert
                2 => {
                    self.conn.send(self.source, 1, Args::new());
                    self.source = 0;
                }
                _ => {}
            }
        } else if self.drag_source != 0 && m.obj == self.drag_source {
            match m.op {
                // send: die URI-Liste in die Pipe schreiben
                1 => {
                    let _ = r.s();
                    if let Some(fd) = self.conn.take_fd() {
                        let mut d = self.drag_text.as_bytes();
                        while !d.is_empty() {
                            match lsys::write(fd, d) {
                                Ok(n) if n > 0 => d = &d[n..],
                                _ => break,
                            }
                        }
                        lsys::close(fd);
                    }
                }
                // cancelled / dnd_finished: Ziehen beendet, Quelle freigeben
                2 | 4 => {
                    self.conn.send(self.drag_source, 1, Args::new());
                    self.drag_source = 0;
                    self.drag_text.clear();
                    self.events.push(Event::DragEnd);
                }
                _ => {}
            }
        } else if let Some(b) = self.bufs.iter_mut().find(|b| b.id == m.obj) {
            if m.op == buffer::EV_RELEASE {
                b.busy = false;
            }
        } else {
            // Zeiger und Tastatur: an den Opcodes und Argumenten erkennbar.
            self.handle_input(&m);
        }
    }

    fn handle_input(&mut self, m: &Msg) {
        let (pointer_id, keyboard_id) = (self.pointer, self.keyboard);
        let mut r = m.reader();
        if pointer_id != 0 && m.obj == pointer_id {
            match m.op {
                pointer::EV_ENTER => {
                    self.enter_serial = r.u();
                    // Neue Oberfläche: Form gilt neu
                    if self.shape_dev != 0 && self.shape > 1 {
                        self.conn.send(self.shape_dev, 1, Args::new().u(self.enter_serial).u(self.shape));
                    }
                    let _ = r.u();
                    let x = r.fixed() as f32 * self.scale;
                    let y = r.fixed() as f32 * self.scale;
                    self.events.push(Event::Motion(x, y));
                }
                pointer::EV_LEAVE => self.events.push(Event::PointerLeave),
                pointer::EV_MOTION => {
                    let _ = r.u();
                    let x = r.fixed() as f32 * self.scale;
                    let y = r.fixed() as f32 * self.scale;
                    self.events.push(Event::Motion(x, y));
                }
                pointer::EV_BUTTON => {
                    self.serial = r.u();
                    let _ = r.u();
                    let b = r.u();
                    let s = r.u();
                    self.events.push(Event::Button(b, s == 1));
                }
                pointer::EV_AXIS => {
                    let _ = r.u();
                    let axis = r.u();
                    let v = r.fixed() as f32;
                    if axis == 0 {
                        self.events.push(Event::Scroll(0.0, v / 10.0));
                    } else {
                        self.events.push(Event::Scroll(v / 10.0, 0.0));
                    }
                }
                _ => {}
            }
        } else if keyboard_id != 0 && m.obj == keyboard_id {
            match m.op {
                keyboard::EV_KEYMAP => {
                    let _ = r.u();
                    if let Some(fd) = self.conn.take_fd() {
                        lsys::close(fd);
                    }
                }
                keyboard::EV_KEY => {
                    self.serial = r.u();
                    let _ = r.u();
                    let key = r.u();
                    let state = r.u();
                    self.events.push(Event::Key(key, state == 1));
                }
                keyboard::EV_ENTER => self.events.push(Event::Focus(true)),
                keyboard::EV_LEAVE => self.events.push(Event::Focus(false)),
                _ => {}
            }
        }
    }

    fn ensure_buffers(&mut self) -> bool {
        let (w, h) = (self.width.max(1), self.height.max(1));
        if w == self.buf_w && h == self.buf_h && !self.bufs.is_empty() {
            return true;
        }
        // Alte Puffer verwerfen
        for b in self.bufs.drain(..) {
            self.conn.send(b.id, buffer::REQ_DESTROY, Args::new());
        }
        if self.pool != 0 {
            self.conn.send(self.pool, shm_pool::REQ_DESTROY, Args::new());
            unsafe { lsys::munmap(self.map, self.map_len) };
            lsys::close(self.pool_fd);
        }
        let stride = w as usize * 4;
        let one = stride * h as usize;
        let len = one * 2;
        let Ok(fd) = lsys::memfd_create("lucent-buffer", lsys::MFD_CLOEXEC) else { return false };
        if lsys::ftruncate(fd, len).is_err() {
            lsys::close(fd);
            return false;
        }
        let Ok(map) = (unsafe { lsys::mmap(len, lsys::PROT_READ | lsys::PROT_WRITE, lsys::MAP_SHARED, fd, 0) }) else {
            lsys::close(fd);
            return false;
        };
        self.pool = self.new_id();
        let send_fd = lsys::dup(fd).unwrap_or(fd);
        self.conn.send_fds(self.shm, shm::REQ_CREATE_POOL, Args::new().u(self.pool).i(len as i32), &[send_fd]);
        for i in 0..2 {
            let id = self.new_id();
            self.conn.send(
                self.pool,
                shm_pool::REQ_CREATE_BUFFER,
                Args::new().u(id).i((one * i) as i32).i(w).i(h).i(stride as i32).u(shm::FORMAT_ARGB8888),
            );
            self.bufs.push(Buf { id, offset: one * i, busy: false });
        }
        self.pool_fd = fd;
        self.map = map;
        self.map_len = len;
        self.buf_w = w;
        self.buf_h = h;
        true
    }

    /// Zeigerform wünschen (Nummern wie wp_cursor_shape: 1 Pfeil, 4 Hand, 9 Text …)
    pub fn set_cursor_shape(&mut self, shape: u32) {
        if self.shape_dev == 0 || self.shape == shape {
            return;
        }
        self.shape = shape;
        self.conn.send(self.shape_dev, 1, Args::new().u(self.enter_serial).u(shape));
        self.conn.flush();
    }

    pub fn set_fullscreen(&mut self, on: bool) {
        if on {
            self.conn.send(self.toplevel, toplevel::REQ_SET_FULLSCREEN, Args::new().u(0));
        } else {
            self.conn.send(self.toplevel, toplevel::REQ_UNSET_FULLSCREEN, Args::new());
        }
        self.conn.flush();
    }

    /// Bildschirm nicht abdunkeln, solange das Fenster zu sehen ist
    pub fn keep_awake(&mut self, on: bool) {
        if self.idle_mgr == 0 || on == (self.inhibitor != 0) {
            return;
        }
        if on {
            self.inhibitor = self.new_id();
            self.conn.send(self.idle_mgr, 1, Args::new().u(self.inhibitor).u(self.surface));
        } else {
            self.conn.send(self.inhibitor, 0, Args::new());
            self.inhibitor = 0;
        }
        self.conn.flush();
    }

    /// Zeiger über dem Fenster ausblenden oder wieder zeigen
    pub fn hide_pointer(&mut self, hide: bool) {
        if hide {
            self.shape = 0;
            self.conn.send(self.pointer, 0, Args::new().u(self.enter_serial).u(0).i(0).i(0));
            self.conn.flush();
        } else {
            self.set_cursor_shape(1);
        }
    }

    /// Text in die Zwischenablage legen (für alle Programme)
    pub fn set_clipboard(&mut self, text: &str) {
        self.clip_text = text.to_string();
        if self.data_dev == 0 {
            return;
        }
        if self.source != 0 {
            self.conn.send(self.source, 1, Args::new());
        }
        self.source = self.new_id();
        self.conn.send(self.data_mgr, 0, Args::new().u(self.source));
        for m in TEXT_MIMES {
            self.conn.send(self.source, 0, Args::new().s(m));
        }
        self.conn.send(self.data_dev, 1, Args::new().u(self.source).u(self.serial));
        self.conn.flush();
    }

    /// Dateien ziehen: eine Datenquelle mit den Datei-Pfaden anbieten und den Zieh-Vorgang
    /// starten. `uris` ist eine fertige `text/uri-list` (siehe `uri_list`). Nutzt die
    /// Seriennummer des letzten Klicks. Danach kommen `Event::Drag…` statt Zeigerereignissen.
    pub fn start_drag(&mut self, uris: &str) {
        if self.data_dev == 0 {
            return;
        }
        if self.drag_source != 0 {
            self.conn.send(self.drag_source, 1, Args::new());
        }
        self.drag_text = uris.to_string();
        self.drag_source = self.new_id();
        self.conn.send(self.data_mgr, 0, Args::new().u(self.drag_source));
        self.conn.send(self.drag_source, 0, Args::new().s("text/uri-list"));
        // Nur kopieren: Nach einem „Verschieben“ müsste diese App die Dateien selbst löschen
        self.conn.send(self.drag_source, 2, Args::new().u(1));
        // start_drag(Quelle, Ursprung, Bild, Seriennummer); das Bild lassen wir weg (0)
        self.conn.send(self.data_dev, 0, Args::new().u(self.drag_source).u(self.surface).u(0).u(self.serial));
        self.conn.flush();
    }

    /// Laufendes Ziehen abbrechen (Escape)
    pub fn cancel_drag(&mut self) {
        if self.drag_source != 0 {
            self.conn.send(self.drag_source, 1, Args::new());
            self.drag_source = 0;
            self.drag_text.clear();
            self.conn.flush();
        }
    }

    /// Text aus der Zwischenablage (eigener oder von einem anderen Programm)
    pub fn clipboard(&mut self) -> Option<String> {
        if self.source != 0 || self.data_dev == 0 {
            return (!self.clip_text.is_empty()).then(|| self.clip_text.clone());
        }
        let offer = self.selection?;
        if !self.offers.iter().any(|&(o, t)| o == offer && t) {
            return None;
        }
        let (rd, wr) = lsys::pipe().ok()?;
        self.conn.send_fds(offer, 1, Args::new().s(TEXT_MIMES[0]), &[wr]);
        // flush schließt `wr` nach dem Senden
        self.conn.flush();
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        let start = std::time::Instant::now();
        loop {
            let left = 800i32 - start.elapsed().as_millis() as i32;
            if left <= 0 {
                break;
            }
            let mut p = [lsys::PollFd::new(rd)];
            let _ = lsys::poll(&mut p, left);
            if !(p[0].readable() || p[0].hangup()) {
                continue;
            }
            match lsys::read(rd, &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
            }
            if out.len() > 16 << 20 {
                break;
            }
        }
        lsys::close(rd);
        Some(String::from_utf8_lossy(&out).into_owned())
    }

    /// Bereit zum Zeichnen? (konfiguriert und kein Bild unterwegs)
    pub fn can_draw(&self) -> bool {
        self.configured && self.frame_cb.is_none()
    }

    /// Neues Bild zeichnen: `f` bekommt Pixel (ARGB, vormultipliert), Breite und Höhe.
    pub fn draw(&mut self, f: impl FnOnce(&mut [u32], i32, i32)) {
        if !self.configured || !self.ensure_buffers() {
            return;
        }
        let Some(idx) = self.bufs.iter().position(|b| !b.busy) else { return };
        let (w, h) = (self.buf_w, self.buf_h);
        let px = unsafe { std::slice::from_raw_parts_mut(self.map.add(self.bufs[idx].offset) as *mut u32, (w * h) as usize) };
        f(px, w, h);
        let id = self.bufs[idx].id;
        self.bufs[idx].busy = true;
        if self.viewport != 0 {
            let dest = if (self.scale - 1.0).abs() < 0.001 { (-1, -1) } else { (self.lw.max(1), self.lh.max(1)) };
            if dest != self.dest_set {
                self.conn.send(self.viewport, 2, Args::new().i(dest.0).i(dest.1));
                self.dest_set = dest;
            }
        }
        self.conn.send(self.surface, surface::REQ_ATTACH, Args::new().u(id).i(0).i(0));
        self.conn.send(self.surface, surface::REQ_DAMAGE_BUFFER, Args::new().i(0).i(0).i(w).i(h));
        let cb = self.new_id();
        self.conn.send(self.surface, surface::REQ_FRAME, Args::new().u(cb));
        self.frame_cb = Some(cb);
        self.conn.send(self.surface, surface::REQ_COMMIT, Args::new());
        self.conn.flush();
    }
}
