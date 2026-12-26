//! X11-Fenstermanager für Xwayland im „rootless“-Betrieb.
//!
//! Jedes X11-Fenster (Steam, ältere Programme aus dem Arch-Container) wird ein eigenes
//! LucentOS-Fenster. Xwayland ist dabei ein gewöhnlicher Wayland-Client der Shell; über
//! eine zweite Verbindung (`-wm FD`) spricht dieser Fenstermanager das X11-Protokoll:
//! er nimmt Fenster an (MapRequest), liest Titel und Art, setzt Fokus und Position und
//! erfährt per WL_SURFACE_ID, welche Wayland-Oberfläche zu welchem X-Fenster gehört.
//!
//! Nur der kleine Teil des Protokolls, den ein Fenstermanager braucht, ohne Bibliothek.

use std::collections::{HashMap, HashSet, VecDeque};

/// Was der Fenstermanager der Shell meldet
#[derive(Debug, Clone, PartialEq)]
pub enum XEvent {
    /// X-Fenster gehört zur Wayland-Oberfläche (Objekt-ID im Xwayland-Client)
    Surface(u32, u32),
    /// Fenster verschwunden (abgebildet oder zerstört)
    Gone(u32),
    /// Titel geändert
    Title(u32),
    /// Das Fenster hat ein eigenes Symbol (steht in `XWin::icon`)
    Icon(u32),
    /// Lage eines freien Fensters (Menü, Tooltip) geändert
    Moved(u32),
    /// Fenster will verschoben (8) oder in der Größe geändert werden (0–7, X11-Richtungen)
    MoveResize(u32, u32),
    /// maximiert an (true) oder aus
    Maximize(u32, bool),
    /// Vollbild an (true) oder aus
    Fullscreen(u32, bool),
    /// Programm will sich minimieren (WM_CHANGE_STATE → Iconic)
    Minimize(u32),
}

/// Art eines X-Fensters
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Normal,
    Dialog,
    /// Menü, Tooltip, Aufklappliste, Benachrichtigung …: ohne Rahmen an fester Stelle
    Popup,
}

#[derive(Clone)]
pub struct XWin {
    pub override_redirect: bool,
    pub mapped: bool,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub title: String,
    pub class: String,
    /// _MOTIF_WM_HINTS: ohne Rahmen gewünscht (Steam zeichnet seinen eigenen)
    pub no_border: bool,
    pub transient_for: u32,
    /// Vollbild schon vor dem ersten Anzeigen gewünscht (_NET_WM_STATE)
    pub want_full: bool,
    /// Ausdrücklich per Nachricht verlangt: Eine ältere Antwort auf die Eigenschaft zählt nicht mehr
    told_full: bool,
    pub kind: Kind,
    delete_window: bool,
    pub icon: Option<std::rc::Rc<lucent_ui::Image>>,
}

impl XWin {
    /// Ohne Rahmen an fester Stelle (statt als normales Fenster)
    pub fn is_popup(&self) -> bool {
        self.override_redirect || self.kind == Kind::Popup
    }
}

/// Wartende Antworten (nach Folgenummer)
enum Pending {
    Setup,
    Atom(usize),
    Composite,
    Prop(u32, u32),
}

const ATOMS: &[&str] = &[
    "WL_SURFACE_ID",
    "WM_PROTOCOLS",
    "WM_DELETE_WINDOW",
    "WM_TAKE_FOCUS",
    "WM_STATE",
    "WM_NAME",
    "WM_CLASS",
    "WM_TRANSIENT_FOR",
    "_NET_WM_NAME",
    "UTF8_STRING",
    "_NET_SUPPORTED",
    "_NET_SUPPORTING_WM_CHECK",
    "_NET_ACTIVE_WINDOW",
    "_NET_WM_STATE",
    "_NET_WM_STATE_FULLSCREEN",
    "_NET_WM_STATE_MAXIMIZED_VERT",
    "_NET_WM_STATE_MAXIMIZED_HORZ",
    "_NET_WM_STATE_HIDDEN",
    "_NET_WM_MOVERESIZE",
    "_NET_WM_WINDOW_TYPE",
    "_NET_WM_WINDOW_TYPE_NORMAL",
    "_NET_WM_WINDOW_TYPE_DIALOG",
    "_NET_WM_WINDOW_TYPE_MENU",
    "_NET_WM_WINDOW_TYPE_DROPDOWN_MENU",
    "_NET_WM_WINDOW_TYPE_POPUP_MENU",
    "_NET_WM_WINDOW_TYPE_TOOLTIP",
    "_NET_WM_WINDOW_TYPE_NOTIFICATION",
    "_NET_WM_WINDOW_TYPE_COMBO",
    "_NET_WM_WINDOW_TYPE_DND",
    "_NET_WM_WINDOW_TYPE_SPLASH",
    "_NET_WM_WINDOW_TYPE_UTILITY",
    "_MOTIF_WM_HINTS",
    "WM_CHANGE_STATE",
    "_NET_WM_ICON",
    "WM_S0",
    "_NET_WM_CM_S0",
];

fn a(name: &str) -> usize {
    ATOMS.iter().position(|n| *n == name).expect("Atom fehlt in ATOMS")
}

// Ereignismasken
const SUBSTRUCTURE_NOTIFY: u32 = 0x80000;
const SUBSTRUCTURE_REDIRECT: u32 = 0x100000;
const FOCUS_CHANGE: u32 = 0x200000;
const PROPERTY_CHANGE: u32 = 0x400000;
const CW_EVENT_MASK: u32 = 0x800;

// Eingebaute Atome
const ATOM_ATOM: u32 = 4;
const ATOM_WINDOW: u32 = 33;

pub struct Xwm {
    pub fd: i32,
    out: Vec<u8>,
    inp: Vec<u8>,
    seq: u16,
    pending: VecDeque<(u16, Pending)>,
    atoms: Vec<u32>,
    /// Bereit: Verbindung steht, Atome bekannt
    ready: bool,
    root: u32,
    id_base: u32,
    id_next: u32,
    check_win: u32,
    composite: u8,
    pub windows: HashMap<u32, XWin>,
    pub events: Vec<XEvent>,
    pub dead: bool,
    focused: u32,
    /// Fenster, die gerade maximiert sind (für _NET_WM_STATE)
    maxed: HashSet<u32>,
    full: HashSet<u32>,
    /// Minimiert, und das Programm weiß es (WM_STATE Iconic)
    iconic: HashSet<u32>,
    /// Ein Fenster kam (wieder) hinzu und liegt bei X jetzt oben: Reihenfolge neu melden
    pub restack_due: bool,
}

impl Xwm {
    /// Verbindung über ein schon verbundenes Socket (Xwayland -wm FD) aufbauen
    pub fn new(fd: i32) -> Xwm {
        let mut x = Xwm {
            fd,
            out: Vec::new(),
            inp: Vec::new(),
            seq: 0,
            pending: VecDeque::new(),
            atoms: vec![0; ATOMS.len()],
            ready: false,
            root: 0,
            id_base: 0,
            id_next: 1,
            check_win: 0,
            composite: 0,
            windows: HashMap::new(),
            events: Vec::new(),
            dead: false,
            focused: 0,
            maxed: HashSet::new(),
            full: HashSet::new(),
            iconic: HashSet::new(),
            restack_due: false,
        };
        // Verbindungsaufbau: Little Endian, Protokoll 11.0, ohne Anmeldung
        x.out.extend_from_slice(&[b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        x.pending.push_back((0, Pending::Setup));
        x
    }

    fn atom(&self, name: &str) -> u32 {
        self.atoms[a(name)]
    }

    pub fn wants_write(&self) -> bool {
        !self.out.is_empty()
    }

    // ------------------------------------------------------------------ Anfragen

    fn req(&mut self, op: u8, data: u8, body: &[u8], reply: Option<Pending>) {
        let len = (4 + body.len()).div_ceil(4);
        self.out.push(op);
        self.out.push(data);
        self.out.extend_from_slice(&(len as u16).to_le_bytes());
        self.out.extend_from_slice(body);
        while self.out.len() % 4 != 0 {
            self.out.push(0);
        }
        self.seq = self.seq.wrapping_add(1);
        if let Some(p) = reply {
            self.pending.push_back((self.seq, p));
        }
    }

    fn new_id(&mut self) -> u32 {
        let id = self.id_base | self.id_next;
        self.id_next += 1;
        id
    }

    fn change_attrs(&mut self, win: u32, mask: u32, values: &[u32]) {
        let mut b = Vec::new();
        b.extend_from_slice(&win.to_le_bytes());
        b.extend_from_slice(&mask.to_le_bytes());
        for v in values {
            b.extend_from_slice(&v.to_le_bytes());
        }
        self.req(2, 0, &b, None);
    }

    fn change_prop(&mut self, win: u32, prop: u32, ty: u32, values: &[u32]) {
        let mut b = Vec::new();
        for v in [win, prop, ty] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&[32, 0, 0, 0]);
        b.extend_from_slice(&(values.len() as u32).to_le_bytes());
        for v in values {
            b.extend_from_slice(&v.to_le_bytes());
        }
        self.req(18, 0, &b, None);
    }

    fn get_prop(&mut self, win: u32, prop: u32) {
        // Symbole liegen in mehreren Größen hintereinander: bis 2 MB, alles andere ist kurz
        let words = if prop == self.atom("_NET_WM_ICON") { 1 << 19 } else { 2048 };
        let mut b = Vec::new();
        for v in [win, prop, 0, 0, words] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        self.req(20, 0, &b, Some(Pending::Prop(win, prop)));
    }

    fn map(&mut self, win: u32) {
        self.req(8, 0, &win.to_le_bytes(), None);
    }

    /// ConfigureWindow mit Maske (x 1, y 2, Breite 4, Höhe 8, Rand 16)
    fn configure_raw(&mut self, win: u32, mask: u16, values: &[i32]) {
        let mut b = Vec::new();
        b.extend_from_slice(&win.to_le_bytes());
        b.extend_from_slice(&mask.to_le_bytes());
        b.extend_from_slice(&[0, 0]);
        for v in values {
            b.extend_from_slice(&v.to_le_bytes());
        }
        self.req(12, 0, &b, None);
    }

    fn send_client_message(&mut self, win: u32, ty: u32, data: [u32; 5]) {
        let mut ev = [0u8; 32];
        ev[0] = 33;
        ev[1] = 32;
        ev[4..8].copy_from_slice(&win.to_le_bytes());
        ev[8..12].copy_from_slice(&ty.to_le_bytes());
        for (i, d) in data.iter().enumerate() {
            ev[12 + i * 4..16 + i * 4].copy_from_slice(&d.to_le_bytes());
        }
        let mut b = Vec::new();
        b.extend_from_slice(&win.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&ev);
        self.req(25, 0, &b, None);
    }

    fn set_wm_state(&mut self, win: u32, state: u32) {
        let ws = self.atom("WM_STATE");
        self.change_prop(win, ws, ws, &[state, 0]);
    }

    // ------------------------------------------------------------------ Befehle der Shell

    /// Fenster an diese Stelle und in diese Größe (X11-Koordinaten = logische Pixel)
    pub fn configure(&mut self, win: u32, x: i32, y: i32, w: i32, h: i32) {
        let Some(xw) = self.windows.get_mut(&win) else { return };
        let (w, h) = (w.max(1), h.max(1));
        if (xw.x, xw.y, xw.w, xw.h) == (x, y, w, h) {
            return;
        }
        xw.x = x;
        xw.y = y;
        xw.w = w;
        xw.h = h;
        self.configure_raw(win, 1 | 2 | 4 | 8 | 16, &[x, y, w, h, 0]);
    }

    /// Nur verschieben (Fenster wurde in der Shell bewegt)
    pub fn move_to(&mut self, win: u32, x: i32, y: i32) {
        let Some(xw) = self.windows.get_mut(&win) else { return };
        if (xw.x, xw.y) == (x, y) {
            return;
        }
        xw.x = x;
        xw.y = y;
        self.configure_raw(win, 1 | 2, &[x, y]);
    }

    /// Reihenfolge der Fenster von unten nach oben (ConfigureWindow mit Nachbar und „Above“).
    /// Menüs (override-redirect) bleiben, wo sie sind: Die Fenster werden nur untereinander geordnet.
    pub fn restack(&mut self, order: &[u32]) {
        if !self.ready {
            return;
        }
        let known: Vec<u32> = order.iter().copied().filter(|w| self.windows.get(w).is_some_and(|xw| !xw.override_redirect)).collect();
        for pair in known.windows(2) {
            // Maske: Nachbar 32, Stapelmodus 64 (0 = Above)
            self.configure_raw(pair[1], 32 | 64, &[pair[0] as i32, 0]);
        }
    }

    /// Maximiert- und Vollbild-Zustand ins Fenster schreiben (die App richtet sich danach)
    pub fn set_state(&mut self, win: u32, maxed: bool, full: bool) {
        if !self.ready || !self.windows.contains_key(&win) || (self.maxed.contains(&win), self.full.contains(&win)) == (maxed, full) {
            return;
        }
        for (set, on) in [(&mut self.maxed, maxed), (&mut self.full, full)] {
            if on {
                set.insert(win);
            } else {
                set.remove(&win);
            }
        }
        self.write_state(win);
    }

    fn write_state(&mut self, win: u32) {
        let mut names = Vec::new();
        if self.maxed.contains(&win) {
            names.extend(["_NET_WM_STATE_MAXIMIZED_VERT", "_NET_WM_STATE_MAXIMIZED_HORZ"]);
        }
        if self.full.contains(&win) {
            names.push("_NET_WM_STATE_FULLSCREEN");
        }
        if self.iconic.contains(&win) {
            names.push("_NET_WM_STATE_HIDDEN");
        }
        let vals: Vec<u32> = names.iter().map(|n| self.atom(n)).collect();
        let prop = self.atom("_NET_WM_STATE");
        self.change_prop(win, prop, ATOM_ATOM, &vals);
    }

    /// Minimiert oder wieder da. Viele Spiele (Wine, Proton) minimieren sich selbst, sobald man
    /// zu einer anderen App wechselt, und nehmen erst wieder Eingaben an, wenn WM_STATE von
    /// Iconic (3) auf Normal (1) geht.
    pub fn set_iconic(&mut self, win: u32, on: bool) {
        if !self.ready || !self.windows.contains_key(&win) || self.iconic.contains(&win) == on {
            return;
        }
        if on {
            self.iconic.insert(win);
        } else {
            self.iconic.remove(&win);
        }
        self.set_wm_state(win, if on { 3 } else { 1 });
        self.write_state(win);
    }

    /// Tastaturfokus (0 = keins)
    pub fn focus(&mut self, win: u32) {
        if !self.ready || self.focused == win {
            return;
        }
        self.focused = win;
        // Zuerst: Ein minimiertes Programm lehnt den Fokus ab
        self.set_iconic(win, false);
        let active = self.atom("_NET_ACTIVE_WINDOW");
        let root = self.root;
        self.change_prop(root, active, ATOM_WINDOW, &[win]);
        if win == 0 {
            // PointerRoot abwählen: Fokus ins Leere
            let mut b = Vec::new();
            b.extend_from_slice(&0u32.to_le_bytes());
            b.extend_from_slice(&0u32.to_le_bytes());
            self.req(42, 0, &b, None);
            return;
        }
        let mut b = Vec::new();
        b.extend_from_slice(&win.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        self.req(42, 2, &b, None);
        let (proto, take) = (self.atom("WM_PROTOCOLS"), self.atom("WM_TAKE_FOCUS"));
        self.send_client_message(win, proto, [take, 0, 0, 0, 0]);
    }

    /// Fenster schließen: höflich (WM_DELETE_WINDOW), sonst den Client trennen
    pub fn close(&mut self, win: u32) {
        let Some(xw) = self.windows.get(&win) else { return };
        if xw.delete_window {
            let (proto, del) = (self.atom("WM_PROTOCOLS"), self.atom("WM_DELETE_WINDOW"));
            self.send_client_message(win, proto, [del, 0, 0, 0, 0]);
        } else {
            self.req(113, 0, &win.to_le_bytes(), None);
        }
    }

    // ------------------------------------------------------------------ Ein- und Ausgabe

    /// Ausstehendes schreiben; false = Verbindung weg
    pub fn flush(&mut self) -> bool {
        while !self.out.is_empty() {
            match lsys::write(self.fd, &self.out) {
                Ok(n) if n > 0 => {
                    self.out.drain(..n);
                }
                Err(e) if e == lsys::Errno::EAGAIN => return true,
                _ => {
                    self.dead = true;
                    return false;
                }
            }
        }
        true
    }

    /// Lesen und alles Angekommene verarbeiten
    pub fn read(&mut self) {
        let mut buf = [0u8; 8192];
        loop {
            match lsys::read(self.fd, &mut buf) {
                Ok(0) => {
                    self.dead = true;
                    break;
                }
                Ok(n) => self.inp.extend_from_slice(&buf[..n]),
                Err(e) if e == lsys::Errno::EAGAIN => break,
                Err(_) => {
                    self.dead = true;
                    break;
                }
            }
        }
        self.process();
    }

    fn process(&mut self) {
        loop {
            if !self.ready && self.root == 0 {
                // Antwort auf den Verbindungsaufbau
                if self.inp.len() < 8 {
                    return;
                }
                let total = 8 + u16le(&self.inp, 6) as usize * 4;
                if self.inp.len() < total {
                    return;
                }
                let msg: Vec<u8> = self.inp.drain(..total).collect();
                self.pending.pop_front();
                if msg[0] != 1 {
                    eprintln!("lucent-shell: Xwayland lehnt den Fenstermanager ab");
                    self.dead = true;
                    return;
                }
                self.setup(&msg);
                continue;
            }
            if self.inp.len() < 32 {
                return;
            }
            let total = if self.inp[0] == 1 { 32 + u32le(&self.inp, 4) as usize * 4 } else { 32 };
            if self.inp.len() < total {
                return;
            }
            let msg: Vec<u8> = self.inp.drain(..total).collect();
            match msg[0] {
                0 => {
                    // Fehler: zugehörige Anfrage mit Antwort verwerfen
                    let seq = u16le(&msg, 2);
                    if std::env::var_os("LUCENT_XDEBUG").is_some() {
                        eprintln!("xwm: X-Fehler {} bei Anfrage {}.{} (Folge {seq})", msg[1], msg[10], u16le(&msg, 8));
                    }
                    self.drop_pending(seq);
                }
                1 => {
                    let seq = u16le(&msg, 2);
                    if let Some(p) = self.take_pending(seq) {
                        self.reply(p, &msg);
                    }
                }
                _ => self.event(&msg),
            }
        }
    }

    fn take_pending(&mut self, seq: u16) -> Option<Pending> {
        // Ältere Einträge ohne Antwort (nach Fehlern) überspringen
        while let Some((s, _)) = self.pending.front() {
            if *s == seq {
                return self.pending.pop_front().map(|(_, p)| p);
            }
            if seq.wrapping_sub(*s) < 0x8000 {
                self.pending.pop_front();
            } else {
                return None;
            }
        }
        None
    }

    fn drop_pending(&mut self, seq: u16) {
        if self.pending.front().is_some_and(|(s, _)| *s == seq) {
            self.pending.pop_front();
            self.after_atoms();
        }
    }

    fn setup(&mut self, m: &[u8]) {
        self.id_base = u32le(m, 12);
        let vendor_len = u16le(m, 24) as usize;
        let formats = m[29] as usize;
        let screen = 40 + vendor_len.div_ceil(4) * 4 + formats * 8;
        if m.len() < screen + 40 {
            self.dead = true;
            return;
        }
        self.root = u32le(m, screen);
        for (i, name) in ATOMS.iter().enumerate() {
            let mut b = Vec::new();
            b.extend_from_slice(&(name.len() as u16).to_le_bytes());
            b.extend_from_slice(&[0, 0]);
            b.extend_from_slice(name.as_bytes());
            self.req(16, 0, &b, Some(Pending::Atom(i)));
        }
        // Composite: alle Fenster in eigene Puffer (Xwayland braucht das im rootless-Betrieb)
        let mut b = Vec::new();
        b.extend_from_slice(&9u16.to_le_bytes());
        b.extend_from_slice(&[0, 0]);
        b.extend_from_slice(b"Composite");
        self.req(98, 0, &b, Some(Pending::Composite));
    }

    fn reply(&mut self, p: Pending, m: &[u8]) {
        match p {
            Pending::Setup => {}
            Pending::Atom(i) => {
                self.atoms[i] = u32le(m, 8);
                self.after_atoms();
            }
            Pending::Composite => {
                if m[8] != 0 {
                    self.composite = m[9];
                }
                self.after_atoms();
            }
            Pending::Prop(win, prop) => self.prop_reply(win, prop, m),
        }
    }

    /// Wenn alle Atome da sind: als Fenstermanager anmelden
    fn after_atoms(&mut self) {
        if self.ready || self.pending.iter().any(|(_, p)| matches!(p, Pending::Atom(_) | Pending::Composite)) {
            return;
        }
        self.ready = true;
        let root = self.root;
        self.change_attrs(root, CW_EVENT_MASK, &[SUBSTRUCTURE_REDIRECT | SUBSTRUCTURE_NOTIFY | PROPERTY_CHANGE]);
        if self.composite != 0 {
            let mut b = Vec::new();
            b.extend_from_slice(&root.to_le_bytes());
            b.extend_from_slice(&[1, 0, 0, 0]); // Manual
            let op = self.composite;
            self.req(op, 2, &b, None);
        }
        // Prüffenster für _NET_SUPPORTING_WM_CHECK
        let wid = self.new_id();
        self.check_win = wid;
        let mut b = Vec::new();
        b.extend_from_slice(&wid.to_le_bytes());
        b.extend_from_slice(&root.to_le_bytes());
        b.extend_from_slice(&[0u8; 4]); // x, y
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes()); // Rand
        b.extend_from_slice(&2u16.to_le_bytes()); // InputOnly
        b.extend_from_slice(&0u32.to_le_bytes()); // Visual wie Eltern
        b.extend_from_slice(&0u32.to_le_bytes()); // keine Werte
        self.req(1, 0, &b, None);
        let check = self.atom("_NET_SUPPORTING_WM_CHECK");
        self.change_prop(wid, check, ATOM_WINDOW, &[wid]);
        self.change_prop(root, check, ATOM_WINDOW, &[wid]);
        let name = self.atom("_NET_WM_NAME");
        let utf8 = self.atom("UTF8_STRING");
        self.change_prop_bytes(wid, name, utf8, b"VitreOS");
        let supported: Vec<u32> = [
            "_NET_SUPPORTED",
            "_NET_SUPPORTING_WM_CHECK",
            "_NET_ACTIVE_WINDOW",
            "_NET_WM_NAME",
            "_NET_WM_STATE",
            "_NET_WM_STATE_FULLSCREEN",
            "_NET_WM_STATE_HIDDEN",
            "_NET_WM_STATE_MAXIMIZED_VERT",
            "_NET_WM_STATE_MAXIMIZED_HORZ",
            "_NET_WM_MOVERESIZE",
            "_NET_WM_WINDOW_TYPE",
        ]
        .iter()
        .map(|n| self.atom(n))
        .collect();
        let sup = self.atom("_NET_SUPPORTED");
        self.change_prop(root, sup, ATOM_ATOM, &supported);
        // Als Fenstermanager (und Compositor) melden: erst danach nimmt Xwayland
        // Verbindungen von X-Programmen an (bei -listenfd zusammen mit -wm)
        for sel in ["WM_S0", "_NET_WM_CM_S0"] {
            let atom = self.atom(sel);
            let mut b = Vec::new();
            b.extend_from_slice(&wid.to_le_bytes());
            b.extend_from_slice(&atom.to_le_bytes());
            b.extend_from_slice(&0u32.to_le_bytes());
            self.req(22, 0, &b, None);
        }
        eprintln!("lucent-shell: X11-Fenstermanager bereit");
    }

    fn change_prop_bytes(&mut self, win: u32, prop: u32, ty: u32, data: &[u8]) {
        let mut b = Vec::new();
        for v in [win, prop, ty] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&[8, 0, 0, 0]);
        b.extend_from_slice(&(data.len() as u32).to_le_bytes());
        b.extend_from_slice(data);
        self.req(18, 0, &b, None);
    }

    /// Alle Eigenschaften eines Fensters anfordern, die uns interessieren
    fn read_props(&mut self, win: u32) {
        for n in ["WM_NAME", "_NET_WM_NAME", "WM_CLASS", "WM_TRANSIENT_FOR", "WM_PROTOCOLS", "_NET_WM_WINDOW_TYPE", "_MOTIF_WM_HINTS", "_NET_WM_STATE", "_NET_WM_ICON"] {
            let p = self.atom(n);
            self.get_prop(win, p);
        }
    }

    fn prop_reply(&mut self, win: u32, prop: u32, m: &[u8]) {
        let format = m[1];
        let n = u32le(m, 16) as usize;
        let bytes = n * (format as usize / 8).max(1);
        let data = &m[32..(32 + bytes).min(m.len())];
        let words: Vec<u32> = if format == 32 { data.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect() } else { Vec::new() };
        let name = ATOMS.iter().enumerate().find(|(i, _)| self.atoms[*i] == prop).map(|(_, n)| *n);
        let name = match (prop, name) {
            (39, _) => "WM_NAME",
            (67, _) => "WM_CLASS",
            (68, _) => "WM_TRANSIENT_FOR",
            (_, Some(n)) => n,
            _ => return,
        };
        let utf8 = self.atom("UTF8_STRING");
        let types: Vec<u32> = ["_NET_WM_WINDOW_TYPE_MENU", "_NET_WM_WINDOW_TYPE_DROPDOWN_MENU", "_NET_WM_WINDOW_TYPE_POPUP_MENU", "_NET_WM_WINDOW_TYPE_TOOLTIP", "_NET_WM_WINDOW_TYPE_NOTIFICATION", "_NET_WM_WINDOW_TYPE_COMBO", "_NET_WM_WINDOW_TYPE_DND"].iter().map(|n| self.atom(n)).collect();
        let fullscreen = self.atom("_NET_WM_STATE_FULLSCREEN");
        let (dialog, del) = (self.atom("_NET_WM_WINDOW_TYPE_DIALOG"), self.atom("WM_DELETE_WINDOW"));
        let Some(xw) = self.windows.get_mut(&win) else { return };
        match name {
            "_NET_WM_NAME" if u32le(m, 8) == utf8 || !data.is_empty() => {
                let t = String::from_utf8_lossy(data).into_owned();
                if !t.is_empty() && t != xw.title {
                    xw.title = t;
                    self.events.push(XEvent::Title(win));
                }
            }
            "WM_NAME" => {
                // Nur nehmen, wenn kein _NET_WM_NAME gesetzt ist (Latin-1 → UTF-8)
                let t: String = data.iter().map(|&b| b as char).collect();
                if xw.title.is_empty() && !t.is_empty() {
                    xw.title = t;
                    self.events.push(XEvent::Title(win));
                }
            }
            "WM_CLASS" => {
                // „instanz\0klasse\0“: die Klasse dient als App-Kennung (Symbol)
                let parts: Vec<&[u8]> = data.split(|&b| b == 0).filter(|p| !p.is_empty()).collect();
                if let Some(c) = parts.get(1).or(parts.first()) {
                    xw.class = String::from_utf8_lossy(c).to_lowercase();
                }
            }
            "_NET_WM_ICON" => {
                if let Some(img) = pick_icon(&words) {
                    xw.icon = Some(std::rc::Rc::new(img));
                    self.events.push(XEvent::Icon(win));
                }
            }
            "WM_TRANSIENT_FOR" => xw.transient_for = words.first().copied().unwrap_or(0),
            "_NET_WM_STATE" if !xw.told_full => xw.want_full = words.contains(&fullscreen),
            "WM_PROTOCOLS" => xw.delete_window = words.contains(&del),
            "_NET_WM_WINDOW_TYPE" => {
                xw.kind = if words.iter().any(|w| types.contains(w)) {
                    Kind::Popup
                } else if words.contains(&dialog) {
                    Kind::Dialog
                } else {
                    Kind::Normal
                };
            }
            "_MOTIF_WM_HINTS" => {
                // flags, functions, decorations: Bit 1 der Flags = Dekoration angegeben
                if words.len() >= 3 && words[0] & 2 != 0 {
                    xw.no_border = words[2] == 0;
                }
            }
            _ => {}
        }
    }

    fn event(&mut self, m: &[u8]) {
        if std::env::var_os("LUCENT_XDEBUG").is_some() {
            eprintln!("xwm: Ereignis {} Fenster {:#x} {:#x} bereit={}", m[0] & 0x7f, u32le(m, 4), u32le(m, 8), self.ready);
        }
        if !self.ready {
            return;
        }
        match m[0] & 0x7f {
            // CreateNotify
            16 => {
                let win = u32le(m, 8);
                let xw = XWin {
                    override_redirect: m[22] != 0,
                    mapped: false,
                    x: i16le(m, 12) as i32,
                    y: i16le(m, 14) as i32,
                    w: u16le(m, 16) as i32,
                    h: u16le(m, 18) as i32,
                    title: String::new(),
                    class: String::new(),
                    no_border: false,
                    transient_for: 0,
                    want_full: false,
                    told_full: false,
                    kind: Kind::Normal,
                    delete_window: false,
                    icon: None,
                };
                if win == self.check_win {
                    return;
                }
                self.windows.insert(win, xw);
                self.change_attrs(win, CW_EVENT_MASK, &[PROPERTY_CHANGE | FOCUS_CHANGE]);
                self.read_props(win);
            }
            // DestroyNotify
            17 => {
                let win = u32le(m, 8);
                self.maxed.remove(&win);
                self.full.remove(&win);
                self.iconic.remove(&win);
                if self.windows.remove(&win).is_some() {
                    self.events.push(XEvent::Gone(win));
                }
                if self.focused == win {
                    self.focused = 0;
                }
            }
            // UnmapNotify
            18 => {
                let win = u32le(m, 8);
                self.iconic.remove(&win);
                if let Some(xw) = self.windows.get_mut(&win) {
                    xw.mapped = false;
                    let or = xw.override_redirect;
                    self.events.push(XEvent::Gone(win));
                    if !or {
                        self.set_wm_state(win, 0);
                    }
                }
            }
            // MapNotify
            19 => {
                let win = u32le(m, 8);
                if let Some(xw) = self.windows.get_mut(&win) {
                    xw.mapped = true;
                }
            }
            // MapRequest: Fenster annehmen und zeigen
            20 => {
                let win = u32le(m, 8);
                if !self.windows.contains_key(&win) {
                    return;
                }
                self.read_props(win);
                self.set_wm_state(win, 1);
                self.map(win);
                self.restack_due = true;
            }
            // ConfigureNotify
            22 => {
                let win = u32le(m, 8);
                if let Some(xw) = self.windows.get_mut(&win) {
                    let (x, y, w, h) = (i16le(m, 16) as i32, i16le(m, 18) as i32, u16le(m, 20) as i32, u16le(m, 22) as i32);
                    let moved = (xw.x, xw.y) != (x, y);
                    xw.override_redirect = m[26] != 0;
                    (xw.x, xw.y, xw.w, xw.h) = (x, y, w, h);
                    if moved && xw.is_popup() {
                        self.events.push(XEvent::Moved(win));
                    }
                }
            }
            // ConfigureRequest: Größe übernehmen; die Lage bestimmt die Shell, sobald das
            // Fenster zu sehen ist (vorher darf das Programm sie selbst wählen)
            23 => {
                let win = u32le(m, 8);
                let mask = u16le(m, 26);
                let (rx, ry, rw, rh) = (i16le(m, 16) as i32, i16le(m, 18) as i32, u16le(m, 20) as i32, u16le(m, 22) as i32);
                let Some(xw) = self.windows.get(&win).cloned() else {
                    // Unbekannt: unverändert durchreichen
                    let mut vals = Vec::new();
                    for (bit, v) in [(1u16, rx), (2, ry), (4, rw), (8, rh)] {
                        if mask & bit != 0 {
                            vals.push(v);
                        }
                    }
                    self.configure_raw(win, mask & 15, &vals);
                    return;
                };
                let x = if mask & 1 != 0 && !xw.mapped { rx } else { xw.x };
                let y = if mask & 2 != 0 && !xw.mapped { ry } else { xw.y };
                let w = if mask & 4 != 0 { rw } else { xw.w };
                let h = if mask & 8 != 0 { rh } else { xw.h };
                if let Some(x2) = self.windows.get_mut(&win) {
                    (x2.x, x2.y, x2.w, x2.h) = (x, y, w, h);
                }
                self.configure_raw(win, 1 | 2 | 4 | 8 | 16, &[x, y, w.max(1), h.max(1), 0]);
            }
            // PropertyNotify
            28 => {
                let win = u32le(m, 4);
                let prop = u32le(m, 8);
                if self.windows.contains_key(&win) {
                    self.get_prop(win, prop);
                }
            }
            // ClientMessage
            33 => {
                let win = u32le(m, 4);
                let ty = u32le(m, 8);
                let d: Vec<u32> = (0..5).map(|i| u32le(m, 12 + i * 4)).collect();
                if ty == self.atom("WL_SURFACE_ID") {
                    if self.windows.contains_key(&win) {
                        self.events.push(XEvent::Surface(win, d[0]));
                    }
                } else if ty == self.atom("_NET_WM_MOVERESIZE") {
                    // 0–7 Ränder, 8 verschieben (11 = abbrechen)
                    if d[2] <= 8 {
                        self.events.push(XEvent::MoveResize(win, d[2]));
                    }
                } else if ty == self.atom("_NET_WM_STATE") {
                    let (fs, mv, mh) = (self.atom("_NET_WM_STATE_FULLSCREEN"), self.atom("_NET_WM_STATE_MAXIMIZED_VERT"), self.atom("_NET_WM_STATE_MAXIMIZED_HORZ"));
                    // 0 entfernen, 1 setzen, 2 umschalten
                    let want = |is: bool| match d[0] {
                        0 => false,
                        1 => true,
                        _ => !is,
                    };
                    let has = |a: u32| d[1] == a || d[2] == a;
                    if has(mv) || has(mh) {
                        self.events.push(XEvent::Maximize(win, want(self.maxed.contains(&win))));
                    }
                    if has(fs) {
                        let on = want(self.full.contains(&win));
                        // Noch nicht zu sehen: beim ersten Bild berücksichtigen
                        if let Some(xw) = self.windows.get_mut(&win) {
                            xw.want_full = on;
                            xw.told_full = true;
                        }
                        self.events.push(XEvent::Fullscreen(win, on));
                    }
                } else if ty == self.atom("WM_CHANGE_STATE") {
                    // 3 = IconicState: minimieren (z. B. Steams eigener Knopf)
                    if d[0] == 3 && self.windows.contains_key(&win) {
                        self.events.push(XEvent::Minimize(win));
                    }
                } else if ty == self.atom("_NET_ACTIVE_WINDOW") {
                    // Programm will nach vorn: Fokus übernimmt die Shell beim nächsten Klick
                }
            }
            _ => {}
        }
    }
}

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn i16le(b: &[u8], o: usize) -> i16 {
    i16::from_le_bytes([b[o], b[o + 1]])
}
fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Aus _NET_WM_ICON (Breite, Höhe, Punkte; mehrere Größen) die passendste: möglichst 128 Pixel
/// oder etwas mehr, sonst die größte
fn pick_icon(words: &[u32]) -> Option<lucent_ui::Image> {
    let mut best: Option<(u32, u32, &[u32])> = None;
    let mut rest = words;
    while let [w, h, data @ ..] = rest {
        let n = (*w as usize).checked_mul(*h as usize)?;
        if *w == 0 || *h == 0 || *w > 1024 || *h > 1024 || data.len() < n {
            break;
        }
        let better = match best {
            None => true,
            Some((b, ..)) => if b >= 128 { *w >= 128 && *w < b } else { *w > b },
        };
        if better {
            best = Some((*w, *h, &data[..n]));
        }
        rest = &data[n..];
    }
    let (w, h, px) = best?;
    // Durchsichtig vom ersten bis zum letzten Punkt: kein Symbol
    if px.iter().all(|p| p >> 24 == 0) {
        return None;
    }
    let px = px
        .iter()
        .map(|&p| {
            let a = p >> 24;
            let m = |s: u32| (((p >> s) & 255) * a + 127) / 255;
            a << 24 | m(16) << 16 | m(8) << 8 | m(0)
        })
        .collect();
    Some(lucent_ui::Image { w: w as i32, h: h as i32, px })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fenstersymbol_waehlen() {
        let mut words = Vec::new();
        for n in [16u32, 256, 128, 32] {
            words.extend([n, n]);
            words.extend(std::iter::repeat_n(0x80ff_0000, (n * n) as usize));
        }
        let i = pick_icon(&words).unwrap();
        assert_eq!((i.w, i.h, i.px[0]), (128, 128, 0x8080_0000));
        // Abgeschnittene oder unsinnige Angaben stürzen nicht ab
        assert_eq!(pick_icon(&words[..300]).unwrap().w, 16);
        assert!(pick_icon(&[4000, 4000, 1]).is_none() && pick_icon(&[5]).is_none() && pick_icon(&[1, 1, 0]).is_none());
    }


    /// Antwort auf den Verbindungsaufbau mit einem Bildschirm (Wurzelfenster 0x100)
    fn setup_reply() -> Vec<u8> {
        let vendor = b"Xwayland";
        let mut add = Vec::new();
        add.extend_from_slice(&1u32.to_le_bytes()); // release
        add.extend_from_slice(&0x200000u32.to_le_bytes()); // id base
        add.extend_from_slice(&0x1fffffu32.to_le_bytes()); // mask
        add.extend_from_slice(&0u32.to_le_bytes());
        add.extend_from_slice(&(vendor.len() as u16).to_le_bytes());
        add.extend_from_slice(&0xffffu16.to_le_bytes());
        add.push(1); // Bildschirme
        add.push(0); // Formate
        add.extend_from_slice(&[0u8; 10]);
        add.extend_from_slice(vendor);
        while add.len() % 4 != 0 {
            add.push(0);
        }
        let mut scr = vec![0u8; 40];
        scr[0..4].copy_from_slice(&0x100u32.to_le_bytes());
        add.extend_from_slice(&scr);
        let mut m = vec![1, 0, 11, 0, 0, 0];
        m.extend_from_slice(&((add.len() / 4) as u16).to_le_bytes());
        m.extend_from_slice(&add);
        m
    }

    fn reply(seq: u16, value: u32) -> Vec<u8> {
        let mut r = vec![0u8; 32];
        r[0] = 1;
        r[2..4].copy_from_slice(&seq.to_le_bytes());
        r[8..12].copy_from_slice(&value.to_le_bytes());
        r
    }

    #[test]
    fn anmelden_und_fenster_zuordnen() {
        let mut x = Xwm::new(-1);
        x.inp = setup_reply();
        x.process();
        assert_eq!(x.root, 0x100);
        // Antworten auf alle InternAtom-Anfragen (Atom = 100 + Index), Composite fehlt
        for i in 0..ATOMS.len() {
            x.inp.extend(reply(i as u16 + 1, 100 + i as u32));
        }
        x.inp.extend(reply(ATOMS.len() as u16 + 1, 0));
        x.process();
        assert!(x.ready);
        assert_eq!(x.atom("WL_SURFACE_ID"), 100);
        // CreateNotify, dann WL_SURFACE_ID
        let mut ev = vec![0u8; 32];
        ev[0] = 16;
        ev[8..12].copy_from_slice(&0x400001u32.to_le_bytes());
        ev[16..18].copy_from_slice(&640u16.to_le_bytes());
        ev[18..20].copy_from_slice(&480u16.to_le_bytes());
        x.inp.extend(&ev);
        let mut cm = vec![0u8; 32];
        cm[0] = 33;
        cm[1] = 32;
        cm[4..8].copy_from_slice(&0x400001u32.to_le_bytes());
        cm[8..12].copy_from_slice(&100u32.to_le_bytes());
        cm[12..16].copy_from_slice(&42u32.to_le_bytes());
        x.inp.extend(&cm);
        x.process();
        assert_eq!(x.windows[&0x400001].w, 640);
        assert!(x.events.contains(&XEvent::Surface(0x400001, 42)));
        // Spiel verlangt Vollbild (_NET_WM_STATE: setzen)
        cm[8..12].copy_from_slice(&x.atom("_NET_WM_STATE").to_le_bytes());
        cm[12..16].copy_from_slice(&1u32.to_le_bytes());
        cm[16..20].copy_from_slice(&x.atom("_NET_WM_STATE_FULLSCREEN").to_le_bytes());
        x.inp.extend(&cm);
        x.process();
        assert!(x.events.contains(&XEvent::Fullscreen(0x400001, true)));
        assert!(!x.events.iter().any(|e| matches!(e, XEvent::Maximize(..))));
        assert!(x.windows[&0x400001].want_full);
        // Verspätete Antwort „Eigenschaft ist leer“ hebt den Wunsch nicht auf
        let state = x.atom("_NET_WM_STATE");
        x.prop_reply(0x400001, state, &[0; 32]);
        assert!(x.windows[&0x400001].want_full);
        // Minimiert und zurück: erst WM_STATE Normal, dann der Fokus
        x.set_iconic(0x400001, true);
        x.out.clear();
        x.focus(0x400001);
        let normal = x.out.windows(8).position(|b| b == [1, 0, 0, 0, 0, 0, 0, 0]).expect("WM_STATE Normal");
        let focus = x.out.windows(8).position(|b| b[..4] == [42, 2, 3, 0] && b[4..] == 0x400001u32.to_le_bytes()).expect("SetInputFocus");
        assert!(normal < focus && x.iconic.is_empty());
        // Steam kommt dazu und liegt in der Shell vorn: bei X über das Spiel legen
        ev[8..12].copy_from_slice(&0x600001u32.to_le_bytes());
        x.inp.extend(&ev);
        x.process();
        x.out.clear();
        x.restack(&[0x400001, 0x600001, 0x999999]);
        let mut want = vec![12, 0, 5, 0];
        want.extend(0x600001u32.to_le_bytes());
        want.extend([0x60, 0, 0, 0]);
        want.extend(0x400001u32.to_le_bytes());
        want.extend(0u32.to_le_bytes());
        assert_eq!(x.out, want);
    }
}
