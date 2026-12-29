//! Eigener Wayland-Server für LucentOS-Apps und fremde Programme (GTK, Qt, foot …).
//!
//! Unterstützt: wl_compositor/-subcompositor (Unterflächen), wl_shm (auch vergrößerte Pools),
//! wl_seat mit xkb-Belegung, wl_output, xdg_wm_base (Fenster und Popup-Menüs mit
//! Positionierung), wl_data_device_manager (Zwischenablage) und xdg-decoration.
//!
//! GPU-Puffer (zwp_linux_dmabuf_v1): im Vollbild direkt auf den Bildschirm, sonst liest sie
//! ein Hilfsprogramm zurück (gpu.rs). Ohne das Hilfsprogramm werden sie nicht angeboten.
//!
//! Andere Apps zeichnen in gemeinsamen Speicher. Bei jedem `commit` kopiert der Server das Bild
//! (samt Unterflächen, zugeschnitten auf die Fenstergeometrie) in den Desktop und gibt den
//! Puffer sofort frei. Mit Server-Dekoration zeichnet der Compositor Titelzeile und Rahmen,
//! sonst (GTK) die App selbst.

use crate::desktop::{Desktop, Tile};
use crate::gpu::{self, Dma, Gpu, Use};
use crate::xkb;
use crate::xwm::{XEvent, Xwm};
use lsys::PollFd;
use lucent_ui::keymap::Layout;
use lucent_ui::{Image, Rect};
use lucent_wayland::wire::{Args, Conn, Msg};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Globale Objekte: (Name, Schnittstelle, Version)
const GLOBALS: &[(u32, &str, u32)] = &[
    (1, "wl_compositor", 5),
    (2, "wl_subcompositor", 1),
    (3, "wl_shm", 1),
    (4, "wl_seat", 7),
    (5, "wl_output", 4),
    (6, "xdg_wm_base", 5),
    (7, "wl_data_device_manager", 3),
    (8, "zxdg_decoration_manager_v1", 1),
    (9, "wp_viewporter", 1),
    (10, "wp_fractional_scale_manager_v1", 1),
    (11, "wp_cursor_shape_manager_v1", 1),
    (12, "zwp_relative_pointer_manager_v1", 1),
    (13, "zwp_pointer_constraints_v1", 1),
    (17, "zwp_idle_inhibit_manager_v1", 1),
];

/// Nur für den Dienst, der den Bildschirm an Discord, Browser usw. weiterreicht
const SHARE_GLOBALS: &[(u32, &str, u32)] = &[(14, "ext_output_image_capture_source_manager_v1", 1), (15, "ext_image_copy_capture_manager_v1", 1)];

/// Nur mit laufendem Hilfsprogramm
const GPU_GLOBAL: (u32, &str, u32) = (16, "zwp_linux_dmabuf_v1", 4);

const SERVER_ID_START: u32 = 0xff00_0000;

struct Pool {
    fd: i32,
    ptr: *mut u8,
    len: usize,
}
impl Drop for Pool {
    fn drop(&mut self) {
        unsafe { lsys::munmap(self.ptr, self.len) };
        lsys::close(self.fd);
    }
}

struct Buf {
    pool: Rc<RefCell<Pool>>,
    offset: usize,
    w: i32,
    h: i32,
    stride: i32,
    opaque: bool,
}

/// xdg_positioner
#[derive(Clone, Default)]
struct Pos {
    w: i32,
    h: i32,
    ar: Rect,
    anchor: u32,
    gravity: u32,
    adjust: u32,
    ox: i32,
    oy: i32,
}

impl Pos {
    /// Lage des Popups relativ zur Geometrie des Elternfensters (ohne Bildschirmgrenzen).
    fn place(&self, flip_x: bool, flip_y: bool) -> Rect {
        let flip = |v: u32, a: u32, b: u32| if v == a { b } else if v == b { a } else { v };
        // Anker/Schwerkraft: 1 oben, 2 unten, 3 links, 4 rechts, 5 oben-links, 6 unten-links, 7 oben-rechts, 8 unten-rechts
        let (mut an, mut gr) = (self.anchor, self.gravity);
        if flip_y {
            an = flip(flip(flip(an, 1, 2), 5, 6), 7, 8);
            gr = flip(flip(flip(gr, 1, 2), 5, 6), 7, 8);
        }
        if flip_x {
            an = flip(flip(flip(an, 3, 4), 5, 7), 6, 8);
            gr = flip(flip(flip(gr, 3, 4), 5, 7), 6, 8);
        }
        let ar = self.ar;
        let ax = match an {
            3 | 5 | 6 => ar.x,
            4 | 7 | 8 => ar.x + ar.w,
            _ => ar.x + ar.w / 2,
        };
        let ay = match an {
            1 | 5 | 7 => ar.y,
            2 | 6 | 8 => ar.y + ar.h,
            _ => ar.y + ar.h / 2,
        };
        let x = match gr {
            3 | 5 | 6 => ax - self.w,
            4 | 7 | 8 => ax,
            _ => ax - self.w / 2,
        };
        let y = match gr {
            1 | 5 | 7 => ay - self.h,
            2 | 6 | 8 => ay,
            _ => ay - self.h / 2,
        };
        Rect::new(x + self.ox, y + self.oy, self.w.max(1), self.h.max(1))
    }
}

struct Top {
    tl: u32,
    title: String,
    app_id: String,
    deco: Option<u32>,
    /// 1 Client zeichnet Rahmen, 2 Server
    deco_mode: u32,
    size: (i32, i32),
    tile: Tile,
    want_max: bool,
    want_full: bool,
}

struct Pop {
    popup: u32,
    /// Oberfläche des Elternfensters (Toplevel oder Popup)
    parent: u32,
    pos: Pos,
    rel: Rect,
    grab: bool,
}

#[derive(Default)]
enum Role {
    #[default]
    None,
    Toplevel(Top),
    Popup(Pop),
    Sub,
    /// Oberfläche eines X11-Fensters (Xwayland, rootless): X-Fensternummer
    X11(u32),
}

#[derive(Default)]
struct Surf {
    p_buf: Option<u32>,
    p_frames: Vec<u32>,
    p_geo: Option<Rect>,
    img: Option<Rc<Image>>,
    /// Aktueller GPU-Puffer; `img` ist dann das zuletzt zurückgelesene Bild
    dma: Option<Rc<Use>>,
    /// `dma` soll zurückgelesen werden
    want: bool,
    /// Laufendes Rücklesen (Auftragsnummer)
    reading: Option<u32>,
    frames: Vec<u32>,
    geo: Option<Rect>,
    xdg: Option<u32>,
    role: Role,
    parent: Option<u32>,
    sub_pos: (i32, i32),
    children: Vec<u32>,
    configured: bool,
    window: Option<u32>,
    /// Puffer-Skalierung (wl_surface.set_buffer_scale), 0 = 1
    p_bscale: Option<i32>,
    bscale: i32,
    /// Viewport (wp_viewport): Quelle in Oberflächenkoordinaten, Ziel in logischer Größe
    p_src: Option<Option<(f32, f32, f32, f32)>>,
    p_dst: Option<Option<(i32, i32)>>,
    src: Option<(f32, f32, f32, f32)>,
    dst: Option<(i32, i32)>,
}

impl Surf {
    /// Logische Größe (Oberflächenkoordinaten)
    fn logical(&self) -> Option<(f32, f32)> {
        let img = self.img.as_ref()?;
        if let Some((w, h)) = self.dst {
            return Some((w as f32, h as f32));
        }
        if let Some((_, _, w, h)) = self.src {
            return Some((w, h));
        }
        let b = self.bscale.max(1) as f32;
        Some((img.w as f32 / b, img.h as f32 / b))
    }
}

/// Im Aufbau befindlicher GPU-Puffer (zwp_linux_buffer_params_v1)
#[derive(Default)]
struct Params {
    /// Ebenen: (Deskriptor, Abstand, Zeilenlänge)
    planes: [Option<(i32, u32, u32)>; 4],
    modifier: Option<u64>,
    /// Doppelte Ebene oder verschiedene Modifier
    bad: bool,
    used: bool,
}
impl Drop for Params {
    fn drop(&mut self) {
        for p in self.planes.iter_mut().filter_map(|p| p.take()) {
            lsys::close(p.0);
        }
    }
}

enum Obj {
    Display,
    Registry,
    Callback,
    Compositor,
    Subcompositor,
    Region,
    Surface(Box<Surf>),
    Subsurface { surface: u32 },
    Shm,
    Pool(Rc<RefCell<Pool>>),
    Buffer(Buf),
    DmaManager,
    DmaParams(Params),
    DmaFeedback,
    Dma(Rc<Dma>),
    Seat,
    Pointer,
    Keyboard,
    Touch,
    Output,
    WmBase,
    Positioner(Pos),
    XdgSurface { surface: u32 },
    Toplevel { surface: u32 },
    Popup { surface: u32 },
    DataManager,
    DataSource { mimes: Vec<String>, actions: u32 },
    DataDevice,
    DataOffer { src: Option<(u32, u32)> },
    DecoManager,
    Deco { surface: u32 },
    Viewporter,
    Viewport { surface: u32 },
    FracManager,
    Frac,
    ShapeManager,
    ShapeDevice,
    RelManager,
    RelPointer,
    Constraints,
    Constraint(Hold),
    IdleManager,
    /// Hält den Bildschirm wach, solange diese Oberfläche zu sehen ist
    Inhibitor(u32),
    CapSources,
    CapSource,
    CapManager,
    /// Laufende Übertragung: mit Zeiger?, erstes Bild schon geliefert?
    CapSession(bool, bool),
    /// Ein Bild davon: (Übertragung, Puffer)
    CapFrame(u32, u32),
}

/// Laufendes Ziehen und Ablegen (Drag-and-Drop): Quelle plus aktuellem Ziel
struct Drag {
    /// Quelle: (Client, Datenquelle)
    source: (u32, u32),
    /// Ziel: (Client, data_device, data_offer); None = über keinem passenden Fenster
    target: Option<(u32, u32, u32)>,
    /// Das Ziel nimmt einen der angebotenen Typen
    accepted: bool,
    /// Ausgehandelt: 1 kopieren, 2 verschieben, 4 nachfragen, 0 nichts
    action: u32,
}

/// Maussperre einer App (zwp_locked_pointer_v1 / zwp_confined_pointer_v1)
#[derive(Clone, Copy)]
struct Hold {
    surface: u32,
    /// true: Zeiger steht still, nur Bewegungen zählen; false: Zeiger bleibt im Fenster
    lock: bool,
    /// Gilt nur einmal (oneshot), nach dem Freigeben nicht wieder
    once: bool,
    /// Verbraucht (oneshot) oder Oberfläche weg
    over: bool,
    /// Wo der Zeiger nach dem Freigeben stehen soll (Oberflächenkoordinaten)
    hint: Option<(f32, f32)>,
}

fn kind(o: &Obj) -> &'static str {
    match o {
        Obj::Display => "display",
        Obj::Registry => "registry",
        Obj::Callback => "callback",
        Obj::Compositor => "compositor",
        Obj::Subcompositor => "subcompositor",
        Obj::Region => "region",
        Obj::Surface(_) => "surface",
        Obj::Subsurface { .. } => "subsurface",
        Obj::Shm => "shm",
        Obj::Pool(_) => "pool",
        Obj::Buffer(_) | Obj::Dma(_) => "buffer",
        Obj::DmaManager => "dma_manager",
        Obj::DmaParams(_) => "dma_params",
        Obj::DmaFeedback => "dma_feedback",
        Obj::Seat => "seat",
        Obj::Pointer => "pointer",
        Obj::Keyboard => "keyboard",
        Obj::Touch => "touch",
        Obj::Output => "output",
        Obj::WmBase => "wm_base",
        Obj::Positioner(_) => "positioner",
        Obj::XdgSurface { .. } => "xdg_surface",
        Obj::Toplevel { .. } => "toplevel",
        Obj::Popup { .. } => "popup",
        Obj::DataManager => "data_manager",
        Obj::DataSource { .. } => "data_source",
        Obj::DataDevice => "data_device",
        Obj::DataOffer { .. } => "data_offer",
        Obj::DecoManager => "deco_manager",
        Obj::Deco { .. } => "deco",
        Obj::Viewporter => "viewporter",
        Obj::Viewport { .. } => "viewport",
        Obj::FracManager => "frac_manager",
        Obj::Frac => "frac",
        Obj::ShapeManager => "shape_manager",
        Obj::ShapeDevice => "shape_device",
        Obj::RelManager => "rel_manager",
        Obj::RelPointer => "rel_pointer",
        Obj::Constraints => "constraints",
        Obj::Constraint(_) => "constraint",
        Obj::IdleManager => "idle_manager",
        Obj::Inhibitor(_) => "inhibitor",
        Obj::CapSources => "cap_sources",
        Obj::CapSource => "cap_source",
        Obj::CapManager => "cap_manager",
        Obj::CapSession(..) => "cap_session",
        Obj::CapFrame(..) => "cap_frame",
    }
}

/// Zerstörende Anfragen (Schnittstelle, Opcode)
fn is_destructor(k: &str, op: u16) -> bool {
    matches!(
        (k, op),
        ("region", 0)
            | ("surface", 0)
            | ("subcompositor", 0)
            | ("subsurface", 0)
            | ("pool", 1)
            | ("buffer", 0)
            | ("dma_manager", 0)
            | ("dma_params", 0)
            | ("dma_feedback", 0)
            | ("seat", 3)
            | ("pointer", 1)
            | ("keyboard", 0)
            | ("touch", 0)
            | ("output", 0)
            | ("wm_base", 0)
            | ("positioner", 0)
            | ("xdg_surface", 0)
            | ("toplevel", 0)
            | ("popup", 0)
            | ("data_source", 1)
            | ("data_device", 2)
            | ("data_offer", 2)
            | ("deco_manager", 0)
            | ("deco", 0)
            | ("viewporter", 0)
            | ("viewport", 0)
            | ("frac_manager", 0)
            | ("frac", 0)
            | ("shape_manager", 0)
            | ("shape_device", 0)
            | ("rel_manager", 0)
            | ("rel_pointer", 0)
            | ("constraints", 0)
            | ("constraint", 0)
            | ("idle_manager", 0)
            | ("inhibitor", 0)
            | ("cap_sources", 1)
            | ("cap_source", 0)
            | ("cap_manager", 2)
            | ("cap_session", 1)
            | ("cap_frame", 0)
    )
}

struct Ent {
    o: Obj,
    v: u32,
}

struct Client {
    id: u32,
    conn: Conn,
    objs: HashMap<u32, Ent>,
    /// Darf den Bildschirm lesen (nach Rückfrage)
    share: bool,
    dead: bool,
    next_server_id: u32,
}

impl Client {
    fn surf(&self, id: u32) -> Option<&Surf> {
        match self.objs.get(&id) {
            Some(Ent { o: Obj::Surface(s), .. }) => Some(s),
            _ => None,
        }
    }
    fn surf_mut(&mut self, id: u32) -> Option<&mut Surf> {
        match self.objs.get_mut(&id) {
            Some(Ent { o: Obj::Surface(s), .. }) => Some(s),
            _ => None,
        }
    }
    fn ids(&self, f: impl Fn(&Obj) -> bool) -> Vec<(u32, u32)> {
        self.objs.iter().filter(|(_, e)| f(&e.o)).map(|(id, e)| (*id, e.v)).collect()
    }
    fn alloc(&mut self) -> u32 {
        let id = self.next_server_id;
        self.next_server_id += 1;
        id
    }
}

type OwnClip = (std::sync::Arc<Vec<u8>>, bool);
/// Kennung für Inhalte, die der Desktop selbst anbietet (Clients beginnen bei 1)
const OWN: (u32, u32) = (0, 0);
const TEXT_MIMES: [&str; 5] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING", "TEXT"];

/// In einem Faden, denn die App liest, wann sie will
fn write_clip(fd: i32, data: std::sync::Arc<Vec<u8>>) {
    use std::io::Write;
    use std::os::fd::FromRawFd;
    let mut f = unsafe { std::fs::File::from_raw_fd(fd) };
    std::thread::spawn(move || {
        let _ = f.write_all(&data);
    });
}

/// So lange wartet eine neue Größe höchstens auf die Antwort der App
const ANSWER_MS: u32 = 100;

pub struct Server {
    pub listen_fd: i32,
    /// Größen, auf die eine App noch nicht geantwortet hat: Fenster → (gesendet um ms, Art,
    /// neueste noch nicht gesendete Größe)
    asked: HashMap<u32, (u32, Tile, Option<(i32, i32)>)>,
    clients: Vec<Client>,
    serial: u32,
    /// Desktop-Fenster (auch Popups) → (Client, Oberfläche)
    windows: HashMap<u32, (u32, u32)>,
    /// Offene Popups in Reihenfolge (Client, Oberfläche)
    popups: Vec<(u32, u32)>,
    next_client_id: u32,
    pointer_focus: Option<(u32, u32)>,
    /// Gewünschte Zeigerform der App unter dem Zeiger (siehe cursor.rs)
    pub pointer_shape: u32,
    /// Wirksame Maussperre: (Client, Objekt, Fenster, Zeiger steht still)
    hold: Option<(u32, u32, u32, bool)>,
    /// Bewegung seit der letzten Meldung: beschleunigt (logisch) und roh
    rel: [f32; 4],
    /// Bildschirmübertragung: erlaubt?, offene Bilder, neues Bild da
    share: Share,
    caps: Vec<Cap>,
    pub cap_changed: bool,
    /// Zeiger soll nach dem Freigeben hierhin (Bildschirmpunkt)
    warp: Option<(f32, f32)>,
    /// Fenster mit Tastaturfokus (Toplevel)
    keyboard_focus: Option<u32>,
    /// Oberfläche, die gerade Tasten bekommt (bei offenem Menü das Popup)
    kb_target: Option<(u32, u32)>,
    depressed: u32,
    locked: u32,
    layout: Layout,
    /// Tastenwiederholung: (Rate pro Sekunde, Verzögerung in ms)
    repeat: (i32, i32),
    /// Zwischenablage: (Client, Quelle)
    selection: Option<(u32, u32)>,
    /// Eigener Inhalt der Zwischenablage (aus dem Verlauf oder von einer beendeten App)
    own: Option<OwnClip>,
    /// Kopie der aktuellen Auswahl, falls die App endet
    backup: Option<OwnClip>,
    /// Laufendes Ziehen und Ablegen
    drag: Option<Drag>,
    /// Abgelegt, aber vom Ziel noch nicht fertig abgeholt: (Quelle, Ziel-Client, Angebot)
    dropped: Vec<((u32, u32), u32, u32)>,
    /// Ist gerade eine Maustaste gedrückt? Nur dann beginnt ein Ziehen
    pressed: bool,
    /// Kopiertes für den Verlauf abholen: Leseende und ob es ein Bild ist
    pub record: bool,
    pub captures: Vec<(i32, bool)>,
    start: std::time::Instant,
    out_w: i32,
    out_h: i32,
    refresh_mhz: i32,
    /// Bildschirmskalierung (physische Pixel je logischem Pixel)
    scale: f32,
    /// Speicher des zuletzt ersetzten Bildes
    spare: Option<Image>,
    /// Tasten, die `kb_target` gerade für gedrückt hält
    down: Vec<u16>,
    /// GPU-Puffer: Hilfsprogramm, freigewordene Puffer, laufende Nummer
    gpu: Option<Gpu>,
    released: gpu::Released,
    next_dma: u64,
    /// Vollbild darf direkt aus dem GPU-Puffer gezeigt werden (setzt die Hauptschleife)
    pub scan: bool,
    /// Seit wann auf ein zurückgelesenes Bild gewartet wird
    held: Option<u64>,
    x: XState,
}

/// Rootless Xwayland: wartet auf das erste X-Programm, startet dann Xwayland
#[derive(Default)]
struct XState {
    /// Lauschendes X-Socket (/tmp/.X11-unix/XN), -1 = kein X11
    listen: i32,
    display: u32,
    /// Befehl zum Start (Programm, Argumente davor)
    cmd: Vec<String>,
    wm: Option<Xwm>,
    /// Wayland-Client von Xwayland
    cid: Option<u32>,
    child: Option<std::process::Child>,
    /// Letzter Start (stirbt Xwayland gleich wieder, nicht endlos neu starten)
    last: Option<std::time::Instant>,
    /// WL_SURFACE_ID kam vor der Oberfläche: Oberfläche → X-Fenster
    pending: HashMap<u32, u32>,
    /// X-Fenster → Oberfläche
    surf: HashMap<u32, u32>,
    /// Zuletzt gesehene Stellen der X-Fenster (Entprellen)
    moves: Vec<(u32, i32, i32)>,
    /// Zuletzt an XWayland gemeldete Reihenfolge (unten → oben)
    stack: Vec<u32>,
}

impl Server {
    pub fn new(w: i32, h: i32, refresh: u32) -> Result<Server, String> {
        let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".into());
        let path = format!("{dir}/wayland-0");
        let _ = std::fs::remove_file(&path);
        gpu_marker(gpu::State::Off);
        let fd = lsys::socket(lsys::AF_UNIX, lsys::SOCK_STREAM | lsys::SOCK_NONBLOCK | lsys::SOCK_CLOEXEC, 0).map_err(|e| e.to_string())?;
        lsys::bind_unix(fd, &path).map_err(|e| format!("{path}: {e}"))?;
        lsys::listen(fd, 16).map_err(|e| e.to_string())?;
        std::env::set_var("WAYLAND_DISPLAY", "wayland-0");
        Ok(Server::on(fd, w, h, refresh))
    }

    /// Server auf einem schon lauschenden Socket
    fn on(fd: i32, w: i32, h: i32, refresh: u32) -> Server {
        Server {
            listen_fd: fd,
            clients: Vec::new(),
            serial: 1,
            windows: HashMap::new(),
            popups: Vec::new(),
            next_client_id: 1,
            pointer_focus: None,
            pointer_shape: 1,
            hold: None,
            rel: [0.0; 4],
            warp: None,
            share: Share::Idle,
            caps: Vec::new(),
            cap_changed: false,
            keyboard_focus: None,
            kb_target: None,
            depressed: 0,
            locked: 0,
            layout: Layout::De,
            repeat: (30, 300),
            selection: None,
            own: None,
            backup: None,
            drag: None,
            dropped: Vec::new(),
            pressed: false,
            record: false,
            captures: Vec::new(),
            start: std::time::Instant::now(),
            out_w: w,
            out_h: h,
            refresh_mhz: refresh as i32 * 1000,
            scale: 1.0,
            spare: None,
            down: Vec::new(),
            asked: HashMap::new(),
            gpu: None,
            released: Default::default(),
            next_dma: 0,
            scan: false,
            held: None,
            x: XState { listen: -1, ..Default::default() },
        }
    }

    /// Physisch → logisch
    fn lg(&self, v: i32) -> i32 {
        (v as f32 / self.scale).round() as i32
    }

    /// Skalierung setzen und allen Apps mitteilen (Ausgabe, Bruchteil, neue Größen)
    pub fn set_scale(&mut self, scale: f32, desk: &mut Desktop) {
        let scale = scale.clamp(0.5, 4.0);
        if (scale - self.scale).abs() < 0.001 {
            return;
        }
        self.scale = scale;
        let int = scale.ceil() as i32;
        let frac = (scale * 120.0).round() as u32;
        for c in &mut self.clients {
            for (o, v) in c.ids(|o| matches!(o, Obj::Output)) {
                if v >= 2 {
                    c.conn.send(o, 3, Args::new().i(int));
                    c.conn.send(o, 2, Args::new());
                }
            }
            for (f, _) in c.ids(|o| matches!(o, Obj::Frac)) {
                c.conn.send(f, 0, Args::new().u(frac));
            }
        }
        let wins: Vec<u32> = self.windows.keys().copied().collect();
        for w in wins {
            if let Some(b) = desk.body_of(w) {
                let (lw, lh) = (self.lg(b.w), self.lg(b.h));
                let Some(&(cid, sid)) = self.windows.get(&w) else { continue };
                let Some(ci) = self.ci(cid) else { continue };
                if let Some(Surf { role: Role::Toplevel(t), .. }) = self.clients[ci].surf_mut(sid) {
                    t.size = (lw.max(1), lh.max(1));
                }
                self.send_configure(w);
            }
        }
        self.flush_all();
    }

    /// Tastenwiederholung allen Apps neu mitteilen
    pub fn set_repeat(&mut self, rate: i32, delay: i32) {
        let r = (rate.clamp(1, 100), delay.clamp(100, 2000));
        if r == self.repeat {
            return;
        }
        self.repeat = r;
        for c in &mut self.clients {
            for (k, v) in c.ids(|o| matches!(o, Obj::Keyboard)) {
                if v >= 4 {
                    c.conn.send(k, 5, Args::new().i(r.0).i(r.1));
                }
            }
        }
        self.flush_all();
    }

    pub fn set_layout(&mut self, l: Layout) {
        self.layout = l;
    }

    fn time(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }
    fn next_serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }
    fn ci(&self, cid: u32) -> Option<usize> {
        self.clients.iter().position(|c| c.id == cid && !c.dead)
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
        if self.x.listen >= 0 && self.x.cid.is_none() {
            // Xwayland fragt nur beim Start nach GPU-Puffern: so lange warten
            v.push(PollFd::new(if self.gpu_starting() { -1 } else { self.x.listen }));
        }
        if let Some(wm) = &self.x.wm {
            let mut p = PollFd::new(wm.fd);
            if wm.wants_write() {
                p.events |= lsys::POLLOUT;
            }
            v.push(p);
        }
        v.push(PollFd::new(self.gpu.as_ref().map_or(-1, |g| g.sock)));
        v
    }

    /// Nach poll(): Anfragen bearbeiten, neue Verbindungen annehmen.
    pub fn dispatch(&mut self, fds: &[PollFd], desk: &mut Desktop, now: u64) {
        let n = self.clients.len();
        for (i, f) in fds.iter().skip(1).enumerate().take(n) {
            if f.readable() || f.hangup() {
                if !self.clients[i].conn.fill() {
                    self.clients[i].dead = true;
                }
                while let Some(m) = self.clients[i].conn.next() {
                    self.request(i, m, desk, now);
                    if self.clients[i].dead {
                        break;
                    }
                }
            }
        }
        // X11: erstes Programm meldet sich → Xwayland starten; Fenstermanager bedienen
        let mut k = 1 + n;
        if self.x.listen >= 0 && self.x.cid.is_none() {
            if fds.get(k).is_some_and(|f| f.readable()) {
                self.spawn_xwayland();
            }
            k += 1;
        }
        if fds.get(k).is_some_and(|f| f.readable() || f.hangup()) {
            if let Some(wm) = &mut self.x.wm {
                wm.read();
            }
        }
        self.x_events(desk, now);
        self.gpu_events(desk, now);
        if fds.first().map(|f| f.readable()).unwrap_or(false) {
            while let Ok(fd) = lsys::accept(self.listen_fd) {
                let mut objs = HashMap::new();
                objs.insert(1, Ent { o: Obj::Display, v: 1 });
                self.clients.push(Client { id: self.next_client_id, conn: Conn::new(fd), objs, dead: false, share: share_service(fd), next_server_id: SERVER_ID_START });
                self.next_client_id += 1;
            }
        }
        self.flush_all();
        self.reap(desk, now);
    }

    pub fn flush_all(&mut self) {
        for (cid, id, serial) in std::mem::take(&mut *self.released.borrow_mut()) {
            if let Some(c) = self.clients.iter_mut().find(|c| c.id == cid) {
                if matches!(c.objs.get(&id), Some(Ent { o: Obj::Dma(d), .. }) if d.serial == serial) {
                    c.conn.send(id, 0, Args::new());
                }
            }
        }
        for c in &mut self.clients {
            if !c.conn.flush() {
                c.dead = true;
            }
        }
        if let Some(wm) = &mut self.x.wm {
            if !wm.flush() || wm.dead {
                eprintln!("lucent-shell: X11-Fenstermanager getrennt");
                lsys::close(wm.fd);
                self.x.wm = None;
            }
        }
    }

    fn reap(&mut self, desk: &mut Desktop, now: u64) {
        while let Some(i) = self.clients.iter().position(|c| c.dead) {
            let cid = self.clients[i].id;
            let gone: Vec<u32> = self.windows.iter().filter(|(_, (c, _))| *c == cid).map(|(w, _)| *w).collect();
            for w in gone {
                self.windows.remove(&w);
                desk.remove_window(w, now);
                if self.keyboard_focus == Some(w) {
                    self.keyboard_focus = None;
                }
            }
            self.popups.retain(|p| p.0 != cid);
            self.caps.retain(|x| x.cid != cid);
            if self.pointer_focus.map(|p| p.0) == Some(cid) {
                self.pointer_focus = None;
            }
            if self.kb_target.map(|p| p.0) == Some(cid) {
                self.kb_target = None;
            }
            if self.selection.map(|s| s.0) == Some(cid) {
                self.selection = None;
                self.own = self.backup.take(); // Kopiertes überlebt das Ende der App
            }
            // Stirbt die Quelle oder das Ziel eines Ziehens, endet es ersatzlos
            if self.drag.as_ref().is_some_and(|d| d.source.0 == cid || d.target.is_some_and(|t| t.0 == cid)) {
                self.drag_cancel();
            }
            for (src, _, _) in self.dropped.iter().filter(|d| d.1 == cid).copied().collect::<Vec<_>>() {
                self.source_send(src, 2, Args::new());
            }
            self.dropped.retain(|d| d.0 .0 != cid && d.1 != cid);
            self.clients.remove(i);
            if self.x.cid == Some(cid) {
                eprintln!("lucent-shell: Xwayland beendet");
                self.x.cid = None;
                // Lief es eine Weile, war es kein Fehlstart: Das nächste X-Programm darf sofort
                if self.x.last.is_some_and(|t| t.elapsed().as_secs() >= 5) {
                    self.x.last = None;
                }
                if let Some(wm) = self.x.wm.take() {
                    lsys::close(wm.fd);
                }
                if let Some(mut ch) = self.x.child.take() {
                    let _ = ch.try_wait();
                }
                self.x.pending.clear();
                self.x.surf.clear();
            }
            if self.keyboard_focus.is_none() {
                let next = desk.focused();
                self.set_keyboard_focus(next);
            }
            self.sync_keyboard();
        }
    }

    /// Protokollfehler: Client trennen.
    fn fail(&mut self, ci: usize, obj: u32, msg: &str) {
        let c = &mut self.clients[ci];
        eprintln!("lucent-shell: Wayland-Client {} getrennt: {msg}", c.id);
        c.conn.send(1, 0, Args::new().u(obj).u(0).s(msg));
        c.conn.flush();
        c.dead = true;
    }

    fn delete(&mut self, ci: usize, id: u32) {
        let c = &mut self.clients[ci];
        c.objs.remove(&id);
        if id < SERVER_ID_START {
            c.conn.send(1, 1, Args::new().u(id));
        }
    }

    fn request(&mut self, ci: usize, m: Msg, desk: &mut Desktop, now: u64) {
        let mut r = m.reader();
        let Some((k, ver)) = self.clients[ci].objs.get(&m.obj).map(|e| (kind(&e.o), e.v)) else { return };
        if is_destructor(k, m.op) {
            self.destroy(ci, m.obj, k, desk, now);
            return;
        }
        let kb_client = self.kb_target.map(|t| t.0);
        let gpu = self.gpu_ready();
        let c = &mut self.clients[ci];
        match (k, m.op) {
            // ---------------------------------------------------------- wl_display / Registry
            ("display", 0) => {
                let cb = r.u();
                let serial = self.serial;
                c.conn.send(cb, 0, Args::new().u(serial));
                c.conn.send(1, 1, Args::new().u(cb));
            }
            ("display", 1) => {
                let id = r.u();
                c.objs.insert(id, Ent { o: Obj::Registry, v: 1 });
                for (name, iface, v) in globals(c.share, gpu) {
                    c.conn.send(id, 0, Args::new().u(*name).s(iface).u(*v));
                }
            }
            ("registry", 0) => {
                let name = r.u();
                let iface = r.s();
                let v = r.u();
                let id = r.u();
                match globals(c.share, gpu).find(|g| g.0 == name) {
                    Some(g) if g.1 == iface && v >= 1 && v <= g.2 => self.bind(ci, name, v, id),
                    _ => self.fail(ci, m.obj, &format!("unbekanntes Global {iface} v{v}")),
                }
            }

            // ---------------------------------------------------------- Oberflächen
            ("compositor", 0) => {
                let id = r.u();
                c.objs.insert(id, Ent { o: Obj::Surface(Box::default()), v: ver });
            }
            ("compositor", 1) => {
                let id = r.u();
                c.objs.insert(id, Ent { o: Obj::Region, v: ver });
            }
            ("subcompositor", 1) => {
                let id = r.u();
                let surface = r.u();
                let parent = r.u();
                c.objs.insert(id, Ent { o: Obj::Subsurface { surface }, v: ver });
                if let Some(s) = c.surf_mut(surface) {
                    s.role = Role::Sub;
                    s.parent = Some(parent);
                }
                if let Some(p) = c.surf_mut(parent) {
                    p.children.push(surface);
                }
            }
            ("subsurface", 1) => {
                let (x, y) = (r.i(), r.i());
                if let Some(Ent { o: Obj::Subsurface { surface }, .. }) = c.objs.get(&m.obj) {
                    let s = *surface;
                    if let Some(s) = c.surf_mut(s) {
                        s.sub_pos = (x, y);
                    }
                }
            }
            ("subsurface", 2) | ("subsurface", 3) => {
                // Über/unter Geschwister einordnen
                let sib = r.u();
                if let Some(Ent { o: Obj::Subsurface { surface }, .. }) = c.objs.get(&m.obj) {
                    let s = *surface;
                    let parent = c.surf(s).and_then(|x| x.parent);
                    if let Some(p) = parent.and_then(|p| c.surf_mut(p)) {
                        p.children.retain(|&x| x != s);
                        let at = p.children.iter().position(|&x| x == sib);
                        match (m.op, at) {
                            (2, Some(i)) => p.children.insert(i + 1, s),
                            (3, Some(i)) => p.children.insert(i, s),
                            (2, None) => p.children.push(s),
                            _ => p.children.insert(0, s),
                        }
                    }
                }
            }
            ("surface", 1) => {
                let buf = r.u();
                if let Some(s) = c.surf_mut(m.obj) {
                    s.p_buf = Some(buf);
                }
            }
            ("surface", 3) => {
                let cb = r.u();
                c.objs.insert(cb, Ent { o: Obj::Callback, v: 1 });
                if let Some(s) = c.surf_mut(m.obj) {
                    s.p_frames.push(cb);
                }
            }
            ("surface", 6) => self.commit(ci, m.obj, desk, now),
            ("surface", 8) => {
                let b = r.i();
                if let Some(s) = c.surf_mut(m.obj) {
                    s.p_bscale = Some(b.clamp(1, 8));
                }
            }

            // ---------------------------------------------------------- Skalierung
            ("viewporter", 1) => {
                let id = r.u();
                let surface = r.u();
                c.objs.insert(id, Ent { o: Obj::Viewport { surface }, v: ver });
            }
            ("viewport", op @ (1 | 2)) => {
                let Some(Ent { o: Obj::Viewport { surface }, .. }) = c.objs.get(&m.obj) else { return };
                let sf = *surface;
                if op == 1 {
                    let (x, y, w, h) = (r.fixed() as f32, r.fixed() as f32, r.fixed() as f32, r.fixed() as f32);
                    let v = if w < 0.0 { None } else { Some((x, y, w.max(1.0), h.max(1.0))) };
                    if let Some(s) = c.surf_mut(sf) {
                        s.p_src = Some(v);
                    }
                } else {
                    let (w, h) = (r.i(), r.i());
                    let v = if w <= 0 { None } else { Some((w, h.max(1))) };
                    if let Some(s) = c.surf_mut(sf) {
                        s.p_dst = Some(v);
                    }
                }
            }
            ("frac_manager", 1) => {
                let id = r.u();
                let _surface = r.u();
                c.objs.insert(id, Ent { o: Obj::Frac, v: ver });
                let frac = (self.scale * 120.0).round() as u32;
                c.conn.send(id, 0, Args::new().u(frac));
            }

            // ---------------------------------------------------------- wl_shm
            ("shm", 0) => {
                let id = r.u();
                let size = r.i().max(0) as usize;
                let Some(fd) = c.conn.take_fd() else { return self.fail(ci, m.obj, "fd fehlt") };
                match unsafe { lsys::mmap(size, pool_prot(c.share), lsys::MAP_SHARED, fd, 0) } {
                    Ok(ptr) => {
                        c.objs.insert(id, Ent { o: Obj::Pool(Rc::new(RefCell::new(Pool { fd, ptr, len: size }))), v: 1 });
                    }
                    Err(_) => {
                        lsys::close(fd);
                        self.fail(ci, m.obj, "Pool nicht lesbar");
                    }
                }
            }
            ("pool", 0) => {
                let id = r.u();
                let offset = r.i().max(0) as usize;
                let (w, h, stride, format) = (r.i(), r.i(), r.i(), r.u());
                let Some(Ent { o: Obj::Pool(p), .. }) = c.objs.get(&m.obj) else { return };
                let p = p.clone();
                let ok = w > 0 && h > 0 && stride >= w * 4 && offset + stride as usize * h as usize <= p.borrow().len && format <= 1;
                if ok {
                    c.objs.insert(id, Ent { o: Obj::Buffer(Buf { pool: p, offset, w, h, stride, opaque: format == 1 }), v: 1 });
                } else {
                    self.fail(ci, m.obj, "ungültiger Puffer");
                }
            }
            ("pool", 2) => {
                let size = r.i().max(0) as usize;
                let prot = pool_prot(c.share);
                if let Some(Ent { o: Obj::Pool(p), .. }) = c.objs.get(&m.obj) {
                    let mut p = p.borrow_mut();
                    if size > p.len {
                        if let Ok(ptr) = unsafe { lsys::mmap(size, prot, lsys::MAP_SHARED, p.fd, 0) } {
                            unsafe { lsys::munmap(p.ptr, p.len) };
                            p.ptr = ptr;
                            p.len = size;
                        }
                    }
                }
            }

            // ---------------------------------------------------------- GPU-Puffer
            ("dma_manager", 1) => {
                c.objs.insert(r.u(), Ent { o: Obj::DmaParams(Params::default()), v: ver });
            }
            ("dma_manager", 2) | ("dma_manager", 3) => {
                let id = r.u();
                c.objs.insert(id, Ent { o: Obj::DmaFeedback, v: ver });
                let Some(g) = &self.gpu else { return };
                let table = g.table();
                let Some(fd) = table_fd(&table) else { return };
                let dev = g.card.dev.to_ne_bytes();
                let all: Vec<u8> = (0..(table.len() / 16) as u16).flat_map(|i| i.to_ne_bytes()).collect();
                c.conn.send_fds(id, 1, Args::new().u(table.len() as u32), &[fd]);
                c.conn.send(id, 2, Args::new().arr(&dev));
                c.conn.send(id, 4, Args::new().arr(&dev));
                c.conn.send(id, 6, Args::new().u(0));
                c.conn.send(id, 5, Args::new().arr(&all));
                c.conn.send(id, 3, Args::new());
                c.conn.send(id, 0, Args::new());
            }
            ("dma_params", 1) => {
                let Some(fd) = c.conn.take_fd() else { return self.fail(ci, m.obj, "fd fehlt") };
                let (i, offset, stride) = (r.u() as usize, r.u(), r.u());
                let modifier = (r.u() as u64) << 32 | r.u() as u64;
                match c.objs.get_mut(&m.obj) {
                    Some(Ent { o: Obj::DmaParams(p), .. }) if i < 4 && p.planes[i].is_none() => {
                        p.planes[i] = Some((fd, offset, stride));
                        p.bad |= p.modifier.replace(modifier).is_some_and(|x| x != modifier);
                    }
                    _ => {
                        lsys::close(fd);
                        self.fail(ci, m.obj, "ungültige Ebene");
                    }
                }
            }
            // 2 mit Antwort (created/failed), 3 sofort
            ("dma_params", op @ (2 | 3)) => {
                let id = if op == 3 { r.u() } else { 0 };
                let (w, h, format, flags) = (r.i(), r.i(), r.u(), r.u());
                let cid = c.id;
                let Some(Ent { o: Obj::DmaParams(p), .. }) = c.objs.get_mut(&m.obj) else { return };
                if std::mem::replace(&mut p.used, true) {
                    return self.fail(ci, m.obj, "Puffer schon angelegt");
                }
                let known = p.modifier.filter(|m| self.gpu.as_ref().is_some_and(|g| g.modifiers.contains(m)));
                let n = p.planes.iter().take_while(|p| p.is_some()).count();
                let ok = (1..=16384).contains(&w)
                    && (1..=16384).contains(&h)
                    && flags == 0
                    && !p.bad
                    && n > 0
                    && p.planes[n..].iter().all(|p| p.is_none())
                    && p.planes[0].is_some_and(|p| p.2 >= w as u32 * 4)
                    && (format == lucent_gpu::XRGB || format == lucent_gpu::ARGB);
                let Some(modifier) = known.filter(|_| ok) else {
                    if op == 2 {
                        c.conn.send(m.obj, 1, Args::new());
                        return;
                    }
                    return self.fail(ci, m.obj, "ungültiger GPU-Puffer");
                };
                let (mut fds, mut offsets, mut strides) = (Vec::new(), [0; 4], [0; 4]);
                for (i, (fd, o, s)) in p.planes.iter_mut().map_while(|p| p.take()).enumerate() {
                    fds.push(fd);
                    (offsets[i], strides[i]) = (o, s);
                }
                let id = if op == 3 { id } else { c.alloc() };
                self.next_dma += 1;
                let d = Dma::new(self.next_dma, cid, id, (w, h), format, modifier, fds, offsets, strides);
                c.objs.insert(id, Ent { o: Obj::Dma(Rc::new(d)), v: 1 });
                if op == 2 {
                    c.conn.send(m.obj, 0, Args::new().u(id));
                }
            }

            // ---------------------------------------------------------- Zeigerform
            ("shape_manager", 1) | ("shape_manager", 2) => {
                let id = r.u();
                c.objs.insert(id, Ent { o: Obj::ShapeDevice, v: ver });
            }
            ("shape_device", 1) => {
                let _serial = r.u();
                let shape = r.u();
                let cid = c.id;
                if self.pointer_focus.map(|p| p.0) == Some(cid) && (1..=34).contains(&shape) {
                    self.pointer_shape = shape;
                }
            }
            // wl_pointer.set_cursor: ohne Bild = Zeiger ausblenden; eigene Zeigerbilder der
            // Apps zeigen wir (noch) nicht, dann bleibt der Pfeil
            ("pointer", 0) => {
                let _serial = r.u();
                let surface = r.u();
                let cid = c.id;
                if self.pointer_focus.map(|p| p.0) == Some(cid) {
                    self.pointer_shape = if surface == 0 { 0 } else { 1 };
                }
            }

            // ---------------------------------------------------------- Bildschirmübertragung
            ("cap_sources", 0) => {
                c.objs.insert(r.u(), Ent { o: Obj::CapSource, v: ver });
            }
            ("cap_manager", 0) => {
                let (id, _source, options) = (r.u(), r.u(), r.u());
                c.objs.insert(id, Ent { o: Obj::CapSession(options & 1 != 0, false), v: ver });
                c.conn.send(id, 0, Args::new().u(self.out_w as u32).u(self.out_h as u32));
                c.conn.send(id, 1, Args::new().u(1)); // XRGB8888
                c.conn.send(id, 4, Args::new());
            }
            ("cap_session", 0) => {
                c.objs.insert(r.u(), Ent { o: Obj::CapFrame(m.obj, 0), v: ver });
            }
            ("cap_frame", 1) => {
                if let Some(Ent { o: Obj::CapFrame(_, buf), .. }) = c.objs.get_mut(&m.obj) {
                    *buf = r.u();
                }
            }
            ("cap_frame", 3) => {
                let cid = c.id;
                let Some(Ent { o: Obj::CapFrame(session, buf), .. }) = c.objs.get(&m.obj) else { return };
                let (session, buf) = (*session, *buf);
                let Some(Ent { o: Obj::CapSession(cursor, seen), .. }) = c.objs.get(&session).filter(|_| self.share != Share::No) else {
                    c.conn.send(m.obj, 4, Args::new().u(2));
                    return;
                };
                self.caps.push(Cap { cid, frame: m.obj, session, buf, cursor: *cursor, wait: *seen, since: now });
            }

            ("idle_manager", 1) => {
                let (id, surface) = (r.u(), r.u());
                c.objs.insert(id, Ent { o: Obj::Inhibitor(surface), v: ver });
            }

            // ---------------------------------------------------------- Maussperre
            ("rel_manager", 1) => {
                let id = r.u();
                c.objs.insert(id, Ent { o: Obj::RelPointer, v: ver });
            }
            // 1 sperren, 2 im Fenster halten. Der gewünschte Bereich (region) wird nicht
            // beachtet, es gilt das ganze Fenster.
            ("constraints", op @ (1 | 2)) => {
                let (id, surface, _pointer, _region, lifetime) = (r.u(), r.u(), r.u(), r.u(), r.u());
                if c.objs.values().any(|e| matches!(&e.o, Obj::Constraint(h) if h.surface == surface && !h.over)) {
                    return self.fail(ci, m.obj, "Zeiger für diese Oberfläche schon festgehalten");
                }
                c.objs.insert(id, Ent { o: Obj::Constraint(Hold { surface, lock: op == 1, once: lifetime == 1, over: false, hint: None }), v: ver });
            }
            ("constraint", 1) => {
                if let Some(Ent { o: Obj::Constraint(h), .. }) = c.objs.get_mut(&m.obj) {
                    if h.lock {
                        h.hint = Some((r.fixed() as f32, r.fixed() as f32));
                    }
                }
            }

            // ---------------------------------------------------------- Eingabe
            ("seat", 0) => {
                let id = r.u();
                c.objs.insert(id, Ent { o: Obj::Pointer, v: ver });
            }
            ("seat", 1) => {
                let id = r.u();
                c.objs.insert(id, Ent { o: Obj::Keyboard, v: ver });
                if let Some((fd, size)) = xkb::keymap_fd(self.layout) {
                    c.conn.send_fds(id, 0, Args::new().u(1).u(size), &[fd]);
                }
                if ver >= 4 {
                    c.conn.send(id, 5, Args::new().i(self.repeat.0).i(self.repeat.1));
                }
                // Hat dieser Client gerade den Fokus? Dann sofort melden.
                if let Some((tc, ts)) = self.kb_target {
                    if tc == c.id {
                        self.serial = self.serial.wrapping_add(1);
                        let s = self.serial;
                        c.conn.send(id, 1, Args::new().u(s).u(ts).arr(&[]));
                        c.conn.send(id, 4, Args::new().u(s).u(self.depressed).u(0).u(self.locked).u(0));
                    }
                }
            }
            ("seat", 2) => {
                let id = r.u();
                c.objs.insert(id, Ent { o: Obj::Touch, v: ver });
            }

            // ---------------------------------------------------------- xdg-shell
            ("wm_base", 1) => {
                let id = r.u();
                c.objs.insert(id, Ent { o: Obj::Positioner(Pos::default()), v: ver });
            }
            ("wm_base", 2) => {
                let id = r.u();
                let surf = r.u();
                c.objs.insert(id, Ent { o: Obj::XdgSurface { surface: surf }, v: ver });
                if let Some(s) = c.surf_mut(surf) {
                    s.xdg = Some(id);
                }
            }
            ("positioner", op) => {
                if let Some(Ent { o: Obj::Positioner(p), .. }) = c.objs.get_mut(&m.obj) {
                    match op {
                        1 => {
                            p.w = r.i();
                            p.h = r.i();
                        }
                        2 => p.ar = Rect::new(r.i(), r.i(), r.i(), r.i()),
                        3 => p.anchor = r.u(),
                        4 => p.gravity = r.u(),
                        5 => p.adjust = r.u(),
                        6 => {
                            p.ox = r.i();
                            p.oy = r.i();
                        }
                        _ => {}
                    }
                }
            }
            ("xdg_surface", 1) => {
                let id = r.u();
                let Some(Ent { o: Obj::XdgSurface { surface }, .. }) = c.objs.get(&m.obj) else { return };
                let surface = *surface;
                c.objs.insert(id, Ent { o: Obj::Toplevel { surface }, v: ver });
                if let Some(s) = c.surf_mut(surface) {
                    s.role = Role::Toplevel(Top { tl: id, title: String::new(), app_id: String::new(), deco: None, deco_mode: 1, size: (0, 0), tile: Tile::Free, want_max: false, want_full: false });
                }
            }
            ("xdg_surface", 2) => {
                let id = r.u();
                let parent_xdg = r.u();
                let positioner = r.u();
                let Some(Ent { o: Obj::XdgSurface { surface }, .. }) = c.objs.get(&m.obj) else { return };
                let surface = *surface;
                let parent = match c.objs.get(&parent_xdg) {
                    Some(Ent { o: Obj::XdgSurface { surface }, .. }) => *surface,
                    _ => return self.fail(ci, m.obj, "Popup ohne Elternfenster"),
                };
                let pos = match c.objs.get(&positioner) {
                    Some(Ent { o: Obj::Positioner(p), .. }) => p.clone(),
                    _ => Pos::default(),
                };
                c.objs.insert(id, Ent { o: Obj::Popup { surface }, v: ver });
                if let Some(s) = c.surf_mut(surface) {
                    s.role = Role::Popup(Pop { popup: id, parent, pos, rel: Rect::default(), grab: false });
                }
            }
            ("xdg_surface", 3) => {
                let g = Rect::new(r.i(), r.i(), r.i(), r.i());
                if let Some(Ent { o: Obj::XdgSurface { surface }, .. }) = c.objs.get(&m.obj) {
                    let s = *surface;
                    if let Some(s) = c.surf_mut(s) {
                        s.p_geo = Some(g);
                    }
                }
            }
            ("toplevel", op) => self.toplevel_request(ci, m.obj, op, &mut r, desk),
            ("popup", 1) => {
                // grab: Menü bekommt die Tastatur
                let surface = match c.objs.get(&m.obj) {
                    Some(Ent { o: Obj::Popup { surface }, .. }) => *surface,
                    _ => return,
                };
                if let Some(Surf { role: Role::Popup(p), .. }) = c.surf_mut(surface) {
                    p.grab = true;
                }
                self.sync_keyboard();
            }
            ("popup", 2) => {
                let positioner = r.u();
                let token = r.u();
                let surface = match c.objs.get(&m.obj) {
                    Some(Ent { o: Obj::Popup { surface }, .. }) => *surface,
                    _ => return,
                };
                let pos = match c.objs.get(&positioner) {
                    Some(Ent { o: Obj::Positioner(p), .. }) => p.clone(),
                    _ => return,
                };
                if let Some(Surf { role: Role::Popup(p), .. }) = c.surf_mut(surface) {
                    p.pos = pos;
                }
                c.conn.send(m.obj, 2, Args::new().u(token));
                self.configure_popup(ci, surface, desk);
            }

            // ---------------------------------------------------------- Zwischenablage
            ("data_manager", 0) => {
                let id = r.u();
                c.objs.insert(id, Ent { o: Obj::DataSource { mimes: Vec::new(), actions: 0 }, v: ver });
            }
            ("data_manager", 1) => {
                let id = r.u();
                c.objs.insert(id, Ent { o: Obj::DataDevice, v: ver });
                if kb_client == Some(c.id) {
                    self.offer_selection(ci);
                }
            }
            ("data_source", 0) => {
                let mime = r.s();
                if let Some(Ent { o: Obj::DataSource { mimes, .. }, .. }) = c.objs.get_mut(&m.obj) {
                    mimes.push(mime);
                }
            }
            ("data_source", 2) => {
                if let Some(Ent { o: Obj::DataSource { actions, .. }, .. }) = c.objs.get_mut(&m.obj) {
                    *actions = r.u();
                }
            }
            ("data_device", 0) => {
                // Ziehen starten: Quelle merken, statt sie sofort abzubrechen
                let source = r.u();
                let _origin = r.u();
                let _icon = r.u();
                let _serial = r.u();
                if source != 0 {
                    let src = (c.id, source);
                    // Taste schon wieder losgelassen: sonst klebte das Ziehen am Zeiger
                    if !self.pressed || self.drag.is_some() {
                        return self.source_send(src, 2, Args::new());
                    }
                    self.drag = Some(Drag { source: src, target: None, accepted: false, action: 0 });
                    // Ab jetzt bekommt niemand mehr Zeigerereignisse, nur noch Ziehen
                    self.pointer_enter(None);
                }
            }
            ("data_device", 1) => {
                let src = r.u();
                let new = if src == 0 { None } else { Some((c.id, src)) };
                if let Some((oc, os)) = self.selection {
                    if Some((oc, os)) != new {
                        if let Some(oi) = self.ci(oc) {
                            self.clients[oi].conn.send(os, 2, Args::new());
                        }
                    }
                }
                self.selection = new;
                self.own = None;
                self.backup = None;
                self.capture();
                if let Some(ti) = kb_client.and_then(|t| self.ci(t)) {
                    self.offer_selection(ti);
                }
            }
            // Ziel nimmt den Typ (leer = keinen)
            ("data_offer", 0) => {
                let _serial = r.u();
                let mime = r.s();
                let at = (c.id, m.obj);
                if let Some(d) = self.drag.as_mut().filter(|d| d.target.is_some_and(|t| (t.0, t.2) == at)) {
                    d.accepted = !mime.is_empty();
                    let src = d.source;
                    self.source_send(src, 0, if mime.is_empty() { Args::new().u(0) } else { Args::new().s(&mime) });
                }
            }
            ("data_offer", 3) => {
                let at = (c.id, m.obj);
                if let Some(i) = self.dropped.iter().position(|d| (d.1, d.2) == at) {
                    let (src, _, _) = self.dropped.remove(i);
                    self.source_send(src, 4, Args::new());
                }
            }
            ("data_offer", 4) => {
                let (can, best) = (r.u(), r.u());
                let at = (c.id, m.obj);
                let Some(src) = self.drag.as_ref().filter(|d| d.target.is_some_and(|t| (t.0, t.2) == at)).map(|d| d.source) else { return };
                let both = can & self.source_actions(src);
                let action = if both & best != 0 { best } else { both & both.wrapping_neg() };
                if self.drag.as_ref().is_some_and(|d| d.action != action) {
                    self.clients[ci].conn.send(m.obj, 2, Args::new().u(action));
                    self.source_send(src, 5, Args::new().u(action));
                    if let Some(d) = &mut self.drag {
                        d.action = action;
                    }
                }
            }
            ("data_offer", 1) => {
                let mime = r.s();
                let Some(fd) = c.conn.take_fd() else { return self.fail(ci, m.obj, "fd fehlt") };
                let src = match c.objs.get(&m.obj) {
                    Some(Ent { o: Obj::DataOffer { src }, .. }) => *src,
                    _ => None,
                };
                if src == Some(OWN) {
                    match &self.own {
                        Some((data, _)) => write_clip(fd, data.clone()),
                        None => lsys::close(fd),
                    }
                    return;
                }
                match src.and_then(|(sc, ss)| self.ci(sc).map(|i| (i, ss))) {
                    Some((si, ss)) if self.clients[si].objs.contains_key(&ss) => self.clients[si].conn.send_fds(ss, 1, Args::new().s(&mime), &[fd]),
                    _ => lsys::close(fd),
                }
            }

            // ---------------------------------------------------------- Dekoration
            ("deco_manager", 1) => {
                let id = r.u();
                let tl = r.u();
                let surface = match c.objs.get(&tl) {
                    Some(Ent { o: Obj::Toplevel { surface }, .. }) => *surface,
                    _ => return,
                };
                c.objs.insert(id, Ent { o: Obj::Deco { surface }, v: ver });
                if let Some(Surf { role: Role::Toplevel(t), .. }) = c.surf_mut(surface) {
                    t.deco = Some(id);
                    t.deco_mode = 2;
                }
            }
            ("deco", 1) | ("deco", 2) => {
                // Einheitliche VitreOS-Titelzeile für alle Apps: Der Server dekoriert immer
                // selbst. Der Wunsch der App (z. B. GTK/Qt mit eigener Leiste) wird übergangen,
                // damit es keine zwei Titelleisten und keine fremden Schließknöpfe gibt.
                let mode = 2u32;
                let surface = match c.objs.get(&m.obj) {
                    Some(Ent { o: Obj::Deco { surface }, .. }) => *surface,
                    _ => return,
                };
                let mut send = None;
                if let Some(s) = c.surf_mut(surface) {
                    if let Role::Toplevel(t) = &mut s.role {
                        t.deco_mode = mode;
                    }
                    if s.configured {
                        send = s.xdg;
                    }
                }
                if let Some(xdg) = send {
                    c.conn.send(m.obj, 0, Args::new().u(mode));
                    self.serial = self.serial.wrapping_add(1);
                    let s = self.serial;
                    c.conn.send(xdg, 0, Args::new().u(s));
                }
            }
            // Alles andere (Schaden, Regionen, Skalierung, pong, ack_configure, Mauszeiger …)
            // braucht keine Antwort: der Server kopiert ohnehin jedes Bild ganz.
            _ => {}
        }
    }

    fn toplevel_request(&mut self, ci: usize, obj: u32, op: u16, r: &mut lucent_wayland::wire::Reader, desk: &mut Desktop) {
        let c = &mut self.clients[ci];
        let surface = match c.objs.get(&obj) {
            Some(Ent { o: Obj::Toplevel { surface }, .. }) => *surface,
            _ => return,
        };
        let window = c.surf(surface).and_then(|s| s.window);
        match op {
            2 | 3 => {
                let text = r.s();
                if let Some(Surf { role: Role::Toplevel(t), .. }) = c.surf_mut(surface) {
                    if op == 2 {
                        t.title = text.clone();
                        if let Some(w) = window {
                            desk.set_title(w, &text);
                        }
                    } else {
                        t.app_id = text;
                    }
                }
            }
            5 => {
                if let Some(w) = window {
                    desk.begin_move(w);
                }
            }
            6 => {
                let _seat = r.u();
                let _serial = r.u();
                let e = r.u();
                // xdg: oben 1, unten 2, links 4, rechts 8 → Desktop: links 1, rechts 2, oben 4, unten 8
                let edges = (if e & 4 != 0 { 1 } else { 0 }) | (if e & 8 != 0 { 2 } else { 0 }) | (if e & 1 != 0 { 4 } else { 0 }) | (if e & 2 != 0 { 8 } else { 0 });
                if let Some(w) = window {
                    desk.begin_resize(w, edges);
                }
            }
            // 9/10: maximieren an/aus, 11/12: Vollbild an/aus
            9..=12 => {
                let on = op == 9 || op == 11;
                match window {
                    Some(w) if op <= 10 => desk.set_max(w, on),
                    Some(w) => desk.set_full(w, on),
                    None => {
                        if let Some(Surf { role: Role::Toplevel(t), .. }) = c.surf_mut(surface) {
                            if op <= 10 {
                                t.want_max = on;
                            } else {
                                t.want_full = on;
                            }
                        }
                    }
                }
            }
            13 => {
                if let Some(w) = window {
                    desk.minimize(w, desk.now_hint());
                }
            }
            _ => {} // set_parent, Fenstermenü, Größengrenzen
        }
    }

    /// Spielt gerade ein sichtbares Fenster etwas ab, bei dem der Bildschirm nicht ausgehen soll?
    pub fn awake(&self, desk: &Desktop) -> bool {
        self.clients.iter().enumerate().any(|(ci, c)| {
            c.objs.values().any(|e| {
                let Obj::Inhibitor(s) = e.o else { return false };
                c.surf(self.root_of(ci, s)).and_then(|s| s.window).is_some_and(|w| desk.in_view(w))
            })
        })
    }

    fn bind(&mut self, ci: usize, name: u32, v: u32, id: u32) {
        let (w, h, mhz) = (self.out_w, self.out_h, self.refresh_mhz);
        let scale_int = self.scale.ceil() as i32;
        let c = &mut self.clients[ci];
        let o = match name {
            1 => Obj::Compositor,
            2 => Obj::Subcompositor,
            3 => {
                c.conn.send(id, 0, Args::new().u(0));
                c.conn.send(id, 0, Args::new().u(1));
                Obj::Shm
            }
            4 => {
                c.conn.send(id, 0, Args::new().u(3)); // Zeiger + Tastatur
                if v >= 2 {
                    c.conn.send(id, 1, Args::new().s("seat0"));
                }
                Obj::Seat
            }
            5 => {
                c.conn.send(id, 0, Args::new().i(0).i(0).i(0).i(0).i(0).s("VitreOS").s("Bildschirm").i(0));
                c.conn.send(id, 1, Args::new().u(3).i(w).i(h).i(mhz));
                if v >= 2 {
                    c.conn.send(id, 3, Args::new().i(scale_int));
                }
                if v >= 4 {
                    c.conn.send(id, 4, Args::new().s("LUCENT-1"));
                    c.conn.send(id, 5, Args::new().s("VitreOS Bildschirm"));
                }
                if v >= 2 {
                    c.conn.send(id, 2, Args::new());
                }
                Obj::Output
            }
            6 => Obj::WmBase,
            7 => Obj::DataManager,
            8 => Obj::DecoManager,
            9 => Obj::Viewporter,
            10 => Obj::FracManager,
            11 => Obj::ShapeManager,
            12 => Obj::RelManager,
            13 => Obj::Constraints,
            17 => Obj::IdleManager,
            14 => Obj::CapSources,
            15 => Obj::CapManager,
            16 => {
                // Vor Version 4 gibt es keine Rückmeldung zur Karte, nur eine Liste
                if v < 4 {
                    for f in [lucent_gpu::XRGB, lucent_gpu::ARGB] {
                        c.conn.send(id, 0, Args::new().u(f));
                        for m in self.gpu.iter().flat_map(|g| &g.modifiers).filter(|_| v == 3) {
                            c.conn.send(id, 1, Args::new().u(f).u((m >> 32) as u32).u(*m as u32));
                        }
                    }
                }
                Obj::DmaManager
            }
            _ => return,
        };
        c.objs.insert(id, Ent { o, v });
    }

    // ------------------------------------------------------------------ Zerstören

    fn destroy(&mut self, ci: usize, id: u32, k: &str, desk: &mut Desktop, now: u64) {
        match k {
            "surface" => {
                let c = &mut self.clients[ci];
                let (win, parent) = c.surf(id).map(|s| (s.window, s.parent)).unwrap_or((None, None));
                if let Some(p) = parent.and_then(|p| c.surf_mut(p)) {
                    p.children.retain(|&x| x != id);
                }
                let cid = c.id;
                if let Some(w) = win {
                    self.unmap_window(w, desk, now);
                }
                self.popups.retain(|&p| p != (cid, id));
                // Die Nummer kann eine neue Oberfläche bekommen: alte Sperren gelten nicht weiter
                for e in self.clients[ci].objs.values_mut() {
                    if let Obj::Constraint(h) = &mut e.o {
                        h.over |= h.surface == id;
                    }
                }
                if self.pointer_focus == Some((cid, id)) {
                    self.pointer_focus = None;
                }
                if self.kb_target == Some((cid, id)) {
                    self.kb_target = None;
                }
                self.delete(ci, id);
                self.sync_keyboard();
                return;
            }
            "subsurface" => {
                let c = &mut self.clients[ci];
                if let Some(Ent { o: Obj::Subsurface { surface }, .. }) = c.objs.get(&id) {
                    let s = *surface;
                    let parent = c.surf(s).and_then(|x| x.parent);
                    if let Some(p) = parent.and_then(|p| c.surf_mut(p)) {
                        p.children.retain(|&x| x != s);
                    }
                    if let Some(sf) = c.surf_mut(s) {
                        sf.parent = None;
                        sf.role = Role::None;
                    }
                    if let Some(root) = parent {
                        let root = self.root_of(ci, root);
                        self.update_window(ci, root, desk, now);
                    }
                }
            }
            "toplevel" | "popup" => {
                let c = &mut self.clients[ci];
                let surface = match c.objs.get(&id) {
                    Some(Ent { o: Obj::Toplevel { surface }, .. }) | Some(Ent { o: Obj::Popup { surface }, .. }) => *surface,
                    _ => 0,
                };
                let cid = c.id;
                let mut gone = None;
                if let Some(s) = c.surf_mut(surface) {
                    gone = s.window.take();
                    s.role = Role::None;
                    s.configured = false;
                }
                self.popups.retain(|&p| p != (cid, surface));
                if let Some(w) = gone {
                    self.unmap_window(w, desk, now);
                }
                self.sync_keyboard();
            }
            // Angebot weggeworfen: Alte Apps (vor Version 3) melden so, dass sie fertig sind
            "data_offer" => {
                let c = &self.clients[ci];
                let (cid, v) = (c.id, c.objs.get(&id).map_or(3, |e| e.v));
                if let Some(i) = self.dropped.iter().position(|d| (d.1, d.2) == (cid, id)) {
                    let (src, _, _) = self.dropped.remove(i);
                    self.source_send(src, if v < 3 { 4 } else { 2 }, Args::new());
                }
            }
            "data_source" => {
                let cid = self.clients[ci].id;
                self.dropped.retain(|d| d.0 != (cid, id));
                if self.drag.as_ref().is_some_and(|d| d.source == (cid, id)) {
                    self.drag_motion(None);
                    self.drag = None;
                }
                if self.selection == Some((cid, id)) {
                    self.selection = None;
                    self.own = self.backup.take();
                    if let Some(ti) = self.kb_target.and_then(|t| self.ci(t.0)) {
                        self.offer_selection(ti);
                    }
                }
            }
            "cap_frame" | "cap_session" => {
                let cid = self.clients[ci].id;
                self.caps.retain(|x| x.cid != cid || (x.frame != id && x.session != id));
            }
            "constraint" => {
                let c = &self.clients[ci];
                if let Some((_, _, win, _)) = self.hold.filter(|h| (h.0, h.1) == (c.id, id)) {
                    self.hold = None;
                    if let Some(Ent { o: Obj::Constraint(Hold { surface, hint: Some((x, y)), .. }), .. }) = c.objs.get(&id) {
                        let g = c.surf(*surface).and_then(|s| s.geo).unwrap_or_default();
                        if let Some(b) = desk.body_of(win) {
                            let (x, y) = (b.x as f32 + (x - g.x as f32) * self.scale, b.y as f32 + (y - g.y as f32) * self.scale);
                            self.warp = Some(inside(b, x, y));
                        }
                    }
                }
            }
            "viewport" => {
                let c = &mut self.clients[ci];
                if let Some(Ent { o: Obj::Viewport { surface }, .. }) = c.objs.get(&id) {
                    let sf = *surface;
                    if let Some(s) = c.surf_mut(sf) {
                        s.p_src = Some(None);
                        s.p_dst = Some(None);
                    }
                }
            }
            "deco" => {
                let c = &mut self.clients[ci];
                if let Some(Ent { o: Obj::Deco { surface }, .. }) = c.objs.get(&id) {
                    let s = *surface;
                    if let Some(Surf { role: Role::Toplevel(t), .. }) = c.surf_mut(s) {
                        t.deco = None;
                    }
                }
            }
            _ => {}
        }
        self.delete(ci, id);
    }

    fn unmap_window(&mut self, w: u32, desk: &mut Desktop, now: u64) {
        self.windows.remove(&w);
        desk.remove_window(w, now);
        if self.keyboard_focus == Some(w) {
            self.keyboard_focus = None;
            let next = desk.focused();
            self.set_keyboard_focus(next);
        }
    }

    // ------------------------------------------------------------------ Commit und Darstellung

    fn root_of(&self, ci: usize, mut sid: u32) -> u32 {
        let c = &self.clients[ci];
        for _ in 0..32 {
            match c.surf(sid).and_then(|s| s.parent) {
                Some(p) => sid = p,
                None => break,
            }
        }
        sid
    }

    fn commit(&mut self, ci: usize, sid: u32, desk: &mut Desktop, now: u64) {
        if self.x.cid == Some(self.clients[ci].id) {
            if std::env::var_os("LUCENT_XDEBUG").is_some() {
                let st = self.clients[ci].surf(sid).map(|s| (matches!(s.role, Role::X11(_)), s.p_buf.is_some()));
                eprintln!("xwm: Xwayland-Oberfläche {sid} commit (X11-Rolle, Puffer) = {st:?}");
            }
            if let Some(xid) = self.x.pending.remove(&sid) {
                if let Some(s) = self.clients[ci].surf_mut(sid) {
                    if matches!(s.role, Role::None) {
                        s.role = Role::X11(xid);
                    }
                }
            }
        }
        let c = &mut self.clients[ci];
        let Some(s) = c.surf_mut(sid) else { return };
        let pending = s.p_buf.take();
        let mut frames = std::mem::take(&mut s.p_frames);
        s.frames.append(&mut frames);
        if let Some(g) = s.p_geo.take() {
            s.geo = Some(g);
        }
        if let Some(b) = s.p_bscale.take() {
            s.bscale = b;
        }
        if let Some(v) = s.p_src.take() {
            s.src = v;
        }
        if let Some(v) = s.p_dst.take() {
            s.dst = v;
        }
        let mut old = None;
        if let Some(buf_id) = pending {
            let dma = match c.objs.get(&buf_id) {
                Some(Ent { o: Obj::Dma(d), .. }) => Some(d.hold(&self.released)),
                _ => None,
            };
            let on_gpu = dma.is_some();
            if let Some(s) = c.surf_mut(sid) {
                s.want = on_gpu;
                s.dma = dma;
            }
            if on_gpu {
                return self.commit_gpu(ci, sid, desk, now);
            }
            let img = if buf_id == 0 {
                None
            } else {
                let im = match c.objs.get(&buf_id) {
                    Some(Ent { o: Obj::Buffer(b), .. }) => copy_buffer(b, self.spare.take()),
                    _ => None,
                };
                c.conn.send(buf_id, 0, Args::new()); // sofort zurückgeben
                im
            };
            if let Some(s) = c.surf_mut(sid) {
                old = std::mem::replace(&mut s.img, img.map(Rc::new));
            }
        }

        // Erster Commit einer xdg-Oberfläche: Konfiguration schicken
        let needs_config = c.surf(sid).map(|s| s.xdg.is_some() && !s.configured && matches!(s.role, Role::Toplevel(_) | Role::Popup(_))).unwrap_or(false);
        if needs_config {
            let popup = matches!(c.surf(sid).map(|s| &s.role), Some(Role::Popup(_)));
            if let Some(s) = c.surf_mut(sid) {
                s.configured = true;
            }
            if popup {
                self.configure_popup(ci, sid, desk);
            } else {
                self.initial_toplevel(ci, sid, desk);
            }
            return;
        }
        let root = self.root_of(ci, sid);
        // Ohne neues Bild bleibt ein direkt gezeigtes Vollbild, wie es ist
        if pending.is_none() && root == sid && self.clients[ci].surf(sid).and_then(|s| s.window).is_some_and(|w| desk.scanned(w)) {
            return;
        }
        self.update_window(ci, root, desk, now);
        // Speicher des alten Bildes fürs nächste wiederverwenden (bei Spielen jedes Bild)
        if let Some(im) = old.and_then(|o| Rc::try_unwrap(o).ok()) {
            self.spare = Some(im);
        }
    }

    // ------------------------------------------------------------------ GPU-Puffer

    /// GPU-Puffer anbieten, sobald das Hilfsprogramm `cmd` läuft
    pub fn start_gpu(&mut self, cmd: Vec<String>, card: gpu::Card) {
        let g = Gpu::start(cmd, card);
        gpu_marker(g.state);
        self.gpu = Some(g);
    }

    fn gpu_ready(&self) -> bool {
        self.gpu.as_ref().is_some_and(|g| g.state == gpu::State::Ready)
    }

    pub fn gpu_starting(&self) -> bool {
        self.gpu.as_ref().is_some_and(|g| g.state == gpu::State::Starting)
    }

    /// Wird gerade auf das Hilfsprogramm gewartet? Dann regelmäßig nachsehen.
    pub fn gpu_busy(&self) -> bool {
        self.gpu.as_ref().is_some_and(|g| g.state == gpu::State::Starting || !g.jobs.is_empty())
    }

    pub fn sharing(&self) -> bool {
        self.share == Share::Yes
    }

    /// Neues Bild im Grafikspeicher: direkt zeigen, wenn es allein zu sehen ist, sonst zurücklesen
    fn commit_gpu(&mut self, ci: usize, sid: u32, desk: &mut Desktop, now: u64) {
        let c = &self.clients[ci];
        let Some(s) = c.surf(sid) else { return };
        if let (Some(w), Some(u), true) = (s.window, &s.dma, self.scan) {
            let plain = s.parent.is_none() && s.src.is_none() && !s.children.iter().any(|&ch| c.surf(ch).is_some_and(|x| x.img.is_some()));
            let logical = (self.lg(u.dma.w), self.lg(u.dma.h));
            let whole = s.dst.is_none_or(|d| d == logical) && s.geo.is_none_or(|g| g == Rect::new(0, 0, logical.0, logical.1));
            if plain && whole && desk.takes_scan(w, u, now) {
                desk.set_scan(w, u.clone());
                if let Some(s) = self.clients[ci].surf_mut(sid) {
                    s.want = false;
                }
                return;
            }
        }
        self.read_back(ci, sid);
    }

    /// Rücklesen anstoßen, falls gewünscht und nicht schon unterwegs
    fn read_back(&mut self, ci: usize, sid: u32) {
        let Some(g) = &mut self.gpu else { return };
        let c = &mut self.clients[ci];
        let cid = c.id;
        let Some(s) = c.surf_mut(sid).filter(|s| s.want && s.reading.is_none()) else { return };
        if let Some(seq) = s.dma.as_ref().and_then(|u| g.read(cid, sid, u)) {
            s.reading = Some(seq);
            s.want = false;
        }
    }

    /// Antworten des Hilfsprogramms
    fn gpu_events(&mut self, desk: &mut Desktop, now: u64) {
        let Some(g) = &mut self.gpu else { return };
        let before = g.state;
        let (done, mut fresh) = g.answers();
        fresh |= g.check();
        let state = g.state;
        if state != before {
            gpu_marker(state);
            if state == gpu::State::Ready {
                eprintln!("lucent-shell: GPU-Puffer bereit ({}, {} Kachelarten)", g.card.node, g.modifiers.len());
                for c in &mut self.clients {
                    for (id, _) in c.ids(|o| matches!(o, Obj::Registry)) {
                        c.conn.send(id, 0, Args::new().u(GPU_GLOBAL.0).s(GPU_GLOBAL.1).u(GPU_GLOBAL.2));
                    }
                }
            }
        }
        for (job, ok) in done {
            self.gpu_done(job, ok, desk, now);
        }
        // Liegengebliebenes: neues Bild während des Lesens oder Hilfsprogramm neu gestartet
        for ci in 0..self.clients.len() {
            for (sid, _) in self.clients[ci].ids(|o| matches!(o, Obj::Surface(s) if s.dma.is_some() && (s.want || s.reading.is_some()))) {
                if let Some(s) = self.clients[ci].surf_mut(sid).filter(|s| fresh && s.reading.is_some()) {
                    s.reading = None;
                    s.want = true;
                }
                self.read_back(ci, sid);
            }
        }
    }

    fn gpu_done(&mut self, job: gpu::Job, ok: bool, desk: &mut Desktop, now: u64) {
        let Some(ci) = self.ci(job.cid) else { return };
        let Some(s) = self.clients[ci].surf_mut(job.sid).filter(|s| s.reading == Some(job.seq)) else { return };
        s.reading = None;
        // Inzwischen gemeinsamer Speicher oder kein Bild mehr
        let Some(cur) = &s.dma else { return };
        let newest = Rc::ptr_eq(cur, &job.buf);
        let (window, first) = (s.window, s.img.is_none());
        // Wird längst direkt gezeigt: Das gelesene Bild ist überholt
        if !newest && window.is_some_and(|w| desk.scanned(w)) {
            return;
        }
        let d = &job.buf.dma;
        let img = if ok {
            copy_rows(job.slot.ptr, d.w, d.h, d.w * 4, d.format == lucent_gpu::XRGB, self.spare.take())
        } else {
            eprintln!("lucent-shell: GPU-Puffer {}x{} (Kachelart {:#x}) nicht lesbar", d.w, d.h, d.modifier);
            if !first {
                if let Some(w) = window {
                    desk.clear_scan(w);
                }
                return;
            }
            // Das Fenster soll trotzdem erscheinen
            let mut i = Image::new(d.w, d.h);
            i.px.fill(0xff00_0000);
            i
        };
        let old = s.img.replace(Rc::new(img));
        if let Some(g) = &mut self.gpu {
            g.give_back(job.slot);
        }
        if let Some(w) = window {
            desk.clear_scan(w);
        }
        let root = self.root_of(ci, job.sid);
        self.update_window(ci, root, desk, now);
        if let Some(im) = old.and_then(|o| Rc::try_unwrap(o).ok()) {
            self.spare = Some(im);
        }
    }

    /// Ein direkt gezeigtes Bild wird jetzt im Arbeitsspeicher gebraucht (Menü davor, Foto,
    /// Übertragung …). Gibt true zurück, solange es fehlt; dann das alte Bild stehen lassen.
    pub fn waits_for_image(&mut self, desk: &mut Desktop, now: u64) -> bool {
        let Some(w) = desk.stale_scan(now) else {
            self.held = None;
            return false;
        };
        let since = *self.held.get_or_insert(now);
        let at = self.windows.get(&w).copied().and_then(|(cid, sid)| Some((self.ci(cid)?, sid)));
        match at {
            Some((ci, sid)) if now < since + 250 && self.gpu_ready() => {
                if let Some(s) = self.clients[ci].surf_mut(sid) {
                    s.want |= s.reading.is_none();
                }
                self.read_back(ci, sid);
                true
            }
            _ => {
                desk.clear_scan(w);
                self.held = None;
                false
            }
        }
    }

    fn initial_toplevel(&mut self, ci: usize, sid: u32, desk: &Desktop) {
        let serial = self.next_serial();
        let wa = desk.work_area();
        let (bw, bh) = (self.lg(wa.w), self.lg(wa.h));
        let (sw, sh) = (self.lg(self.out_w), self.lg(self.out_h));
        let c = &mut self.clients[ci];
        let Some(s) = c.surf(sid) else { return };
        let Role::Toplevel(t) = &s.role else { return };
        let (tl, deco, mode, xdg, full) = (t.tl, t.deco, t.deco_mode, s.xdg.unwrap_or(0), t.want_full);
        let v = c.objs.get(&tl).map(|e| e.v).unwrap_or(1);
        if v >= 4 {
            c.conn.send(tl, 2, Args::new().i(bw).i(bh));
        }
        if v >= 5 {
            c.conn.send(tl, 3, Args::new().arr(&2u32.to_ne_bytes()));
        }
        if full {
            // Gleich im Vollbild starten: aktiviert (4) + Vollbild (2)
            let st: Vec<u8> = [4u32, 2].iter().flat_map(|s| s.to_ne_bytes()).collect();
            c.conn.send(tl, 0, Args::new().i(sw).i(sh).arr(&st));
        } else {
            c.conn.send(tl, 0, Args::new().i(0).i(0).arr(&4u32.to_ne_bytes()));
        }
        if let Some(d) = deco {
            c.conn.send(d, 0, Args::new().u(mode));
        }
        c.conn.send(xdg, 0, Args::new().u(serial));
    }

    /// Popup positionieren (innerhalb des Bildschirms) und konfigurieren.
    fn configure_popup(&mut self, ci: usize, sid: u32, desk: &mut Desktop) {
        let serial = self.next_serial();
        let (ow, oh) = (self.lg(self.out_w), self.lg(self.out_h));
        let scale = self.scale;
        let origin_ph = {
            let c = &self.clients[ci];
            let parent = match c.surf(sid).map(|s| &s.role) {
                Some(Role::Popup(p)) => p.parent,
                _ => return,
            };
            c.surf(parent).and_then(|p| p.window).and_then(|w| desk.body_of(w)).map(|b| (b.x, b.y)).unwrap_or((0, 0))
        };
        let origin = ((origin_ph.0 as f32 / scale).round() as i32, (origin_ph.1 as f32 / scale).round() as i32);
        let c = &mut self.clients[ci];
        let Some(s) = c.surf_mut(sid) else { return };
        let xdg = s.xdg.unwrap_or(0);
        let window = s.window;
        let Role::Popup(p) = &mut s.role else { return };
        let fits = |r: Rect| (r.x + origin.0 >= 0 && r.right() + origin.0 <= ow, r.y + origin.1 >= 0 && r.bottom() + origin.1 <= oh);
        let mut rel = p.pos.place(false, false);
        let (fx, fy) = fits(rel);
        // Umklappen (8 = flip_y, 4 = flip_x), wenn es dann passt
        if !fy && p.pos.adjust & 8 != 0 {
            let alt = p.pos.place(false, true);
            if fits(alt).1 {
                rel.y = alt.y;
            }
        }
        if !fx && p.pos.adjust & 4 != 0 {
            let alt = p.pos.place(true, false);
            if fits(alt).0 {
                rel.x = alt.x;
            }
        }
        // Verschieben (1 = slide_x, 2 = slide_y)
        if p.pos.adjust & 1 != 0 {
            rel.x = rel.x.min(ow - origin.0 - rel.w).max(-origin.0);
        }
        if p.pos.adjust & 2 != 0 {
            rel.y = rel.y.min(oh - origin.1 - rel.h).max(-origin.1);
        }
        p.rel = rel;
        let popup = p.popup;
        c.conn.send(popup, 0, Args::new().i(rel.x).i(rel.y).i(rel.w).i(rel.h));
        c.conn.send(xdg, 0, Args::new().u(serial));
        if let Some(w) = window {
            desk.move_popup(w, origin_ph.0 + (rel.x as f32 * scale).round() as i32, origin_ph.1 + (rel.y as f32 * scale).round() as i32);
        }
    }

    /// Bild eines Fensters (samt Unterflächen) zusammensetzen und an den Desktop geben.
    fn update_window(&mut self, ci: usize, root: u32, desk: &mut Desktop, now: u64) {
        let cid = self.clients[ci].id;
        let composed = compose(&self.clients[ci], root, self.scale);
        if let Some(w) = self.clients[ci].surf(root).and_then(|s| s.window).filter(|_| composed.is_some()) {
            self.answered(w);
        }
        let scale = self.scale;
        let c = &mut self.clients[ci];
        // Direkt gezeigt: erst das Bild holen, dann zusammensetzen (gpu_done kommt wieder her)
        if let Some(s) = c.surf_mut(root).filter(|s| s.dma.is_some() && s.window.is_some_and(|w| desk.scanned(w))) {
            s.want |= s.reading.is_none();
            return self.read_back(ci, root);
        }
        let Some(s) = c.surf(root) else { return };
        let window = s.window;
        match (&s.role, composed) {
            (Role::X11(xid), Some(img)) => {
                let xid = *xid;
                match window {
                    Some(w) => desk.set_content(w, img),
                    None => self.x_show(ci, root, xid, img, desk, now),
                }
            }
            (Role::Toplevel(_), None) | (Role::Popup(_), None) | (Role::X11(_), None) => {
                if let Some(w) = window {
                    if let Some(s) = c.surf_mut(root) {
                        s.window = None;
                        s.configured = false;
                    }
                    self.popups.retain(|&p| p != (cid, root));
                    self.unmap_window(w, desk, now);
                    self.sync_keyboard();
                }
            }
            (Role::Toplevel(t), Some(img)) => match window {
                Some(w) => desk.set_content(w, img),
                None => {
                    let decorated = t.deco.is_some() && t.deco_mode == 2;
                    let title = if t.title.is_empty() { "Fenster".to_string() } else { t.title.clone() };
                    let (app_id, want_max, want_full) = (t.app_id.clone(), t.want_max, t.want_full);
                    let w = desk.add_window(&title, &app_id, img.w, img.h, decorated, now);
                    desk.set_content(w, img);
                    if let Some(s) = c.surf_mut(root) {
                        s.window = Some(w);
                    }
                    for (o, _) in c.ids(|o| matches!(o, Obj::Output)) {
                        c.conn.send(root, 0, Args::new().u(o));
                    }
                    self.windows.insert(w, (cid, root));
                    if want_max {
                        desk.set_tile(w, Tile::Max);
                    }
                    if want_full {
                        desk.set_full(w, true);
                    } else {
                        desk.game_opened(w, now);
                    }
                    self.set_keyboard_focus(Some(w));
                }
            },
            (Role::Popup(p), Some(img)) => {
                let parent_win = c.surf(p.parent).and_then(|x| x.window);
                let rel = p.rel;
                match (window, parent_win) {
                    (Some(w), _) => desk.set_content(w, img),
                    (None, Some(pw)) => {
                        let Some(b) = desk.body_of(pw) else { return };
                        let r = Rect::new(b.x + (rel.x as f32 * scale).round() as i32, b.y + (rel.y as f32 * scale).round() as i32, img.w, img.h);
                        let w = desk.add_popup(pw, r, now);
                        desk.set_content(w, img);
                        if let Some(s) = c.surf_mut(root) {
                            s.window = Some(w);
                        }
                        for (o, _) in c.ids(|o| matches!(o, Obj::Output)) {
                            c.conn.send(root, 0, Args::new().u(o));
                        }
                        self.windows.insert(w, (cid, root));
                        self.popups.push((cid, root));
                        self.sync_keyboard();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// Nach jedem angezeigten Bild: Frame-Callbacks aller Oberflächen bestätigen.
    pub fn frame_done(&mut self) {
        let t = self.time();
        for c in &mut self.clients {
            let mut done = Vec::new();
            for e in c.objs.values_mut() {
                // Noch nicht gelesen heißt noch nicht gezeigt: sonst zeichnet die App ungebremst
                if let Some(s) = shown_surface(&mut e.o) {
                    done.append(&mut s.frames);
                }
            }
            for cb in done {
                c.conn.send(cb, 0, Args::new().u(t));
                c.objs.remove(&cb);
                c.conn.send(1, 1, Args::new().u(cb));
            }
        }
        self.flush_all();
    }

    pub fn has_pending_frames(&self) -> bool {
        self.clients.iter().any(|c| c.objs.values().any(|e| matches!(&e.o, Obj::Surface(s) if !s.frames.is_empty() && s.reading.is_none())))
    }

    // ------------------------------------------------------------------ Fensterverwaltung

    /// Fenster schließen lassen (Schließen-Knopf, Super+Q).
    /// Prozess hinter einem Fenster (zum Beenden einer hängenden App)
    pub fn window_pid(&self, win: u32) -> Option<i32> {
        let &(cid, _) = self.windows.get(&win)?;
        let ci = self.ci(cid)?;
        lsys::peer_pid(self.clients[ci].conn.fd)
    }

    /// Prozess hinter einem echten Wayland-Toplevel (nicht X11, nicht Popup).
    /// X11-Fenster gehören Xwayland – dessen Prozess darf hier nicht getroffen werden.
    pub fn toplevel_pid(&self, win: u32) -> Option<i32> {
        let &(cid, sid) = self.windows.get(&win)?;
        let ci = self.ci(cid)?;
        match self.clients[ci].surf(sid).map(|s| &s.role) {
            Some(Role::Toplevel(_)) => lsys::peer_pid(self.clients[ci].conn.fd),
            _ => None,
        }
    }

    /// Client hinter einem Fenster (um zu prüfen, ob er noch weitere Fenster offen hat).
    pub fn window_client(&self, win: u32) -> Option<u32> {
        self.windows.get(&win).map(|&(c, _)| c)
    }

    /// Hat irgendeine App ein Fenster offen?
    pub fn any_windows(&self) -> bool {
        !self.windows.is_empty()
    }

    /// Keine App mehr offen: Vorräte für deren Bilder freigeben
    pub fn slim(&mut self) {
        self.spare = None;
        if let Some(g) = &mut self.gpu {
            g.slim();
        }
    }

    /// Hat dieser Client noch irgendein Fenster offen?
    pub fn client_has_windows(&self, cid: u32) -> bool {
        self.windows.values().any(|&(c, _)| c == cid)
    }

    pub fn close(&mut self, win: u32) -> bool {
        let Some(&(cid, sid)) = self.windows.get(&win) else { return false };
        let Some(ci) = self.ci(cid) else { return false };
        let c = &mut self.clients[ci];
        let tl = match c.surf(sid) {
            Some(Surf { role: Role::Toplevel(t), .. }) => t.tl,
            Some(Surf { role: Role::X11(xid), .. }) => {
                let xid = *xid;
                return match &mut self.x.wm {
                    Some(wm) => {
                        wm.close(xid);
                        true
                    }
                    None => false,
                };
            }
            _ => return false,
        };
        c.conn.send(tl, 1, Args::new());
        true
    }

    /// Alle Popup-Menüs schließen (Klick daneben).
    pub fn dismiss_popups(&mut self) {
        for (cid, sid) in self.popups.clone().into_iter().rev() {
            if let Some(ci) = self.ci(cid) {
                let c = &mut self.clients[ci];
                let popup = match c.surf(sid) {
                    Some(Surf { role: Role::Popup(p), .. }) => p.popup,
                    _ => continue,
                };
                c.conn.send(popup, 1, Args::new());
            }
        }
    }

    /// Neue Größe an die App melden. Beim Ziehen am Rand kommt jede Mausbewegung hier an, die
    /// App kann aber nur so schnell folgen, wie sie zeichnet. Bis sie geantwortet hat, wartet die
    /// neueste Größe; sonst arbeitet sie einen Stau alter Größen ab und hinkt hinterher.
    pub fn configure(&mut self, win: u32, w: i32, h: i32, tile: Tile) {
        let now = self.time();
        if let Some(a) = self.asked.get_mut(&win).filter(|a| a.1 == tile && now < a.0 + ANSWER_MS) {
            a.2 = Some((w, h));
            return;
        }
        self.asked.insert(win, (now, tile, None));
        self.configure_now(win, w, h, tile);
    }

    /// Die App hat ein neues Bild geliefert: jetzt die neueste Größe schicken
    fn answered(&mut self, win: u32) {
        if let Some((_, tile, Some((w, h)))) = self.asked.remove(&win) {
            self.configure(win, w, h, tile);
        }
    }

    /// Größen losschicken, auf deren Vorgänger keine Antwort kam. Antwort: ms bis zur nächsten Frist
    pub fn resize_tick(&mut self) -> Option<i32> {
        let now = self.time();
        let late: Vec<u32> = self.asked.iter().filter(|(_, a)| now >= a.0 + ANSWER_MS).map(|(w, _)| *w).collect();
        for w in late {
            self.answered(w);
        }
        self.asked.values().filter(|a| a.2.is_some()).map(|a| (a.0 + ANSWER_MS).saturating_sub(now).max(1) as i32).min()
    }

    fn configure_now(&mut self, win: u32, w: i32, h: i32, tile: Tile) {
        let (w, h) = (self.lg(w), self.lg(h));
        let Some(&(cid, sid)) = self.windows.get(&win) else { return };
        let Some(ci) = self.ci(cid) else { return };
        if let Some(Surf { role: Role::X11(xid), .. }) = self.clients[ci].surf(sid) {
            let xid = *xid;
            if let Some(wm) = &mut self.x.wm {
                if let Some((x, y)) = wm.windows.get(&xid).map(|xw| if tile == Tile::Full { (0, 0) } else { (xw.x, xw.y) }) {
                    wm.configure(xid, x, y, w, h);
                }
                wm.set_state(xid, tile == Tile::Max, tile == Tile::Full);
            }
            return;
        }
        if let Some(Surf { role: Role::Toplevel(t), .. }) = self.clients[ci].surf_mut(sid) {
            t.size = (w.max(1), h.max(1));
            t.tile = tile;
        }
        self.send_configure(win);
    }

    fn send_configure(&mut self, win: u32) {
        let Some(&(cid, sid)) = self.windows.get(&win) else { return };
        let Some(ci) = self.ci(cid) else { return };
        let serial = self.next_serial();
        let active = self.keyboard_focus == Some(win);
        let c = &mut self.clients[ci];
        let Some(s) = c.surf(sid) else { return };
        let Role::Toplevel(t) = &s.role else { return };
        let (tl, xdg, (w, h), tile) = (t.tl, s.xdg.unwrap_or(0), t.size, t.tile);
        let v = c.objs.get(&tl).map(|e| e.v).unwrap_or(1);
        let mut states: Vec<u32> = Vec::new();
        match tile {
            Tile::Max => states.push(1),
            Tile::Full => states.push(2),
            Tile::Left if v >= 2 => states.extend([5, 7, 8]),
            Tile::Right if v >= 2 => states.extend([6, 7, 8]),
            _ => {}
        }
        if active {
            states.push(4);
        }
        let bytes: Vec<u8> = states.iter().flat_map(|s| s.to_ne_bytes()).collect();
        c.conn.send(tl, 0, Args::new().i(w).i(h).arr(&bytes));
        c.conn.send(xdg, 0, Args::new().u(serial));
    }

    // ------------------------------------------------------------------ X11 (rootless Xwayland)

    /// X11 anbieten: Socket /tmp/.X11-unix/XN anlegen und DISPLAY setzen. Xwayland startet
    /// erst, wenn sich das erste X-Programm verbindet (spart Speicher, solange keins läuft).
    /// `cmd`: Programm und Argumente, mit denen Xwayland gestartet wird.
    pub fn start_x(&mut self, cmd: Vec<String>) {
        let dir = "/tmp/.X11-unix";
        let _ = std::fs::create_dir_all(dir);
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o1777));
        }
        let mut chosen = None;
        for n in 0..32u32 {
            let sock = format!("{dir}/X{n}");
            let lock = format!("/tmp/.X{n}-lock");
            if std::path::Path::new(&lock).exists() {
                // Lock einer laufenden Sitzung? Sonst Überbleibsel aufräumen
                let pid = std::fs::read_to_string(&lock).ok().and_then(|t| t.trim().parse::<i32>().ok());
                if pid.is_some_and(|p| std::path::Path::new(&format!("/proc/{p}")).exists()) {
                    continue;
                }
                let _ = std::fs::remove_file(&lock);
            }
            let _ = std::fs::remove_file(&sock);
            if std::fs::write(&lock, format!("{:>10}\n", std::process::id())).is_err() {
                continue;
            }
            chosen = Some((n, sock));
            break;
        }
        let Some((n, sock)) = chosen else { return };
        let Ok(fd) = lsys::socket(lsys::AF_UNIX, lsys::SOCK_STREAM | lsys::SOCK_NONBLOCK | lsys::SOCK_CLOEXEC, 0) else { return };
        if lsys::bind_unix(fd, &sock).is_err() || lsys::listen(fd, 16).is_err() {
            lsys::close(fd);
            return;
        }
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o777));
        }
        self.x.listen = fd;
        self.x.display = n;
        self.x.cmd = cmd;
        std::env::set_var("DISPLAY", format!(":{n}"));
        eprintln!("lucent-shell: X11 bereit auf :{n} (Xwayland startet bei Bedarf)");
    }

    fn spawn_xwayland(&mut self) {
        use std::os::unix::process::CommandExt;
        if self.x.last.is_some_and(|t| t.elapsed().as_secs() < 10) {
            // Gerade erst gescheitert: wartende X-Programme abweisen
            while let Ok(fd) = lsys::accept(self.x.listen) {
                lsys::close(fd);
            }
            return;
        }
        self.x.last = Some(std::time::Instant::now());
        let flags = lsys::SOCK_STREAM | lsys::SOCK_CLOEXEC;
        let (Ok((wl_ours, wl_theirs)), Ok((wm_ours, wm_theirs))) = (lsys::socketpair(lsys::AF_UNIX, flags), lsys::socketpair(lsys::AF_UNIX, flags)) else {
            eprintln!("lucent-shell: Xwayland: keine Sockets");
            return;
        };
        let Some((prog, pre)) = self.x.cmd.split_first() else { return };
        let mut c = std::process::Command::new(prog);
        c.args(pre);
        c.arg(format!(":{}", self.x.display));
        c.args(["-rootless", "-listenfd", &self.x.listen.to_string(), "-wm", &wm_theirs.to_string()]);
        c.env("WAYLAND_SOCKET", wl_theirs.to_string());
        c.stdin(std::process::Stdio::null());
        let keep = [wl_theirs, wm_theirs, self.x.listen];
        unsafe {
            c.pre_exec(move || {
                // Die Shell ignoriert SIGCHLD; Xwayland muss auf xkbcomp warten können
                lsys::default_signal(lsys::SIGCHLD);
                let _ = lsys::setsid();
                // Diese drei erbt Xwayland (alle anderen bleiben „close-on-exec“)
                for fd in keep {
                    let _ = lsys::fcntl(fd, lsys::F_SETFD, 0);
                }
                Ok(())
            });
        }
        match c.spawn() {
            Ok(ch) => self.x.child = Some(ch),
            Err(e) => {
                eprintln!("lucent-shell: Xwayland starten: {e}");
                for fd in [wl_ours, wl_theirs, wm_ours, wm_theirs] {
                    lsys::close(fd);
                }
                return;
            }
        }
        lsys::close(wl_theirs);
        lsys::close(wm_theirs);
        for fd in [wl_ours, wm_ours] {
            let _ = lsys::fcntl(fd, lsys::F_SETFL, lsys::O_NONBLOCK);
        }
        let mut objs = HashMap::new();
        objs.insert(1, Ent { o: Obj::Display, v: 1 });
        let id = self.next_client_id;
        self.next_client_id += 1;
        self.clients.push(Client { id, conn: Conn::new(wl_ours), objs, dead: false, share: false, next_server_id: SERVER_ID_START });
        self.x.cid = Some(id);
        self.x.wm = Some(Xwm::new(wm_ours));
        eprintln!("lucent-shell: Xwayland gestartet (:{})", self.x.display);
    }

    /// Desktop-Fenster → X-Fenster
    fn x_window(&self, win: u32) -> Option<u32> {
        let &(cid, sid) = self.windows.get(&win)?;
        if self.x.cid != Some(cid) {
            return None;
        }
        match self.clients.get(self.ci(cid)?)?.surf(sid)?.role {
            Role::X11(xid) => Some(xid),
            _ => None,
        }
    }

    /// X-Fenster → Desktop-Fenster
    fn x_desk(&self, xid: u32) -> Option<u32> {
        let sid = *self.x.surf.get(&xid)?;
        let ci = self.ci(self.x.cid?)?;
        self.clients[ci].surf(sid)?.window
    }

    /// Meldungen des Fenstermanagers umsetzen
    fn x_events(&mut self, desk: &mut Desktop, now: u64) {
        let Some(evs) = self.x.wm.as_mut().map(|wm| std::mem::take(&mut wm.events)) else { return };
        let Some(ci) = self.x.cid.and_then(|c| self.ci(c)) else { return };
        let scale = self.scale;
        let dbg = std::env::var_os("LUCENT_XDEBUG").is_some();
        for e in evs {
            if dbg {
                eprintln!("xwm → Shell: {e:?}");
            }
            match e {
                XEvent::Surface(xid, sid) => {
                    self.x.surf.insert(xid, sid);
                    let has_img = match self.clients[ci].surf_mut(sid) {
                        Some(s) => {
                            if matches!(s.role, Role::None | Role::X11(_)) {
                                s.role = Role::X11(xid);
                            }
                            s.img.is_some()
                        }
                        None => {
                            self.x.pending.insert(sid, xid);
                            false
                        }
                    };
                    if has_img {
                        self.update_window(ci, sid, desk, now);
                    }
                }
                XEvent::Gone(xid) => {
                    if let Some(sid) = self.x.surf.remove(&xid) {
                        let win = self.clients[ci].surf(sid).and_then(|s| s.window);
                        if let Some(s) = self.clients[ci].surf_mut(sid) {
                            s.window = None;
                            s.role = Role::None;
                        }
                        if let Some(w) = win {
                            self.unmap_window(w, desk, now);
                        }
                    }
                }
                XEvent::Title(xid) => {
                    let t = self.x.wm.as_ref().and_then(|wm| wm.windows.get(&xid)).map(|xw| xw.title.clone()).unwrap_or_default();
                    if let Some(w) = self.x_desk(xid) {
                        desk.set_title(w, &t);
                    }
                }
                XEvent::Icon(xid) => {
                    let icon = self.x.wm.as_ref().and_then(|wm| wm.windows.get(&xid)).and_then(|xw| xw.icon.clone());
                    if let (Some(w), Some(i)) = (self.x_desk(xid), icon) {
                        desk.set_icon(w, i);
                    }
                }
                XEvent::Moved(xid) => {
                    let pos = self.x.wm.as_ref().and_then(|wm| wm.windows.get(&xid)).map(|xw| (xw.x, xw.y));
                    if let (Some(w), Some((x, y))) = (self.x_desk(xid), pos) {
                        desk.move_popup(w, (x as f32 * scale).round() as i32, (y as f32 * scale).round() as i32);
                    }
                }
                XEvent::MoveResize(xid, dir) => {
                    if let Some(w) = self.x_desk(xid) {
                        if dir == 8 {
                            desk.begin_move(w);
                        } else {
                            // X11: 0 ↖ 1 ↑ 2 ↗ 3 → 4 ↘ 5 ↓ 6 ↙ 7 ← → Desktop: links 1, rechts 2, oben 4, unten 8
                            let edges = [5u8, 4, 6, 2, 10, 8, 9, 1][dir as usize];
                            desk.begin_resize(w, edges);
                        }
                    }
                }
                XEvent::Minimize(xid) => {
                    if let Some(w) = self.x_desk(xid) {
                        desk.minimize(w, now);
                    }
                }
                XEvent::Maximize(xid, on) => {
                    if let Some(w) = self.x_desk(xid) {
                        desk.set_max(w, on);
                    }
                }
                XEvent::Fullscreen(xid, on) => {
                    if let Some(w) = self.x_desk(xid) {
                        desk.set_full(w, on);
                    }
                }
            }
        }
    }

    /// Erstes Bild eines X-Fensters: als normales Fenster oder als Menü/Tooltip zeigen
    fn x_show(&mut self, ci: usize, sid: u32, xid: u32, img: Rc<Image>, desk: &mut Desktop, now: u64) {
        let Some(xw) = self.x.wm.as_ref().and_then(|wm| wm.windows.get(&xid)).cloned() else { return };
        let cid = self.clients[ci].id;
        let scale = self.scale;
        // Rahmenlos über den ganzen Bildschirm (so starten viele Spiele): wie Vollbild behandeln
        let covers = xw.w >= self.lg(self.out_w) && xw.h >= self.lg(self.out_h);
        let full = !matches!(xw.kind, crate::xwm::Kind::Popup) && (xw.want_full || (covers && (xw.no_border || xw.override_redirect)));
        let w = if xw.is_popup() && !full {
            // Elternfenster: das fokussierte X-Fenster, sonst irgendeins
            let parent = self.keyboard_focus.filter(|&w| self.x_window(w).is_some()).or_else(|| self.windows.iter().find(|(w, (c, _))| *c == cid && self.x_window(**w).is_some()).map(|(w, _)| *w));
            match parent {
                Some(pw) => {
                    let r = Rect::new((xw.x as f32 * scale).round() as i32, (xw.y as f32 * scale).round() as i32, img.w, img.h);
                    let w = desk.add_popup(pw, r, now);
                    // X-Menüs schließt die App selbst: Klicks daneben nicht abfangen
                    desk.set_popup_grab(w, false);
                    desk.set_content(w, img);
                    w
                }
                None => {
                    let w = desk.add_window(&xw.title, &xw.class, img.w, img.h, false, now);
                    desk.set_content(w, img);
                    w
                }
            }
        } else {
            let title = if !xw.title.is_empty() {
                xw.title.clone()
            } else if !xw.class.is_empty() {
                xw.class.clone()
            } else {
                "Fenster".to_string()
            };
            let w = desk.add_window(&title, &xw.class, img.w, img.h, !xw.no_border, now);
            desk.set_content(w, img);
            w
        };
        if let Some(i) = xw.icon.clone() {
            desk.set_icon(w, i);
        }
        if full {
            desk.set_full(w, true);
        } else if matches!(xw.kind, crate::xwm::Kind::Normal) && xw.transient_for == 0 && !xw.override_redirect {
            desk.game_opened(w, now);
        }
        let c = &mut self.clients[ci];
        if let Some(s) = c.surf_mut(sid) {
            s.window = Some(w);
        }
        for (o, _) in c.ids(|o| matches!(o, Obj::Output)) {
            c.conn.send(sid, 0, Args::new().u(o));
        }
        self.windows.insert(w, (cid, sid));
        eprintln!("lucent-shell: X11-Fenster „{}“{}", xw.title, if xw.is_popup() { " (Menü)" } else { "" });
        if !xw.is_popup() || full {
            self.sync_x(desk);
            self.set_keyboard_focus(Some(w));
        }
    }

    /// Lage der X-Fenster nachführen (die Shell verschiebt sie; Menüs öffnen sich dann
    /// an der richtigen Stelle). Billig: schickt nur bei Änderungen etwas.
    pub fn sync_x(&mut self, desk: &Desktop) {
        if self.x.wm.is_none() {
            return;
        }
        let mut moves = Vec::new();
        for &win in self.windows.keys() {
            if let (Some(xid), Some(b)) = (self.x_window(win), desk.body_of(win)) {
                moves.push((xid, self.lg(b.x), self.lg(b.y)));
            }
        }
        // Erst melden, wenn die Stelle zweimal gleich war: beim Ziehen und während
        // Animationen nicht jedes Bild (Programme wie Steam zeichnen sonst ständig neu)
        let last = std::mem::take(&mut self.x.moves);
        if let Some(wm) = &mut self.x.wm {
            for &(xid, x, y) in &moves {
                if last.contains(&(xid, x, y)) && wm.windows.get(&xid).is_some_and(|xw| !xw.is_popup()) {
                    wm.move_to(xid, x, y);
                }
            }
        }
        self.x.moves = moves;
        let icons: Vec<(u32, bool)> = self.windows.keys().filter_map(|&w| Some((self.x_window(w)?, desk.is_minimized(w)))).collect();
        if let Some(wm) = &mut self.x.wm {
            for (xid, min) in icons {
                wm.set_iconic(xid, min);
            }
        }
        // Reihenfolge: XWayland gibt Klicks dem Fenster, das bei X oben liegt. Ohne das bekam
        // ein Vollbildspiel die Klicks, obwohl Steam davor zu sehen war.
        let stack: Vec<u32> = desk.stacking().into_iter().filter_map(|w| self.x_window(w)).collect();
        if let Some(wm) = &mut self.x.wm {
            if stack != self.x.stack || std::mem::take(&mut wm.restack_due) {
                wm.restack(&stack);
                self.x.stack = stack;
            }
        }
    }

    // ------------------------------------------------------------------ Tastatur

    /// Gehaltene Tasten für die App loslassen, bevor sie den Fokus verliert. Ein Spiel bekäme bei
    /// Alt+Tab sonst nur „Alt gedrückt“ und hielte Alt danach für immer fest.
    fn release_held(&mut self) {
        let held = std::mem::take(&mut self.down);
        let Some(ci) = self.kb_target.filter(|_| !held.is_empty()).and_then(|t| self.ci(t.0)) else { return };
        let (serial, t, lock) = (self.next_serial(), self.time(), self.locked);
        let c = &mut self.clients[ci];
        for (k, _) in c.ids(|o| matches!(o, Obj::Keyboard)) {
            for code in &held {
                c.conn.send(k, 3, Args::new().u(serial).u(t).u(*code as u32).u(0));
            }
            c.conn.send(k, 4, Args::new().u(serial).u(0).u(0).u(lock).u(0));
        }
        // Xwayland soll es vor dem Fokuswechsel hören, der über eine andere Verbindung kommt
        c.conn.flush();
    }

    pub fn set_keyboard_focus(&mut self, win: Option<u32>) {
        if self.keyboard_focus != win {
            self.release_held();
        }
        if self.x.wm.is_some() {
            let xid = win.and_then(|w| self.x_window(w)).unwrap_or(0);
            if let Some(wm) = &mut self.x.wm {
                wm.focus(xid);
            }
        }
        if self.keyboard_focus != win {
            let old = std::mem::replace(&mut self.keyboard_focus, win);
            // „aktiv“-Zustand der Fenster aktualisieren
            for w in [old, win].into_iter().flatten() {
                self.send_configure(w);
            }
        }
        self.sync_keyboard();
    }

    /// Ziel der Tasten: das zuletzt geöffnete Menü mit Grab, sonst das Fenster.
    fn wanted_kb_target(&self) -> Option<(u32, u32)> {
        let win = self.keyboard_focus?;
        let &(cid, sid) = self.windows.get(&win)?;
        let ci = self.ci(cid)?;
        for &(pc, ps) in self.popups.iter().rev() {
            if pc == cid && matches!(self.clients[ci].surf(ps).map(|s| &s.role), Some(Role::Popup(p)) if p.grab) {
                return Some((pc, ps));
            }
        }
        Some((cid, sid))
    }

    fn sync_keyboard(&mut self) {
        let want = self.wanted_kb_target();
        if want == self.kb_target {
            return;
        }
        self.down.clear();
        let old_client = self.kb_target.map(|t| t.0);
        if let Some((oc, os)) = self.kb_target.take() {
            if let Some(ci) = self.ci(oc) {
                let serial = self.next_serial();
                let c = &mut self.clients[ci];
                if c.surf(os).is_some() {
                    for (k, _) in c.ids(|o| matches!(o, Obj::Keyboard)) {
                        c.conn.send(k, 2, Args::new().u(serial).u(os));
                    }
                }
            }
        }
        if let Some((nc, ns)) = want {
            if let Some(ci) = self.ci(nc) {
                let serial = self.next_serial();
                let (dep, lock) = (self.depressed, self.locked);
                let c = &mut self.clients[ci];
                for (k, _) in c.ids(|o| matches!(o, Obj::Keyboard)) {
                    c.conn.send(k, 1, Args::new().u(serial).u(ns).arr(&[]));
                    c.conn.send(k, 4, Args::new().u(serial).u(dep).u(0).u(lock).u(0));
                }
                self.kb_target = Some((nc, ns));
                if old_client != Some(nc) {
                    self.offer_selection(ci);
                }
            }
        }
    }

    /// Modifikator ohne Tastenereignis: Zustand nachführen und der App den neuen Stand melden.
    pub fn mod_key(&mut self, code: u16, pressed: bool) {
        let old = (self.depressed, self.locked);
        self.track_mods(code, pressed);
        if (self.depressed, self.locked) == old {
            return;
        }
        let Some((cid, _)) = self.kb_target else { return };
        let Some(ci) = self.ci(cid) else { return };
        let serial = self.next_serial();
        let (dep, lock) = (self.depressed, self.locked);
        let c = &mut self.clients[ci];
        for (k, _) in c.ids(|o| matches!(o, Obj::Keyboard)) {
            c.conn.send(k, 4, Args::new().u(serial).u(dep).u(0).u(lock).u(0));
        }
    }

    fn track_mods(&mut self, code: u16, pressed: bool) {
        let altgr = if self.layout.has_level3() { xkb::MOD5 } else { xkb::MOD1 };
        let bit = match code {
            42 | 54 => xkb::SHIFT,
            29 | 97 => xkb::CONTROL,
            56 => xkb::MOD1,
            100 => altgr,
            125 | 126 => xkb::MOD4,
            _ => 0,
        };
        if bit != 0 {
            if pressed {
                self.depressed |= bit;
            } else {
                self.depressed &= !bit;
            }
        }
        if code == 58 && pressed {
            self.locked ^= xkb::LOCK;
        }
    }

    pub fn key(&mut self, win: u32, code: u16, pressed: bool) {
        if self.keyboard_focus != Some(win) {
            self.set_keyboard_focus(Some(win));
        }
        let known = self.down.iter().position(|c| *c == code);
        match (pressed, known) {
            (true, None) => self.down.push(code),
            (false, Some(i)) => {
                self.down.remove(i);
            }
            // Für die App schon losgelassen: nur noch Umschalt, Strg und Alt nachführen
            (false, None) => return self.mod_key(code, false),
            _ => {}
        }
        let old = (self.depressed, self.locked);
        self.track_mods(code, pressed);
        let Some((cid, _)) = self.kb_target else { return };
        let Some(ci) = self.ci(cid) else { return };
        let (serial, t) = (self.next_serial(), self.time());
        let (dep, lock) = (self.depressed, self.locked);
        let c = &mut self.clients[ci];
        for (k, _) in c.ids(|o| matches!(o, Obj::Keyboard)) {
            c.conn.send(k, 3, Args::new().u(serial).u(t).u(code as u32).u(pressed as u32));
            if (dep, lock) != old {
                c.conn.send(k, 4, Args::new().u(serial).u(dep).u(0).u(lock).u(0));
            }
        }
    }

    /// Frisch Kopiertes für den Verlauf lesen. Passwortmanager kennzeichnen ihre Einträge,
    /// die bleiben draußen.
    fn capture(&mut self) {
        let Some((sc, ss)) = self.selection.filter(|_| self.record) else { return };
        let Some(si) = self.ci(sc) else { return };
        let Some(Ent { o: Obj::DataSource { mimes, .. }, .. }) = self.clients[si].objs.get(&ss) else { return };
        let has = |m: &str| mimes.iter().any(|x| x.eq_ignore_ascii_case(m));
        if has("x-kde-passwordManagerHint") {
            return;
        }
        let text = TEXT_MIMES.iter().find(|m| has(m)).copied();
        let Some(mime) = text.or_else(|| has("image/png").then_some("image/png")) else { return };
        let Ok((r, w)) = lsys::pipe() else { return };
        self.clients[si].conn.send_fds(ss, 1, Args::new().s(mime), &[w]);
        self.captures.push((r, text.is_none()));
    }

    /// Inhalt übernehmen: sofort (Auswahl im Verlauf) oder erst, wenn die App endet
    pub fn set_clip(&mut self, data: std::sync::Arc<Vec<u8>>, image: bool, now: bool) {
        if !now {
            if self.selection.is_some() {
                self.backup = Some((data, image));
            }
            return;
        }
        if let Some((oc, os)) = self.selection.take() {
            if let Some(oi) = self.ci(oc) {
                self.clients[oi].conn.send(os, 2, Args::new());
            }
        }
        self.backup = None;
        self.own = Some((data, image));
        if let Some(ti) = self.kb_target.and_then(|t| self.ci(t.0)) {
            self.offer_selection(ti);
        }
    }

    /// Zwischenablage dem Client mit Tastaturfokus anbieten.
    fn offer_selection(&mut self, ci: usize) {
        let own = self.own.as_ref().map(|(_, image)| (OWN, if *image { vec!["image/png".to_string()] } else { TEXT_MIMES.iter().map(|m| m.to_string()).collect() }));
        let src = own.or_else(|| self.selection.and_then(|(sc, ss)| {
            let si = self.ci(sc)?;
            match self.clients[si].objs.get(&ss) {
                Some(Ent { o: Obj::DataSource { mimes, .. }, .. }) => Some(((sc, ss), mimes.clone())),
                _ => None,
            }
        }));
        let c = &mut self.clients[ci];
        for (dev, _) in c.ids(|o| matches!(o, Obj::DataDevice)) {
            match &src {
                Some((s, mimes)) => {
                    let offer = c.alloc();
                    c.objs.insert(offer, Ent { o: Obj::DataOffer { src: Some(*s) }, v: 3 });
                    c.conn.send(dev, 0, Args::new().u(offer));
                    for mime in mimes {
                        c.conn.send(offer, 0, Args::new().s(mime));
                    }
                    c.conn.send(dev, 5, Args::new().u(offer));
                }
                None => c.conn.send(dev, 5, Args::new().u(0)),
            }
        }
    }

    /// Dem Fenster unter dem Zeiger das gezogene Angebot zeigen: bei Zielwechsel
    /// leave/enter, sonst nur motion. `None` heißt: Zeiger über keinem Fenster.
    fn drag_motion(&mut self, target: Option<(usize, u32, f32, f32)>) {
        let Some(source) = self.drag.as_ref().map(|d| d.source) else { return };
        // MIME-Typen der Quelle abholen (für das neue Angebot)
        let mimes: Vec<String> = match self.ci(source.0) {
            Some(si) => match self.clients[si].objs.get(&source.1) {
                Some(Ent { o: Obj::DataSource { mimes, .. }, .. }) => mimes.clone(),
                _ => Vec::new(),
            },
            None => Vec::new(),
        };
        // Ziel: Client plus dessen data_device (falls die App eins angebunden hat)
        let want: Option<(u32, u32)> = target.and_then(|(ci, _, _, _)| {
            let cid = self.clients[ci].id;
            self.clients[ci].ids(|o| matches!(o, Obj::DataDevice)).first().map(|(d, _)| (cid, *d))
        });
        let old = self.drag.as_ref().and_then(|d| d.target);
        if old.map(|(c, d, _)| (c, d)) == want {
            // Gleiches Ziel: nur die Bewegung melden
            if let (Some((tc, td, _)), Some((_, _, x, y))) = (old, target) {
                if let Some(ti) = self.ci(tc) {
                    let t = self.time();
                    self.clients[ti].conn.send(td, 3, Args::new().u(t).fixed(x as f64).fixed(y as f64));
                }
            }
            return;
        }
        // Altes Ziel verlassen
        if let Some((tc, td, _)) = old {
            if let Some(ti) = self.ci(tc) {
                self.clients[ti].conn.send(td, 2, Args::new());
            }
        }
        // Neues Ziel betreten und ein Angebot anlegen
        let mut new = None;
        if let Some((cid, dev)) = want {
            if let Some(ti) = self.ci(cid) {
                let (sid, x, y) = match target {
                    Some((_, s, x, y)) => (s, x, y),
                    None => (0, 0.0, 0.0),
                };
                let serial = self.next_serial();
                let actions = self.source_actions(source);
                let c = &mut self.clients[ti];
                let v = c.objs.get(&dev).map_or(1, |e| e.v);
                let offer = c.alloc();
                c.objs.insert(offer, Ent { o: Obj::DataOffer { src: Some(source) }, v });
                // Erst das Angebot ankündigen und beschreiben, dann das Fenster betreten
                c.conn.send(dev, 0, Args::new().u(offer));
                for mime in &mimes {
                    c.conn.send(offer, 0, Args::new().s(mime));
                }
                if v >= 3 {
                    c.conn.send(offer, 1, Args::new().u(actions));
                }
                c.conn.send(dev, 1, Args::new().u(serial).u(sid).fixed(x as f64).fixed(y as f64).u(offer));
                new = Some((cid, dev, offer));
            }
        }
        if let Some(d) = &mut self.drag {
            (d.target, d.accepted, d.action) = (new, false, 0);
        }
        self.source_send(source, 0, Args::new().u(0));
    }

    /// Ereignis an die Quelle eines Ziehens; `cancelled` und alles Neuere nur, wenn sie es kennt
    fn source_send(&mut self, (cid, id): (u32, u32), op: u16, a: Args) {
        let Some(ci) = self.ci(cid) else { return };
        let c = &mut self.clients[ci];
        if let Some(e) = c.objs.get(&id) {
            if op <= 2 || e.v >= 3 {
                c.conn.send(id, op, a);
            }
        }
    }

    /// Was die Quelle erlaubt. Alte Apps sagen nichts dazu, dann gilt Kopieren.
    fn source_actions(&self, (cid, id): (u32, u32)) -> u32 {
        match self.ci(cid).and_then(|ci| self.clients[ci].objs.get(&id)) {
            Some(Ent { o: Obj::DataSource { actions, .. }, v }) if *v >= 3 => *actions,
            _ => 1,
        }
    }

    fn drag_cancel(&mut self) {
        self.drag_motion(None);
        if let Some(d) = self.drag.take() {
            self.source_send(d.source, 2, Args::new());
        }
    }

    /// Losgelassen: Nimmt das Ziel die Daten, bekommt es `drop` und holt sie ab. Die Quelle
    /// erfährt erst nach dem Abholen, dass alles fertig ist; vorher braucht das Ziel sie noch.
    fn drag_drop(&mut self) {
        let Some(d) = &self.drag else { return };
        let (source, target) = (d.source, d.target);
        let at = target.and_then(|(tc, td, offer)| Some((self.ci(tc)?, td, offer)));
        let old = at.is_some_and(|(ti, _, o)| self.clients[ti].objs.get(&o).is_some_and(|e| e.v < 3));
        match at.filter(|_| d.accepted && (d.action != 0 || old)) {
            Some((ti, td, offer)) => {
                self.drag = None;
                self.clients[ti].conn.send(td, 4, Args::new());
                self.dropped.push((source, self.clients[ti].id, offer));
                self.source_send(source, 3, Args::new());
            }
            None => self.drag_cancel(),
        }
    }

    // ------------------------------------------------------------------ Zeiger

    /// Fensterpunkt → Oberflächenkoordinaten (Fenstergeometrie berücksichtigen)
    fn surface_point(&self, win: u32, x: f32, y: f32) -> Option<(usize, u32, f32, f32)> {
        let &(cid, sid) = self.windows.get(&win)?;
        let ci = self.ci(cid)?;
        let g = self.clients[ci].surf(sid).and_then(|s| s.geo).unwrap_or_default();
        Some((ci, sid, x / self.scale + g.x as f32, y / self.scale + g.y as f32))
    }

    fn pointer_enter(&mut self, target: Option<(usize, u32, f32, f32)>) {
        let want = target.map(|(ci, sid, ..)| (self.clients[ci].id, sid));
        if want == self.pointer_focus {
            return;
        }
        self.pointer_shape = 1;
        if let Some((oc, os)) = self.pointer_focus.take() {
            if let Some(ci) = self.ci(oc) {
                let serial = self.next_serial();
                let c = &mut self.clients[ci];
                if c.surf(os).is_some() {
                    for (p, v) in c.ids(|o| matches!(o, Obj::Pointer)) {
                        c.conn.send(p, 1, Args::new().u(serial).u(os));
                        if v >= 5 {
                            c.conn.send(p, 5, Args::new());
                        }
                    }
                }
            }
        }
        if let Some((ci, sid, x, y)) = target {
            let serial = self.next_serial();
            let c = &mut self.clients[ci];
            for (p, _) in c.ids(|o| matches!(o, Obj::Pointer)) {
                c.conn.send(p, 0, Args::new().u(serial).u(sid).fixed(x as f64).fixed(y as f64));
            }
            self.pointer_focus = want;
        }
    }

    pub fn pointer_leave_all(&mut self) {
        self.pointer_enter(None);
        // Ein Ziehen über keinem Fenster hat kein Ziel mehr
        self.drag_motion(None);
    }

    fn pointer_send(&mut self, win: u32, f: impl Fn(u32, u32, u32) -> Vec<(u16, Args)>) {
        let Some(&(cid, _)) = self.windows.get(&win) else { return };
        let Some(ci) = self.ci(cid) else { return };
        let (serial, t) = (self.next_serial(), self.time());
        let c = &mut self.clients[ci];
        for (p, v) in c.ids(|o| matches!(o, Obj::Pointer)) {
            for (op, args) in f(serial, t, v) {
                c.conn.send(p, op, args);
            }
            if v >= 5 {
                c.conn.send(p, 5, Args::new());
            }
        }
    }

    pub fn motion(&mut self, win: u32, x: f32, y: f32) {
        let Some(target) = self.surface_point(win, x, y) else {
            self.drag_motion(None);
            return;
        };
        if self.drag.is_some() {
            self.rel = [0.0; 4];
            self.drag_motion(Some(target));
            // Zeigt, wenn das Fenster nichts damit anfangen kann
            self.pointer_shape = if self.drag.as_ref().is_some_and(|d| d.accepted) { 1 } else { 15 };
            return;
        }
        let (_, _, sx, sy) = target;
        let entering = self.pointer_focus != Some((self.clients[target.0].id, target.1));
        self.pointer_enter(Some(target));
        if entering {
            self.pointer_send(win, |_, _, _| vec![]);
        } else {
            // Rohe Bewegung gehört in dieselbe Meldung wie die neue Stelle
            self.send_relative(target.0);
            self.pointer_send(win, |_, t, _| vec![(2, Args::new().u(t).fixed(sx as f64).fixed(sy as f64))]);
        }
        self.rel = [0.0; 4];
    }

    // ------------------------------------------------------------------ Bildschirmübertragung

    /// Nachfragen, wenn jemand den Bildschirm lesen will. Gibt true zurück, solange übertragen
    /// oder gefragt wird. Die Erlaubnis gilt, bis die App die Übertragung beendet.
    pub fn share_tick(&mut self, desk: &mut Desktop, now: u64) -> bool {
        if self.share == Share::Idle {
            if !self.caps.is_empty() {
                self.share = Share::Asking;
                desk.ask_share();
            }
        } else if !self.clients.iter().any(|c| c.share && c.objs.values().any(|e| matches!(e.o, Obj::CapSession(..)))) {
            if self.share == Share::Yes {
                desk.notify("system", "Übertragung beendet", "Dein Bildschirm ist nicht mehr zu sehen", now);
            }
            desk.cancel_share();
            self.share = Share::Idle;
        }
        self.share != Share::Idle
    }

    /// Antwort des Nutzers
    pub fn share_answer(&mut self, yes: bool, desk: &mut Desktop, now: u64) {
        if yes {
            self.share = Share::Yes;
            self.cap_changed = true;
            desk.notify("system", "Dein Bildschirm wird übertragen", "Beenden kannst du das in der App", now);
            return;
        }
        self.share = Share::No;
        self.caps.clear();
        for c in self.clients.iter_mut().filter(|c| c.share) {
            for (f, _) in c.ids(|o| matches!(o, Obj::CapFrame(..))) {
                c.conn.send(f, 4, Args::new().u(2));
            }
            for (id, _) in c.ids(|o| matches!(o, Obj::CapSession(..))) {
                c.conn.send(id, 5, Args::new());
            }
        }
    }

    /// Will jemand jetzt ein Bild? Ohne Änderung reicht alle 250 ms eins.
    pub fn share_due(&self, now: u64) -> bool {
        self.share == Share::Yes && self.caps.iter().any(|x| x.due(self.cap_changed, now))
    }

    /// Bild in die wartenden Puffer schreiben. `cursor`: Zeigerbild mit linker oberer Ecke, falls er nicht schon im Bild ist.
    pub fn share_frame(&mut self, img: &Image, cursor: Option<(&Image, i32, i32)>, now: u64) {
        let ts = self.start.elapsed();
        let (due, rest) = std::mem::take(&mut self.caps).into_iter().partition(|x: &Cap| x.due(self.cap_changed, now));
        self.caps = rest;
        self.cap_changed = false;
        for x in due {
            let Some(ci) = self.ci(x.cid) else { continue };
            let c = &mut self.clients[ci];
            let ok = match c.objs.get(&x.buf) {
                Some(Ent { o: Obj::Buffer(b), .. }) => c.share && fill_buffer(b, img, cursor.filter(|_| x.cursor)),
                _ => false,
            };
            if !ok {
                c.conn.send(x.frame, 4, Args::new().u(1));
                continue;
            }
            if let Some(Ent { o: Obj::CapSession(_, seen), .. }) = c.objs.get_mut(&x.session) {
                *seen = true;
            }
            c.conn.send(x.frame, 0, Args::new().u(0));
            c.conn.send(x.frame, 1, Args::new().i(0).i(0).i(img.w).i(img.h));
            c.conn.send(x.frame, 2, Args::new().u((ts.as_secs() >> 32) as u32).u(ts.as_secs() as u32).u(ts.subsec_nanos()));
            c.conn.send(x.frame, 3, Args::new());
        }
        self.flush_all();
    }

    // ------------------------------------------------------------------ Maussperre

    /// Bewegung merken (beschleunigt in Bildschirmpunkten, dahinter roh)
    pub fn moved_by(&mut self, dx: f32, dy: f32, rx: f32, ry: f32) {
        for (a, v) in self.rel.iter_mut().zip([dx / self.scale, dy / self.scale, rx, ry]) {
            *a += v;
        }
    }

    /// Gemerkte Bewegung melden (ohne Abschluss durch wl_pointer.frame)
    fn send_relative(&mut self, ci: usize) {
        let v = std::mem::take(&mut self.rel);
        if v == [0.0; 4] {
            return;
        }
        let us = self.start.elapsed().as_micros() as u64;
        let c = &mut self.clients[ci];
        for (p, _) in c.ids(|o| matches!(o, Obj::RelPointer)) {
            let a = Args::new().u((us >> 32) as u32).u(us as u32);
            c.conn.send(p, 0, v.iter().fold(a, |a, &x| a.fixed(x as f64)));
        }
    }

    /// Hält eine App den Zeiger an? Dann bekommt sie die gemerkte Bewegung und er bleibt stehen.
    pub fn locked_motion(&mut self) -> bool {
        let Some((cid, _, win, true)) = self.hold else { return false };
        let Some(ci) = self.ci(cid) else { return false };
        self.send_relative(ci);
        self.pointer_send(win, |_, _, _| vec![]);
        true
    }

    /// Zeiger im Fenster halten, falls die App das will
    pub fn confine(&self, desk: &Desktop, x: f32, y: f32) -> (f32, f32) {
        match self.hold.and_then(|h| desk.body_of(h.2)) {
            Some(b) => inside(b, x, y),
            None => (x, y),
        }
    }

    /// Stelle, an die der Zeiger nach dem Freigeben springt
    pub fn take_warp(&mut self) -> Option<(f32, f32)> {
        self.warp.take()
    }

    /// Maussperren wirksam machen oder aufheben: nur für das Fenster vorn unter dem Zeiger.
    pub fn sync_hold(&mut self, desk: &Desktop) {
        // Schon beim Öffnen des Umschalters: Bis zum Fokuswechsel hat die App es dann sicher gehört
        if desk.switcher_open() {
            self.release_held();
        }
        let want = desk.lockable().and_then(|win| {
            let &(cid, sid) = self.windows.get(&win)?;
            if self.pointer_focus != Some((cid, sid)) || self.keyboard_focus != Some(win) {
                return None;
            }
            let c = &self.clients[self.ci(cid)?];
            c.objs.iter().find_map(|(id, e)| match &e.o {
                Obj::Constraint(h) if h.surface == sid && !h.over => Some((cid, *id, win, h.lock)),
                _ => None,
            })
        });
        if want == self.hold {
            return;
        }
        if let Some((cid, id, ..)) = self.hold.take() {
            if let Some(ci) = self.ci(cid) {
                let c = &mut self.clients[ci];
                if let Some(Ent { o: Obj::Constraint(h), .. }) = c.objs.get_mut(&id) {
                    h.over |= h.once;
                    c.conn.send(id, 1, Args::new());
                }
            }
        }
        if let Some((cid, id, ..)) = want {
            if let Some(ci) = self.ci(cid) {
                self.clients[ci].conn.send(id, 0, Args::new());
                self.hold = want;
            }
        }
        self.rel = [0.0; 4];
    }

    pub fn button(&mut self, win: u32, btn: u16, pressed: bool) {
        self.pressed = pressed;
        if self.drag.is_some() {
            // Loslassen beendet ein laufendes Ziehen; als Klick zählt es nirgends
            if !pressed {
                self.drag_drop();
                self.pointer_shape = 1;
            }
            return;
        }
        self.pointer_send(win, |serial, t, _| vec![(3, Args::new().u(serial).u(t).u(btn as u32).u(pressed as u32))]);
    }

    pub fn scroll(&mut self, win: u32, dx: f32, dy: f32) {
        self.pointer_send(win, |_, t, v| {
            let mut out = Vec::new();
            if v >= 5 {
                out.push((6, Args::new().u(0))); // Quelle: Rad
            }
            for (axis, d) in [(0u32, dy), (1u32, dx)] {
                if d != 0.0 {
                    if v >= 5 && d.fract() == 0.0 {
                        out.push((8, Args::new().u(axis).i(d as i32)));
                    }
                    out.push((4, Args::new().u(t).u(axis).fixed(d as f64 * 10.0)));
                }
            }
            out
        });
    }
}

/// Darf der Bildschirm übertragen werden?
#[derive(Clone, Copy, PartialEq, Debug)]
enum Share {
    Idle,
    Asking,
    Yes,
    No,
}

/// Wartende Anfrage nach einem Bild des Bildschirms
struct Cap {
    cid: u32,
    frame: u32,
    session: u32,
    buf: u32,
    cursor: bool,
    /// Erst liefern, wenn sich etwas geändert hat
    wait: bool,
    since: u64,
}

impl Cap {
    fn due(&self, changed: bool, now: u64) -> bool {
        !self.wait || changed || now >= self.since + 250
    }
}

fn globals(share: bool, gpu: bool) -> impl Iterator<Item = &'static (u32, &'static str, u32)> {
    GLOBALS.iter().chain(if share { SHARE_GLOBALS } else { &[] }).chain(gpu.then_some(&GPU_GLOBAL))
}

fn shown_surface(o: &mut Obj) -> Option<&mut Surf> {
    match o {
        Obj::Surface(s) if s.reading.is_none() => Some(s),
        _ => None,
    }
}

/// Marke für `lucent-box`: „an“ = Apps dürfen GPU-Puffer nehmen, „start“ = steht gleich fest,
/// keine Marke = Bilder im Arbeitsspeicher
fn gpu_marker(state: gpu::State) {
    let f = format!("{}/lucent-gpu", std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".into()));
    // In einem Zug ersetzen: `lucent-box` soll nie eine leere Datei lesen
    let put = |s: &str| std::fs::write(format!("{f}.neu"), s).and_then(|_| std::fs::rename(format!("{f}.neu"), &f));
    let _ = match state {
        gpu::State::Starting => put("start"),
        gpu::State::Ready => put("an"),
        gpu::State::Off => std::fs::remove_file(&f),
    };
}

/// Tabelle der Formate als Datei, die Apps nur lesen
fn table_fd(t: &[u8]) -> Option<i32> {
    let fd = lsys::memfd_create("lucent-formate", 1).ok()?;
    let ok = lsys::write(fd, t).is_ok_and(|n| n == t.len());
    // Nur zum Lesen neu öffnen: Alle Apps bekommen den gleichen Inhalt
    let ro = lsys::open(&format!("/proc/self/fd/{fd}"), lsys::O_CLOEXEC, 0);
    lsys::close(fd);
    ro.ok().filter(|_| ok)
}

/// Nur der Übertragungsdienst bekommt Bilder geschrieben, bei allen anderen wird nur gelesen
fn pool_prot(share: bool) -> usize {
    if share { lsys::PROT_READ | lsys::PROT_WRITE } else { lsys::PROT_READ }
}

/// Ist das xdg-desktop-portal-wlr aus dem Arch-Paket? Das Programm darf nicht dem Benutzer
/// gehören, der es startet: sonst könnte sich jede App dafür ausgeben.
fn share_service(fd: i32) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Some((pid, uid)) = lsys::peer(fd) else { return false };
    let exe = format!("/proc/{pid}/exe");
    std::fs::read_link(&exe).is_ok_and(|p| p.ends_with("usr/lib/xdg-desktop-portal-wlr")) && std::fs::metadata(&exe).is_ok_and(|m| m.uid() != uid)
}

/// Bild (und Zeiger) in den Puffer einer App schreiben
fn fill_buffer(b: &Buf, img: &Image, cursor: Option<(&Image, i32, i32)>) -> bool {
    let pool = b.pool.borrow();
    if (b.w, b.h) != (img.w, img.h) || b.offset + b.stride as usize * b.h as usize > pool.len {
        return false;
    }
    let put = |im: &Image, x: i32, y: i32| {
        for row in 0..im.h as usize {
            let src = &im.px[row * im.w as usize..(row + 1) * im.w as usize];
            unsafe {
                let dst = pool.ptr.add(b.offset + (y as usize + row) * b.stride as usize + x as usize * 4);
                std::ptr::copy_nonoverlapping(src.as_ptr() as *const u8, dst, src.len() * 4);
            }
        }
    };
    put(img, 0, 0);
    if let Some((cur, x, y)) = cursor {
        let r = Rect::new(x, y, cur.w, cur.h).intersect(&Rect::new(0, 0, img.w, img.h));
        if r.w > 0 && r.h > 0 {
            let mut part = img.crop(r);
            part.canvas().draw_image(cur, x - r.x, y - r.y, 1.0);
            put(&part, r.x, r.y);
        }
    }
    true
}

/// Nächster Punkt im Rechteck
fn inside(r: Rect, x: f32, y: f32) -> (f32, f32) {
    let (x0, y0) = (r.x as f32, r.y as f32);
    (x.clamp(x0, x0 + (r.w - 1).max(0) as f32), y.clamp(y0, y0 + (r.h - 1).max(0) as f32))
}

/// Pufferinhalt in ein eigenes Bild kopieren.
fn copy_buffer(b: &Buf, spare: Option<Image>) -> Option<Image> {
    let pool = b.pool.borrow();
    if b.offset + b.stride as usize * b.h as usize > pool.len {
        return None;
    }
    Some(copy_rows(unsafe { pool.ptr.add(b.offset) }, b.w, b.h, b.stride, b.opaque, spare))
}

/// `h` Zeilen ab `ptr` (der Aufrufer hat die Länge geprüft); `opaque`: Alpha ist bedeutungslos
fn copy_rows(ptr: *const u8, w: i32, h: i32, stride: i32, opaque: bool, spare: Option<Image>) -> Image {
    let mut im = spare.filter(|i| (i.w, i.h) == (w, h)).unwrap_or_else(|| Image::new(w, h));
    for y in 0..h as usize {
        let src = unsafe { ptr.add(y * stride as usize) as *const u32 };
        let row = unsafe { std::slice::from_raw_parts(src, w as usize) };
        let dst = &mut im.px[y * w as usize..(y + 1) * w as usize];
        if opaque {
            for (d, s) in dst.iter_mut().zip(row) {
                *d = s | 0xff00_0000;
            }
        } else {
            dst.copy_from_slice(row);
        }
    }
    im
}

/// Bild einer Oberfläche (Viewport-Quelle beachtet) an logischer Stelle zeichnen
fn draw_surface(s: &Surf, cv: &mut lucent_ui::canvas::Canvas, x: f32, y: f32, scale: f32) {
    let (Some(img), Some((lw, lh))) = (&s.img, s.logical()) else { return };
    let b = s.bscale.max(1) as f32;
    let cropped;
    let img = match s.src {
        Some((sx, sy, sw, sh)) => {
            let r = Rect::new((sx * b) as i32, (sy * b) as i32, (sw * b).round() as i32, (sh * b).round() as i32).intersect(&Rect::new(0, 0, img.w, img.h));
            if r.w <= 0 || r.h <= 0 {
                return;
            }
            let mut c = Image::new(r.w, r.h);
            c.canvas().copy_image(img, -r.x, -r.y);
            cropped = c;
            &cropped
        }
        None => img,
    };
    let dst = Rect::new((x * scale).round() as i32, (y * scale).round() as i32, (lw * scale).round() as i32, (lh * scale).round() as i32);
    if dst.w == img.w && dst.h == img.h {
        cv.draw_image(img, dst.x, dst.y, 1.0);
    } else {
        cv.draw_image_scaled(img, dst, 1.0);
    }
}

fn draw_children(c: &Client, sid: u32, cv: &mut lucent_ui::canvas::Canvas, ox: f32, oy: f32, scale: f32, depth: u32) {
    let Some(s) = c.surf(sid) else { return };
    if depth > 8 {
        return;
    }
    for &ch in &s.children {
        if let Some(cs) = c.surf(ch) {
            let (x, y) = (ox + cs.sub_pos.0 as f32, oy + cs.sub_pos.1 as f32);
            draw_surface(cs, cv, x, y, scale);
            draw_children(c, ch, cv, x, y, scale, depth + 1);
        }
    }
}

/// Oberfläche samt Unterflächen in physischen Pixeln zusammensetzen und auf die
/// Fenstergeometrie (logisch) zuschneiden.
fn compose(c: &Client, root: u32, scale: f32) -> Option<Rc<Image>> {
    let s = c.surf(root)?;
    let base = s.img.as_ref()?;
    let (lw, lh) = s.logical()?;
    let full = Rect::new(0, 0, lw.round() as i32, lh.round() as i32);
    let geo = s.geo.map(|g| g.intersect(&full)).filter(|g| g.w > 0 && g.h > 0).unwrap_or(full);
    let has_children = s.children.iter().any(|&ch| c.surf(ch).map(|x| x.img.is_some()).unwrap_or(false));
    let (pw, ph) = ((geo.w as f32 * scale).round() as i32, (geo.h as f32 * scale).round() as i32);
    if !has_children && geo == full && s.src.is_none() && base.w == pw && base.h == ph {
        return Some(base.clone());
    }
    let mut out = Image::new(pw.max(1), ph.max(1));
    {
        let mut cv = out.canvas();
        let (ox, oy) = (-geo.x as f32, -geo.y as f32);
        draw_surface(s, &mut cv, ox, oy, scale);
        draw_children(c, root, &mut cv, ox, oy, scale, 0);
    }
    Some(Rc::new(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Meldungen des Servers an die App: (Objekt, Ereignis, Werte)
    fn got(s: &mut Server, app: &mut Conn) -> Vec<(u32, u16, Vec<i32>)> {
        s.flush_all();
        app.fill();
        std::iter::from_fn(|| app.next()).map(|m| (m.obj, m.op, m.data.chunks(4).map(|b| i32::from_ne_bytes(b.try_into().unwrap())).collect())).collect()
    }

    fn ask(s: &mut Server, d: &mut Desktop, obj: u32, op: u16, a: Args) {
        s.request(0, Msg { obj, op, data: a.buf }, d, 0);
    }

    /// Alt+Tab: Die App hört „Alt los“, bevor sie den Fokus verliert, und danach nichts doppelt
    #[test]
    fn gehaltene_tasten_loslassen() {
        use std::os::fd::IntoRawFd;
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        for x in [&a, &b] {
            x.set_nonblocking(true).unwrap();
        }
        let mut s = Server::on(-1, 1280, 800, 60);
        let objs = [(1, Obj::Display), (2, Obj::Surface(Box::default())), (3, Obj::Keyboard)].into_iter().map(|(id, o)| (id, Ent { o, v: 4 })).collect();
        s.clients.push(Client { id: 1, conn: Conn::new(a.into_raw_fd()), objs, dead: false, share: false, next_server_id: SERVER_ID_START });
        s.windows.insert(7, (1, 2));
        let mut app = Conn::new(b.into_raw_fd());
        s.set_keyboard_focus(Some(7));
        s.key(7, 56, true);
        got(&mut s, &mut app);
        s.set_keyboard_focus(None);
        let m: Vec<_> = got(&mut s, &mut app).into_iter().filter(|m| m.0 == 3).collect();
        // Taste 56 los, keine Zusatztaste mehr, dann erst „verlassen“
        assert_eq!(m.iter().map(|m| m.1).collect::<Vec<_>>(), [3, 4, 2]);
        assert_eq!((&m[0].2[2..], m[1].2[1]), (&[56, 0][..], 0));
        // Zurück, während Alt noch gehalten wird: Loslassen ändert nur die Zusatztasten
        s.set_keyboard_focus(Some(7));
        got(&mut s, &mut app);
        s.key(7, 56, false);
        assert_eq!(got(&mut s, &mut app).iter().map(|m| (m.0, m.1)).collect::<Vec<_>>(), [(3, 4)]);
    }

    /// Beim Ziehen am Rand: nie mehr als eine offene Größe, und die letzte kommt immer an
    #[test]
    fn groesse_wartet_auf_die_app() {
        use std::os::fd::IntoRawFd;
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        for x in [&a, &b] {
            x.set_nonblocking(true).unwrap();
        }
        let mut s = Server::on(-1, 1280, 800, 60);
        let top = Surf { role: Role::Toplevel(Top { tl: 3, title: String::new(), app_id: String::new(), deco: None, deco_mode: 1, size: (0, 0), tile: Tile::Free, want_max: false, want_full: false }), xdg: Some(4), window: Some(7), ..Default::default() };
        let objs = [(1, Obj::Display), (2, Obj::Surface(Box::new(top)))].into_iter().map(|(id, o)| (id, Ent { o, v: 4 })).collect();
        s.clients.push(Client { id: 1, conn: Conn::new(a.into_raw_fd()), objs, dead: false, share: false, next_server_id: SERVER_ID_START });
        s.windows.insert(7, (1, 2));
        let mut app = Conn::new(b.into_raw_fd());
        // Breiten, die bei der App ankommen (xdg_toplevel.configure)
        let mut widths = |s: &mut Server| got(s, &mut app).into_iter().filter(|m| (m.0, m.1) == (3, 0)).map(|m| m.2[0]).collect::<Vec<_>>();
        for w in 0..50 {
            s.configure(7, 500 + w, 400, Tile::Free);
        }
        assert_eq!(widths(&mut s), [500]);
        assert!(s.resize_tick().is_some_and(|ms| ms <= ANSWER_MS as i32));
        s.answered(7);
        assert_eq!(widths(&mut s), [549]);
        s.answered(7);
        assert!(widths(&mut s).is_empty() && s.resize_tick().is_none());
        // Andocken wartet nicht
        s.configure(7, 600, 400, Tile::Free);
        s.configure(7, 640, 800, Tile::Left);
        assert_eq!(widths(&mut s), [600, 640]);
        // Antwortet die App nicht, geht es nach der Frist trotzdem weiter
        s.configure(7, 700, 800, Tile::Left);
        std::thread::sleep(std::time::Duration::from_millis(ANSWER_MS as u64 + 5));
        s.resize_tick();
        assert_eq!(widths(&mut s), [700]);
    }

    /// Bildschirm übertragen: erst fragen, dann Bild samt Zeiger, bei „Nein“ Schluss
    #[test]
    fn uebertragung() {
        use std::os::fd::IntoRawFd;
        let start = || {
            let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
            for x in [&a, &b] {
                x.set_nonblocking(true).unwrap();
            }
            let mut s = Server::on(-1, 8, 4, 60);
            let f = std::env::temp_dir().join(format!("lucent-teilen-{}-{:p}", std::process::id(), &s));
            let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&f).unwrap();
            file.set_len(8 * 4 * 4).unwrap();
            let _ = std::fs::remove_file(&f);
            let fd = file.into_raw_fd();
            let ptr = unsafe { lsys::mmap(128, pool_prot(true), lsys::MAP_SHARED, fd, 0) }.unwrap();
            let pool = Rc::new(RefCell::new(Pool { fd, ptr, len: 128 }));
            let mut objs = HashMap::new();
            for (id, o) in [(1, Obj::Display), (2, Obj::CapSource), (3, Obj::CapManager), (4, Obj::Buffer(Buf { pool: pool.clone(), offset: 0, w: 8, h: 4, stride: 32, opaque: true }))] {
                objs.insert(id, Ent { o, v: 1 });
            }
            s.clients.push(Client { id: 1, conn: Conn::new(a.into_raw_fd()), objs, dead: false, share: true, next_server_id: SERVER_ID_START });
            (s, Conn::new(b.into_raw_fd()), pool, Desktop::new(1280, 800, ""))
        };
        const SESSION: u32 = 10;
        let frame = |s: &mut Server, d: &mut Desktop, id: u32| {
            ask(s, d, SESSION, 0, Args::new().u(id));
            ask(s, d, id, 1, Args::new().u(4));
            ask(s, d, id, 3, Args::new());
        };
        let ops = |s: &mut Server, app: &mut Conn, id: u32| got(s, app).iter().filter(|m| m.0 == id).map(|m| m.1).collect::<Vec<_>>();
        let img = Image { w: 8, h: 4, px: vec![0xff11_2233; 32] };
        let cur = Image { w: 2, h: 2, px: vec![0xffff_ffff; 4] };

        let (mut s, mut app, pool, mut d) = start();
        ask(&mut s, &mut d, 3, 0, Args::new().u(SESSION).u(2).u(1));
        assert_eq!(ops(&mut s, &mut app, SESSION), [0, 1, 4]);
        assert!(!s.share_tick(&mut d, 0));
        // Ohne Antwort kein Bild
        frame(&mut s, &mut d, 11);
        assert!(s.share_tick(&mut d, 0) && !s.share_due(1000));
        s.share_answer(true, &mut d, 0);
        assert!(s.share_due(0));
        s.share_frame(&img, Some((&cur, 7, -1)), 0);
        assert_eq!(ops(&mut s, &mut app, 11), [0, 1, 2, 3]);
        let px = |i: usize| unsafe { *(pool.borrow().ptr as *const u32).add(i) };
        assert_eq!((px(0), px(6), px(7), px(15)), (0xff11_2233, 0xff11_2233, 0xffff_ffff, 0xff11_2233));
        // Das nächste erst, wenn sich etwas ändert, spätestens nach 250 ms
        frame(&mut s, &mut d, 12);
        assert!(!s.share_due(100) && s.share_due(250));
        s.cap_changed = true;
        assert!(s.share_due(100));
        // Ende: Erlaubnis gilt nicht weiter
        ask(&mut s, &mut d, SESSION, 1, Args::new());
        assert!(!s.share_due(1000) && !s.share_tick(&mut d, 0));

        // „Nein“: Bild abgelehnt, Übertragung beendet
        let (mut s, mut app, _pool, mut d) = start();
        ask(&mut s, &mut d, 3, 0, Args::new().u(SESSION).u(2).u(1));
        frame(&mut s, &mut d, 11);
        s.share_tick(&mut d, 0);
        got(&mut s, &mut app);
        s.share_answer(false, &mut d, 0);
        let m = got(&mut s, &mut app);
        assert_eq!(m.iter().map(|m| (m.0, m.1)).collect::<Vec<_>>(), [(11, 4), (SESSION, 5)]);

        // Andere Programme sehen die Schnittstelle nicht
        assert!(!globals(false, true).any(|g| g.1.contains("capture")));
        assert!(!share_service(-1));
    }

    /// GPU-Puffer: Rückmeldung zur Karte, Anlegen, direkt zeigen, Rückgabe erst nach dem Wechsel
    #[test]
    fn gpu_puffer() {
        use std::os::fd::IntoRawFd;
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        for x in [&a, &b] {
            x.set_nonblocking(true).unwrap();
        }
        let mut s = Server::on(-1, 1280, 800, 60);
        let mut d = Desktop::new(1280, 800, "/nicht/da");
        const KACHEL: u64 = 0x0200_0000_0008_2405;
        // Hilfsprogramm, das nie antwortet: Zustand von Hand
        let card = gpu::Card { node: "x".into(), dev: 0xe280, modifiers: vec![KACHEL, 0] };
        let mut g = Gpu::start(vec!["/bin/sh".into(), "-c".into(), "sleep 5".into()], card);
        assert!(!s.gpu_ready());
        g.state = gpu::State::Ready;
        g.modifiers = vec![KACHEL, 0];
        s.gpu = Some(g);
        s.scan = true;
        let mut objs = HashMap::new();
        for (id, o) in [(1, Obj::Display), (2, Obj::DmaManager), (3, Obj::Surface(Box::default())), (4, Obj::Registry)] {
            objs.insert(id, Ent { o, v: 4 });
        }
        s.clients.push(Client { id: 1, conn: Conn::new(a.into_raw_fd()), objs, dead: false, share: false, next_server_id: SERVER_ID_START });
        let mut app = Conn::new(b.into_raw_fd());
        ask(&mut s, &mut d, 2, 2, Args::new().u(5));
        let m = got(&mut s, &mut app);
        assert_eq!(m.iter().map(|m| (m.0, m.1)).collect::<Vec<_>>(), [(5, 1), (5, 2), (5, 4), (5, 6), (5, 5), (5, 3), (5, 0)]);
        // 2 Formate mal 2 Modifier, je 16 Bytes; Gerätenummer als Feld aus 8 Bytes
        assert_eq!((m[0].2[0], &m[1].2[..2]), (64, &[8, 0xe280][..]));

        let null = || std::fs::File::open("/dev/null").unwrap().into_raw_fd();
        let create = |s: &mut Server, d: &mut Desktop, app: &mut Conn, id: u32, modifier: u64, op: u16| {
            ask(s, d, 2, 1, Args::new().u(id));
            // Deskriptor kommt wie im echten Betrieb über den Socket
            app.send_fds(0, 0, Args::new(), &[null()]);
            app.flush();
            s.clients[0].conn.fill();
            while s.clients[0].conn.next().is_some() {}
            ask(s, d, id, 1, Args::new().u(0).u(0).u(5120).u((modifier >> 32) as u32).u(modifier as u32));
            let a = if op == 3 { Args::new().u(id + 100) } else { Args::new() };
            ask(s, d, id, op, a.i(1280).i(800).u(lucent_gpu::XRGB).u(0));
        };
        create(&mut s, &mut d, &mut app, 10, KACHEL, 3);
        create(&mut s, &mut d, &mut app, 11, 0, 3);
        // Unbekannte Kachelart: ablehnen, die App lebt weiter
        create(&mut s, &mut d, &mut app, 12, 99, 2);
        assert_eq!(got(&mut s, &mut app).iter().map(|m| (m.0, m.1)).collect::<Vec<_>>(), [(12, 1)]);

        // Vollbildfenster, das allein zu sehen ist
        let w = d.add_window("Spiel", "spiel", 1280, 800, true, 0);
        d.set_full(w, true);
        let mut i = Image::new(1280, 800);
        i.px.fill(0xff00_0000);
        d.set_content(w, i);
        d.finish_animations();
        s.clients[0].surf_mut(3).unwrap().window = Some(w);
        s.windows.insert(w, (1, 3));
        let t = 10_000;
        let commit = |s: &mut Server, d: &mut Desktop, buf: u32| {
            s.clients[0].surf_mut(3).unwrap().p_buf = Some(buf);
            s.commit(0, 3, d, t);
        };
        commit(&mut s, &mut d, 110);
        let on_screen = d.direct_scan(t).unwrap();
        assert_eq!((on_screen.dma.modifier, d.stale_scan(t)), (KACHEL, None));
        // Zweites Bild: Das erste ist noch auf dem Bildschirm und bleibt belegt
        commit(&mut s, &mut d, 111);
        assert!(got(&mut s, &mut app).is_empty());
        drop(on_screen);
        assert_eq!(got(&mut s, &mut app).iter().map(|m| (m.0, m.1)).collect::<Vec<_>>(), [(110, 0)]);
        // Übertragung braucht die Pixel: Bild anfordern, altes stehen lassen, nicht ewig
        d.no_scan = true;
        assert!(d.direct_scan(t).is_none() && s.waits_for_image(&mut d, t));
        assert_eq!(s.gpu.as_ref().unwrap().jobs.len(), 1);
        assert!(!s.waits_for_image(&mut d, t + 300) && d.stale_scan(t).is_none());
        // Bildrückruf erst, wenn das Bild gelesen ist
        s.clients[0].surf_mut(3).unwrap().frames.push(50);
        assert!(!s.has_pending_frames());
        // Fertig gelesen: Bild landet im Fenster, der Puffer gehört noch der Oberfläche
        let job = s.gpu.as_mut().unwrap().jobs.remove(0);
        s.gpu_done(job, true, &mut d, t);
        assert!(s.has_pending_frames() && d.direct(t).is_some());
        // Puffer gelöscht und Nummer neu vergeben: keine Rückgabe an den falschen
        ask(&mut s, &mut d, 111, 0, Args::new());
        create(&mut s, &mut d, &mut app, 11, 0, 3);
        s.clients[0].surf_mut(3).unwrap().dma = None;
        assert!(!got(&mut s, &mut app).iter().any(|m| m.0 == 111 && m.1 == 0));
    }

    /// Dateien ziehen: Angebot vor dem Betreten, Abholen erst nach dem Ablegen, dann fertig
    #[test]
    fn ziehen_und_ablegen() {
        use std::os::fd::IntoRawFd;
        let mut s = Server::on(-1, 1280, 800, 60);
        let mut d = Desktop::new(1280, 800, "");
        let mut apps = Vec::new();
        for id in [1u32, 2] {
            let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
            for x in [&a, &b] {
                x.set_nonblocking(true).unwrap();
            }
            let mut objs = HashMap::new();
            for (n, o) in [(1, Obj::Display), (3, Obj::Surface(Box::default())), (4, Obj::DataManager), (5, Obj::DataDevice), (6, Obj::Pointer)] {
                objs.insert(n, Ent { o, v: 3 });
            }
            s.clients.push(Client { id, conn: Conn::new(a.into_raw_fd()), objs, dead: false, share: false, next_server_id: SERVER_ID_START });
            s.windows.insert(id * 10, (id, 3));
            apps.push(Conn::new(b.into_raw_fd()));
        }
        let (mut from, mut to) = (apps.remove(0), apps.remove(0));
        let ops = |m: Vec<(u32, u16, Vec<i32>)>| m.into_iter().map(|m| (m.0, m.1)).collect::<Vec<_>>();
        const SRC: u32 = 7;
        const OFFER: u32 = SERVER_ID_START;
        let source = |s: &mut Server, d: &mut Desktop| {
            ask(s, d, 4, 0, Args::new().u(SRC));
            ask(s, d, SRC, 0, Args::new().s("text/uri-list"));
            ask(s, d, SRC, 2, Args::new().u(1));
            ask(s, d, 5, 0, Args::new().u(SRC).u(3).u(0).u(1));
        };
        // Ohne gedrückte Taste beginnt nichts
        source(&mut s, &mut d);
        assert!(s.drag.is_none() && ops(got(&mut s, &mut from)) == [(SRC, 2)]);
        ask(&mut s, &mut d, SRC, 1, Args::new());

        s.motion(10, 5.0, 5.0);
        s.button(10, 0x110, true);
        source(&mut s, &mut d);
        got(&mut s, &mut from);
        s.motion(20, 5.0, 6.0);
        // data_offer, Typ, erlaubte Aktionen, enter – und keine Zeigerereignisse
        assert_eq!(ops(got(&mut s, &mut to)), [(5, 0), (OFFER, 0), (OFFER, 1), (5, 1)]);
        let to_app = |s: &mut Server, d: &mut Desktop, op: u16, a: Args| s.request(1, Msg { obj: OFFER, op, data: a.buf }, d, 0);
        to_app(&mut s, &mut d, 0, Args::new().u(1).s("text/uri-list"));
        to_app(&mut s, &mut d, 4, Args::new().u(3).u(2));
        // Verschieben gewünscht, erlaubt ist nur Kopieren
        assert_eq!(got(&mut s, &mut to), [(OFFER, 2, vec![1])]);
        got(&mut s, &mut from);
        s.button(10, 0x110, false);
        assert_eq!(ops(got(&mut s, &mut to)), [(5, 4)]);
        // Abgelegt, aber noch nicht fertig: Die Quelle muss die Daten noch haben
        assert_eq!(ops(got(&mut s, &mut from)), [(SRC, 3)]);
        to_app(&mut s, &mut d, 3, Args::new());
        assert_eq!(ops(got(&mut s, &mut from)), [(SRC, 4)]);

        // Ziel nimmt nichts: abgebrochen, kein drop
        ask(&mut s, &mut d, SRC, 1, Args::new());
        s.motion(10, 5.0, 5.0);
        s.button(10, 0x110, true);
        source(&mut s, &mut d);
        s.motion(20, 5.0, 6.0);
        got(&mut s, &mut to);
        got(&mut s, &mut from);
        s.button(10, 0x110, false);
        assert_eq!(ops(got(&mut s, &mut to)), [(5, 2)]);
        assert_eq!(ops(got(&mut s, &mut from)).last(), Some(&(SRC, 2)));
        assert!(s.drag.is_none() && s.dropped.is_empty());
    }

    #[test]
    fn maussperre() {
        use std::os::fd::IntoRawFd;
        const POINTER: u32 = 6;
        const REL: u32 = 7;
        const LOCK: u32 = 8;
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        for x in [&a, &b] {
            x.set_nonblocking(true).unwrap();
        }
        let mut app = Conn::new(b.into_raw_fd());
        let mut d = Desktop::new(1280, 800, "");
        let mut s = Server::on(-1, 1280, 800, 60);
        let win = d.add_window("Spiel", "spiel", 400, 300, false, 0);
        d.finish_animations();
        let mut objs = HashMap::new();
        for (id, o) in [(1, Obj::Display), (2, Obj::Surface(Box::default())), (3, Obj::Seat), (4, Obj::RelManager), (5, Obj::Constraints), (POINTER, Obj::Pointer)] {
            objs.insert(id, Ent { o, v: 7 });
        }
        s.clients.push(Client { id: 1, conn: Conn::new(a.into_raw_fd()), objs, dead: false, share: false, next_server_id: SERVER_ID_START });
        s.windows.insert(win, (1, 2));
        s.keyboard_focus = Some(win);
        ask(&mut s, &mut d, 4, 1, Args::new().u(REL).u(POINTER));

        let body = d.body_of(win).unwrap();
        d.pointer_motion(body.x as f32 + 50.0, body.y as f32 + 50.0);
        s.motion(win, 50.0, 50.0);
        got(&mut s, &mut app);

        // Ohne Sperre: Bewegung und neue Stelle in einer Meldung
        s.moved_by(3.0, 0.0, 2.0, 0.0);
        assert!(!s.locked_motion());
        s.motion(win, 53.0, 50.0);
        assert_eq!(got(&mut s, &mut app).iter().map(|m| (m.0, m.1)).collect::<Vec<_>>(), [(REL, 0), (POINTER, 2), (POINTER, 5)]);

        // Dauerhaft sperren: der Zeiger steht, nur die Bewegung kommt an (24.8-Festkomma)
        ask(&mut s, &mut d, 5, 1, Args::new().u(LOCK).u(2).u(POINTER).u(0).u(2));
        s.sync_hold(&d);
        assert_eq!(got(&mut s, &mut app), [(LOCK, 0, vec![])]);
        s.moved_by(5000.0, -4.0, 2500.0, -2.0);
        assert!(s.locked_motion());
        let m = got(&mut s, &mut app);
        assert_eq!((m[0].0, m[0].1, &m[0].2[2..]), (REL, 0, &[5000 * 256, -4 * 256, 2500 * 256, -2 * 256][..]));
        assert_eq!((m.len(), m[1].0, m[1].1), (2, POINTER, 5));

        // Bildschirmfoto davor: frei; danach wieder gesperrt
        d.shot_begin(0);
        s.sync_hold(&d);
        assert!(!s.locked_motion());
        assert_eq!(got(&mut s, &mut app), [(LOCK, 1, vec![])]);
        d.key(1, true, 0);
        d.key(1, false, 0);
        s.sync_hold(&d);
        assert_eq!(got(&mut s, &mut app), [(LOCK, 0, vec![])]);

        // Anderes Fenster vorn: frei
        let other = d.add_window("Anderes", "anderes", 100, 100, false, 0);
        s.sync_hold(&d);
        assert_eq!(got(&mut s, &mut app), [(LOCK, 1, vec![])]);
        d.remove_window(other, 0);
        d.finish_animations();
        s.sync_hold(&d);
        assert_eq!(got(&mut s, &mut app), [(LOCK, 0, vec![])]);

        // Spiel gibt frei und nennt die Stelle für den Zeiger
        ask(&mut s, &mut d, LOCK, 1, Args::new().fixed(200.0).fixed(150.0));
        ask(&mut s, &mut d, LOCK, 0, Args::new());
        assert_eq!(s.take_warp(), Some((body.x as f32 + 200.0, body.y as f32 + 150.0)));
        s.sync_hold(&d);
        assert!(!s.locked_motion());

        // Nur im Fenster halten, einmalig: am Rand ist Schluss, nach dem Freigeben vorbei
        got(&mut s, &mut app);
        ask(&mut s, &mut d, 5, 2, Args::new().u(LOCK).u(2).u(POINTER).u(0).u(1));
        s.sync_hold(&d);
        assert_eq!(got(&mut s, &mut app), [(LOCK, 0, vec![])]);
        assert!(!s.locked_motion());
        assert_eq!(s.confine(&d, -50.0, 5000.0), (body.x as f32, (body.bottom() - 1) as f32));
        d.shot_begin(0);
        s.sync_hold(&d);
        d.key(1, true, 0);
        s.sync_hold(&d);
        assert_eq!(got(&mut s, &mut app), [(LOCK, 1, vec![])]);
        assert_eq!(s.confine(&d, -50.0, 5000.0), (-50.0, 5000.0));
    }

    #[test]
    fn popup_position() {
        // Menü unter einem Knopf (Anker unten-links, Schwerkraft unten-rechts)
        let p = Pos { w: 200, h: 300, ar: Rect::new(10, 20, 80, 30), anchor: 6, gravity: 8, adjust: 0, ox: 0, oy: 2 };
        assert_eq!(p.place(false, false), Rect::new(10, 52, 200, 300));
        // umgeklappt: über dem Knopf
        assert_eq!(p.place(false, true), Rect::new(10, 20 - 300 + 2, 200, 300));
        // zentriert
        let c = Pos { w: 100, h: 50, ar: Rect::new(0, 0, 200, 100), anchor: 0, gravity: 0, ..Default::default() };
        assert_eq!(c.place(false, false), Rect::new(50, 25, 100, 50));
    }
}
