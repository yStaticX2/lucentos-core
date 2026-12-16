//! Eigener Wayland-Server (wl_compositor, wl_shm, wl_seat, wl_output, xdg_wm_base).
//!
//! Apps zeichnen in gemeinsamen Speicher (wl_shm). Bei jedem `commit` kopiert der Server
//! das Bild einmal in den Desktop und gibt den Puffer sofort frei – die App kann also
//! direkt weiterzeichnen. Fensterrahmen, Titelzeile und Schatten zeichnet der Compositor.

use crate::desktop::Desktop;
use lsys::PollFd;
use lucent_ui::Image;
use lucent_wayland::proto::*;
use lucent_wayland::wire::{Args, Conn, Msg};
use std::collections::HashMap;
use std::rc::Rc;

const GLOBALS: &[(u32, &str, u32)] = &[
    (1, compositor::NAME, compositor::VERSION),
    (2, subcompositor::NAME, subcompositor::VERSION),
    (3, shm::NAME, shm::VERSION),
    (4, seat::NAME, seat::VERSION),
    (5, output::NAME, output::VERSION),
    (6, wm_base::NAME, wm_base::VERSION),
];

struct PoolMap {
    ptr: *mut u8,
    len: usize,
}
impl Drop for PoolMap {
    fn drop(&mut self) {
        unsafe { lsys::munmap(self.ptr, self.len) };
    }
}

#[derive(Default)]
struct SurfaceState {
    pending: Option<u32>, // angehängter Puffer (0 = keiner)
    attached: bool,
    frame_pending: Vec<u32>,
    xdg: Option<u32>,
    toplevel: Option<u32>,
    window: Option<u32>,
    title: String,
    app_id: String,
    configured: bool,
}

enum Obj {
    Display,
    Registry,
    Compositor,
    Subcompositor,
    Region,
    Surface(SurfaceState),
    Shm,
    Pool(Rc<PoolMap>),
    Buffer { pool: Rc<PoolMap>, offset: usize, w: i32, h: i32, stride: i32, format: u32 },
    Seat,
    Pointer,
    Keyboard,
    Output,
    WmBase,
    XdgSurface { surface: u32 },
    Toplevel { surface: u32 },
    Other,
}

struct Client {
    conn: Conn,
    objs: HashMap<u32, Obj>,
    dead: bool,
}

pub struct Server {
    pub listen_fd: i32,
    clients: Vec<Client>,
    serial: u32,
    /// Desktop-Fenster → (Client-Index-unabhängige ID, Surface-ID)
    windows: HashMap<u32, (u32, u32)>,
    client_ids: Vec<u32>,
    next_client_id: u32,
    pointer_focus: Option<u32>,
    keyboard_focus: Option<u32>,
    start: std::time::Instant,
    out_w: i32,
    out_h: i32,
    refresh_mhz: i32,
}

impl Server {
    pub fn new(w: i32, h: i32, refresh: u32) -> Result<Server, String> {
        let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".into());
        let path = format!("{dir}/wayland-0");
        let _ = std::fs::remove_file(&path);
        let fd = lsys::socket(lsys::AF_UNIX, lsys::SOCK_STREAM | lsys::SOCK_NONBLOCK | lsys::SOCK_CLOEXEC, 0).map_err(|e| e.to_string())?;
        lsys::bind_unix(fd, &path).map_err(|e| format!("{path}: {e}"))?;
        lsys::listen(fd, 16).map_err(|e| e.to_string())?;
        std::env::set_var("WAYLAND_DISPLAY", "wayland-0");
        Ok(Server {
            listen_fd: fd,
            clients: Vec::new(),
            serial: 1,
            windows: HashMap::new(),
            client_ids: Vec::new(),
            next_client_id: 1,
            pointer_focus: None,
            keyboard_focus: None,
            start: std::time::Instant::now(),
            out_w: w,
            out_h: h,
            refresh_mhz: refresh as i32 * 1000,
        })
    }

    fn time(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }
    fn next_serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }

    pub fn poll_fds(&self) -> Vec<PollFd> {
        let mut v = vec![PollFd::new(self.listen_fd)];
        for c in &self.clients {
            let mut p = PollFd::new(c.conn.fd);
            if c.conn.wants_write() {
                p.events |= lsys::POLLOUT;
            }
            v.push(p);
        }
        v
    }

    /// Nach poll(): neue Verbindungen annehmen, Anfragen bearbeiten.
    pub fn dispatch(&mut self, fds: &[PollFd], desk: &mut Desktop, now: u64) {
        if fds.first().map(|f| f.readable()).unwrap_or(false) {
            while let Ok(fd) = lsys::accept(self.listen_fd) {
                let mut objs = HashMap::new();
                objs.insert(1, Obj::Display);
                self.clients.push(Client { conn: Conn::new(fd), objs, dead: false });
                self.client_ids.push(self.next_client_id);
                self.next_client_id += 1;
            }
        }
        for (i, f) in fds.iter().skip(1).enumerate() {
            if i >= self.clients.len() {
                break;
            }
            if f.readable() || f.hangup() {
                if !self.clients[i].conn.fill() {
                    self.clients[i].dead = true;
                }
                while let Some(m) = self.clients[i].conn.next() {
                    self.request(i, m, desk, now);
                }
            }
        }
        self.flush_all();
        self.reap(desk, now);
    }

    pub fn flush_all(&mut self) {
        for c in &mut self.clients {
            if !c.conn.flush() {
                c.dead = true;
            }
        }
    }

    fn reap(&mut self, desk: &mut Desktop, now: u64) {
        let mut i = 0;
        while i < self.clients.len() {
            if self.clients[i].dead {
                let cid = self.client_ids[i];
                let gone: Vec<u32> = self.windows.iter().filter(|(_, (c, _))| *c == cid).map(|(w, _)| *w).collect();
                for w in gone {
                    self.windows.remove(&w);
                    desk.remove_window(w, now);
                    if self.pointer_focus == Some(w) {
                        self.pointer_focus = None;
                    }
                    if self.keyboard_focus == Some(w) {
                        self.keyboard_focus = None;
                    }
                }
                self.clients.remove(i);
                self.client_ids.remove(i);
            } else {
                i += 1;
            }
        }
    }

    fn client_index(&self, cid: u32) -> Option<usize> {
        self.client_ids.iter().position(|&c| c == cid)
    }

    fn delete_id(c: &mut Client, id: u32) {
        c.objs.remove(&id);
        c.conn.send(1, display::EV_DELETE_ID, Args::new().u(id));
    }

    fn request(&mut self, ci: usize, m: Msg, desk: &mut Desktop, now: u64) {
        let cid = self.client_ids[ci];
        let mut r = m.reader();
        let c = &mut self.clients[ci];
        let Some(kind) = c.objs.get(&m.obj).map(obj_kind) else { return };
        match (kind, m.op) {
            ("display", display::REQ_SYNC) => {
                let cb = r.u();
                c.conn.send(cb, callback::EV_DONE, Args::new().u(self.serial));
                c.conn.send(1, display::EV_DELETE_ID, Args::new().u(cb));
            }
            ("display", display::REQ_GET_REGISTRY) => {
                let id = r.u();
                c.objs.insert(id, Obj::Registry);
                for (name, iface, ver) in GLOBALS {
                    c.conn.send(id, registry::EV_GLOBAL, Args::new().u(*name).s(iface).u(*ver));
                }
            }
            ("registry", registry::REQ_BIND) => {
                let name = r.u();
                let _iface = r.s();
                let ver = r.u();
                let id = r.u();
                self.bind(ci, name, ver, id);
            }
            ("compositor", compositor::REQ_CREATE_SURFACE) => {
                let id = r.u();
                c.objs.insert(id, Obj::Surface(SurfaceState::default()));
            }
            ("compositor", compositor::REQ_CREATE_REGION) => {
                let id = r.u();
                c.objs.insert(id, Obj::Region);
            }
            ("subcompositor", subcompositor::REQ_GET_SUBSURFACE) => {
                let id = r.u();
                c.objs.insert(id, Obj::Other);
            }
            ("region", region::REQ_DESTROY) => Server::delete_id(c, m.obj),
            ("shm", shm::REQ_CREATE_POOL) => {
                let id = r.u();
                let size = r.i().max(0) as usize;
                let Some(fd) = c.conn.take_fd() else { return };
                let map = unsafe { lsys::mmap(size, lsys::PROT_READ, lsys::MAP_SHARED, fd, 0) };
                lsys::close(fd);
                match map {
                    Ok(ptr) => {
                        c.objs.insert(id, Obj::Pool(Rc::new(PoolMap { ptr, len: size })));
                    }
                    Err(_) => c.dead = true,
                }
            }
            ("pool", shm_pool::REQ_CREATE_BUFFER) => {
                let id = r.u();
                let offset = r.i().max(0) as usize;
                let (w, h, stride, format) = (r.i(), r.i(), r.i(), r.u());
                if let Some(Obj::Pool(p)) = c.objs.get(&m.obj) {
                    let p = p.clone();
                    let ok = w > 0 && h > 0 && stride >= w * 4 && offset + stride as usize * h as usize <= p.len;
                    if ok {
                        c.objs.insert(id, Obj::Buffer { pool: p, offset, w, h, stride, format });
                    } else {
                        c.dead = true;
                    }
                }
            }
            ("pool", shm_pool::REQ_RESIZE) => {
                // Größere Pools sind erlaubt: neu einblenden geht ohne fd nicht – Apps
                // von LucentOS legen stattdessen einen neuen Pool an.
            }
            ("pool", shm_pool::REQ_DESTROY) | ("buffer", buffer::REQ_DESTROY) => Server::delete_id(c, m.obj),
            ("surface", surface::REQ_ATTACH) => {
                let buf = r.u();
                if let Some(Obj::Surface(s)) = c.objs.get_mut(&m.obj) {
                    s.pending = Some(buf);
                }
            }
            ("surface", surface::REQ_FRAME) => {
                let cb = r.u();
                if let Some(Obj::Surface(s)) = c.objs.get_mut(&m.obj) {
                    s.frame_pending.push(cb);
                }
            }
            ("surface", surface::REQ_COMMIT) => self.commit(ci, m.obj, desk, now),
            ("surface", surface::REQ_DESTROY) => {
                if let Some(Obj::Surface(s)) = c.objs.get(&m.obj) {
                    if let Some(w) = s.window {
                        self.windows.remove(&w);
                        desk.remove_window(w, now);
                    }
                }
                Server::delete_id(&mut self.clients[ci], m.obj);
            }
            ("wm_base", wm_base::REQ_GET_XDG_SURFACE) => {
                let id = r.u();
                let surf = r.u();
                c.objs.insert(id, Obj::XdgSurface { surface: surf });
                if let Some(Obj::Surface(s)) = c.objs.get_mut(&surf) {
                    s.xdg = Some(id);
                }
            }
            ("wm_base", wm_base::REQ_CREATE_POSITIONER) => {
                let id = r.u();
                c.objs.insert(id, Obj::Other);
            }
            ("xdg_surface", xdg_surface::REQ_GET_TOPLEVEL) => {
                let id = r.u();
                if let Some(Obj::XdgSurface { surface }) = c.objs.get(&m.obj) {
                    let surface = *surface;
                    c.objs.insert(id, Obj::Toplevel { surface });
                    if let Some(Obj::Surface(s)) = c.objs.get_mut(&surface) {
                        s.toplevel = Some(id);
                    }
                }
            }
            ("xdg_surface", xdg_surface::REQ_GET_POPUP) => {
                let id = r.u();
                c.objs.insert(id, Obj::Other);
            }
            ("toplevel", toplevel::REQ_SET_TITLE) | ("toplevel", toplevel::REQ_SET_APP_ID) => {
                let text = r.s();
                if let Some(Obj::Toplevel { surface }) = c.objs.get(&m.obj) {
                    let surface = *surface;
                    if let Some(Obj::Surface(s)) = c.objs.get_mut(&surface) {
                        if m.op == toplevel::REQ_SET_TITLE {
                            s.title = text.clone();
                            if let Some(w) = s.window {
                                desk.set_title(w, &text);
                            }
                        } else {
                            s.app_id = text;
                        }
                    }
                }
            }
            ("toplevel", toplevel::REQ_MOVE) => desk.begin_move_focused(),
            ("toplevel", toplevel::REQ_DESTROY) | ("xdg_surface", xdg_surface::REQ_DESTROY) => {
                // Das Fenster verschwindet mit dem Toplevel.
                if let Some(Obj::Toplevel { surface }) = c.objs.get(&m.obj) {
                    let surface = *surface;
                    if let Some(Obj::Surface(s)) = c.objs.get_mut(&surface) {
                        if let Some(w) = s.window.take() {
                            self.windows.remove(&w);
                            desk.remove_window(w, now);
                        }
                        s.toplevel = None;
                        s.configured = false;
                    }
                }
                Server::delete_id(&mut self.clients[ci], m.obj);
            }
            ("seat", seat::REQ_GET_POINTER) => {
                let id = r.u();
                c.objs.insert(id, Obj::Pointer);
            }
            ("seat", seat::REQ_GET_KEYBOARD) => {
                let id = r.u();
                c.objs.insert(id, Obj::Keyboard);
                // Keine xkb-Belegung: LucentOS-Apps übersetzen Tastencodes selbst.
                if let Ok(fd) = lsys::open("/dev/null", lsys::O_RDONLY | lsys::O_CLOEXEC, 0) {
                    c.conn.send_fds(id, keyboard::EV_KEYMAP, Args::new().u(keyboard::KEYMAP_NONE).u(0), &[fd]);
                }
                c.conn.send(id, keyboard::EV_REPEAT_INFO, Args::new().i(30).i(300));
                // Hat dieses Client-Fenster gerade den Fokus? Dann sofort melden.
                if let Some(w) = self.keyboard_focus {
                    if let Some(&(wc, surf)) = self.windows.get(&w) {
                        if wc == cid {
                            let serial = self.next_serial();
                            self.clients[ci].conn.send(id, keyboard::EV_ENTER, Args::new().u(serial).u(surf).arr(&[]));
                        }
                    }
                }
            }
            ("pointer", pointer::REQ_RELEASE) | ("keyboard", keyboard::REQ_RELEASE) => Server::delete_id(c, m.obj),
            ("xdg_surface", xdg_surface::REQ_ACK_CONFIGURE) | ("wm_base", wm_base::REQ_PONG) => {}
            _ => {}
        }
    }

    fn bind(&mut self, ci: usize, name: u32, ver: u32, id: u32) {
        let (w, h, mhz) = (self.out_w, self.out_h, self.refresh_mhz);
        let c = &mut self.clients[ci];
        match name {
            1 => {
                c.objs.insert(id, Obj::Compositor);
            }
            2 => {
                c.objs.insert(id, Obj::Subcompositor);
            }
            3 => {
                c.objs.insert(id, Obj::Shm);
                c.conn.send(id, shm::EV_FORMAT, Args::new().u(shm::FORMAT_ARGB8888));
                c.conn.send(id, shm::EV_FORMAT, Args::new().u(shm::FORMAT_XRGB8888));
            }
            4 => {
                c.objs.insert(id, Obj::Seat);
                c.conn.send(id, seat::EV_CAPABILITIES, Args::new().u(seat::CAP_POINTER | seat::CAP_KEYBOARD));
                if ver >= 2 {
                    c.conn.send(id, seat::EV_NAME, Args::new().s("seat0"));
                }
            }
            5 => {
                c.objs.insert(id, Obj::Output);
                c.conn.send(id, output::EV_GEOMETRY, Args::new().i(0).i(0).i(0).i(0).i(0).s("LucentOS").s("Bildschirm").i(0));
                c.conn.send(id, output::EV_MODE, Args::new().u(3).i(w).i(h).i(mhz));
                if ver >= 2 {
                    c.conn.send(id, output::EV_SCALE, Args::new().i(1));
                    c.conn.send(id, output::EV_DONE, Args::new());
                }
            }
            6 => {
                c.objs.insert(id, Obj::WmBase);
            }
            _ => {}
        }
    }

    fn commit(&mut self, ci: usize, sid: u32, desk: &mut Desktop, now: u64) {
        let cid = self.client_ids[ci];
        let serial = self.next_serial();
        let c = &mut self.clients[ci];
        let Some(Obj::Surface(s)) = c.objs.get_mut(&sid) else { return };

        // Erster Commit eines Toplevels ohne Puffer: Größe der App überlassen, aktiv melden.
        if let (Some(xdg), Some(_), false) = (s.xdg, s.toplevel, s.configured) {
            s.configured = true;
            let tl = s.toplevel.unwrap();
            let states: [u8; 4] = toplevel::STATE_ACTIVATED.to_ne_bytes();
            c.conn.send(tl, toplevel::EV_CONFIGURE, Args::new().i(0).i(0).arr(&states));
            c.conn.send(xdg, xdg_surface::EV_CONFIGURE, Args::new().u(serial));
            return;
        }

        let pending = s.pending.take();
        let title = s.title.clone();
        let app_id = s.app_id.clone();
        let window = s.window;
        let is_toplevel = s.toplevel.is_some();
        let mut img = None;
        if let Some(buf_id) = pending {
            s.attached = buf_id != 0;
            if let Some(Obj::Buffer { pool, offset, w, h, stride, format }) = c.objs.get(&buf_id) {
                let mut im = Image::new(*w, *h);
                let opaque = *format == shm::FORMAT_XRGB8888;
                for y in 0..*h as usize {
                    let src = unsafe { pool.ptr.add(offset + y * *stride as usize) as *const u32 };
                    let row = unsafe { std::slice::from_raw_parts(src, *w as usize) };
                    let dst = &mut im.px[y * *w as usize..(y + 1) * *w as usize];
                    if opaque {
                        for (d, s) in dst.iter_mut().zip(row) {
                            *d = s | 0xff00_0000;
                        }
                    } else {
                        dst.copy_from_slice(row);
                    }
                }
                img = Some(im);
                // Inhalt ist kopiert – Puffer sofort zurückgeben.
                c.conn.send(buf_id, buffer::EV_RELEASE, Args::new());
            }
        }
        // Frame-Callbacks: werden nach dem nächsten Bild bestätigt (siehe frame_done).
        if !is_toplevel {
            return;
        }
        match (window, img) {
            (None, Some(im)) => {
                let w = desk.add_window(if title.is_empty() { "Fenster" } else { &title }, &app_id, im.w, im.h, now);
                desk.set_content(w, im);
                if let Some(Obj::Surface(s)) = self.clients[ci].objs.get_mut(&sid) {
                    s.window = Some(w);
                }
                self.windows.insert(w, (cid, sid));
                self.set_keyboard_focus(Some(w));
            }
            (Some(w), Some(im)) => desk.set_content(w, im),
            _ => {}
        }
    }

    /// Nach jedem angezeigten Bild: Frame-Callbacks aller Oberflächen bestätigen.
    pub fn frame_done(&mut self) {
        let t = self.time();
        for c in &mut self.clients {
            let mut done = Vec::new();
            for o in c.objs.values_mut() {
                if let Obj::Surface(s) = o {
                    done.append(&mut s.frame_pending);
                }
            }
            for cb in done {
                c.conn.send(cb, callback::EV_DONE, Args::new().u(t));
                c.conn.send(1, display::EV_DELETE_ID, Args::new().u(cb));
            }
        }
        self.flush_all();
    }

    pub fn has_pending_frames(&self) -> bool {
        self.clients.iter().any(|c| c.objs.values().any(|o| matches!(o, Obj::Surface(s) if !s.frame_pending.is_empty())))
    }

    fn find_ids<F: Fn(&Obj) -> bool>(&self, ci: usize, f: F) -> Vec<u32> {
        self.clients[ci].objs.iter().filter(|(_, o)| f(o)).map(|(id, _)| *id).collect()
    }

    /// Fenster schließen lassen (Schließen-Knopf, Super+Q).
    pub fn close(&mut self, win: u32) -> bool {
        let Some(&(cid, sid)) = self.windows.get(&win) else { return false };
        let Some(ci) = self.client_index(cid) else { return false };
        let c = &mut self.clients[ci];
        if let Some(Obj::Surface(s)) = c.objs.get(&sid) {
            if let Some(tl) = s.toplevel {
                c.conn.send(tl, toplevel::EV_CLOSE, Args::new());
                return true;
            }
        }
        false
    }

    /// Neue Größe an die App melden (xdg_toplevel.configure).
    pub fn configure(&mut self, win: u32, w: i32, h: i32, maximized: bool) {
        let Some(&(cid, sid)) = self.windows.get(&win) else { return };
        let Some(ci) = self.client_index(cid) else { return };
        let serial = self.next_serial();
        let active = self.keyboard_focus == Some(win);
        let c = &mut self.clients[ci];
        let Some(Obj::Surface(s)) = c.objs.get(&sid) else { return };
        let (Some(tl), Some(xdg)) = (s.toplevel, s.xdg) else { return };
        let mut states = Vec::new();
        if maximized {
            states.extend_from_slice(&toplevel::STATE_MAXIMIZED.to_ne_bytes());
        }
        if active {
            states.extend_from_slice(&toplevel::STATE_ACTIVATED.to_ne_bytes());
        }
        c.conn.send(tl, toplevel::EV_CONFIGURE, Args::new().i(w.max(1)).i(h.max(1)).arr(&states));
        c.conn.send(xdg, xdg_surface::EV_CONFIGURE, Args::new().u(serial));
    }

    pub fn set_keyboard_focus(&mut self, win: Option<u32>) {
        if self.keyboard_focus == win {
            return;
        }
        if let Some(old) = self.keyboard_focus.take() {
            if let Some(&(cid, sid)) = self.windows.get(&old) {
                if let Some(ci) = self.client_index(cid) {
                    let serial = self.next_serial();
                    for k in self.find_ids(ci, |o| matches!(o, Obj::Keyboard)) {
                        self.clients[ci].conn.send(k, keyboard::EV_LEAVE, Args::new().u(serial).u(sid));
                    }
                }
            }
        }
        if let Some(new) = win {
            if let Some(&(cid, sid)) = self.windows.get(&new) {
                if let Some(ci) = self.client_index(cid) {
                    let serial = self.next_serial();
                    for k in self.find_ids(ci, |o| matches!(o, Obj::Keyboard)) {
                        self.clients[ci].conn.send(k, keyboard::EV_ENTER, Args::new().u(serial).u(sid).arr(&[]));
                    }
                    self.keyboard_focus = Some(new);
                }
            }
        }
    }

    pub fn key(&mut self, win: u32, code: u16, pressed: bool) {
        self.set_keyboard_focus(Some(win));
        let Some(&(cid, _)) = self.windows.get(&win) else { return };
        let Some(ci) = self.client_index(cid) else { return };
        let (serial, t) = (self.next_serial(), self.time());
        for k in self.find_ids(ci, |o| matches!(o, Obj::Keyboard)) {
            self.clients[ci].conn.send(k, keyboard::EV_KEY, Args::new().u(serial).u(t).u(code as u32).u(pressed as u32));
        }
    }

    fn pointer_enter(&mut self, win: Option<u32>, x: f32, y: f32) {
        if self.pointer_focus == win {
            return;
        }
        if let Some(old) = self.pointer_focus.take() {
            if let Some(&(cid, sid)) = self.windows.get(&old) {
                if let Some(ci) = self.client_index(cid) {
                    let serial = self.next_serial();
                    for p in self.find_ids(ci, |o| matches!(o, Obj::Pointer)) {
                        self.clients[ci].conn.send(p, pointer::EV_LEAVE, Args::new().u(serial).u(sid));
                        self.clients[ci].conn.send(p, pointer::EV_FRAME, Args::new());
                    }
                }
            }
        }
        if let Some(new) = win {
            if let Some(&(cid, sid)) = self.windows.get(&new) {
                if let Some(ci) = self.client_index(cid) {
                    let serial = self.next_serial();
                    for p in self.find_ids(ci, |o| matches!(o, Obj::Pointer)) {
                        self.clients[ci].conn.send(p, pointer::EV_ENTER, Args::new().u(serial).u(sid).fixed(x as f64).fixed(y as f64));
                    }
                    self.pointer_focus = Some(new);
                }
            }
        }
    }

    pub fn pointer_leave_all(&mut self) {
        self.pointer_enter(None, 0.0, 0.0);
    }

    fn pointer_send(&mut self, win: u32, f: impl Fn(u32, u32, u32) -> Vec<(u16, Args)>) {
        let Some(&(cid, _)) = self.windows.get(&win) else { return };
        let Some(ci) = self.client_index(cid) else { return };
        let (serial, t) = (self.next_serial(), self.time());
        for p in self.find_ids(ci, |o| matches!(o, Obj::Pointer)) {
            for (op, args) in f(serial, t, p) {
                self.clients[ci].conn.send(p, op, args);
            }
            self.clients[ci].conn.send(p, pointer::EV_FRAME, Args::new());
        }
    }

    pub fn motion(&mut self, win: u32, x: f32, y: f32) {
        self.pointer_enter(Some(win), x, y);
        self.pointer_send(win, |_, t, _| vec![(pointer::EV_MOTION, Args::new().u(t).fixed(x as f64).fixed(y as f64))]);
    }

    pub fn button(&mut self, win: u32, btn: u16, pressed: bool) {
        self.pointer_send(win, |serial, t, _| vec![(pointer::EV_BUTTON, Args::new().u(serial).u(t).u(btn as u32).u(pressed as u32))]);
    }

    pub fn scroll(&mut self, win: u32, dx: f32, dy: f32) {
        self.pointer_send(win, |_, t, _| {
            let mut v = Vec::new();
            if dy != 0.0 {
                v.push((pointer::EV_AXIS, Args::new().u(t).u(0).fixed(dy as f64 * 10.0)));
            }
            if dx != 0.0 {
                v.push((pointer::EV_AXIS, Args::new().u(t).u(1).fixed(dx as f64 * 10.0)));
            }
            v
        });
    }
}

fn obj_kind(o: &Obj) -> &'static str {
    match o {
        Obj::Display => "display",
        Obj::Registry => "registry",
        Obj::Compositor => "compositor",
        Obj::Subcompositor => "subcompositor",
        Obj::Region => "region",
        Obj::Surface(_) => "surface",
        Obj::Shm => "shm",
        Obj::Pool(_) => "pool",
        Obj::Buffer { .. } => "buffer",
        Obj::Seat => "seat",
        Obj::Pointer => "pointer",
        Obj::Keyboard => "keyboard",
        Obj::Output => "output",
        Obj::WmBase => "wm_base",
        Obj::XdgSurface { .. } => "xdg_surface",
        Obj::Toplevel { .. } => "toplevel",
        Obj::Other => "other",
    }
}
