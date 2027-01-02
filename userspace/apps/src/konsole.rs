//! Konsolen-Modus: Spiele, Apps und die wichtigsten Einstellungen im Vollbild, mit dem Controller
//! bedienbar. Tastatur (Pfeile, Eingabe, Escape, Tab, Entf) und Maus gehen genauso.

use crate::kit::{self, rect, App, Ui, F, GREEN};
use crate::pad::{Nav, Pads};
use lucent_ui::canvas::{Canvas, Color, Image, Rect};
use lucent_ui::icons;
use lucent_ui::keymap::Key;
use lucent_ui::time::{now_unix, ticks, DateTime, Zone};
use lucent_ui::{argv, glass, png};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};

const TABS: [&str; 5] = ["Spiele", "Apps", "WLAN", "Bluetooth", "System"];
const GAMES: usize = 0;
const APPS: usize = 1;
const WIFI: usize = 2;
const BT: usize = 3;
const SYSTEM: usize = 4;
const COLS: usize = 6;
const BOX: &str = "/bin/lucent-box";

/// Bildschirmtastatur: jede Zeile hat 11 Tasten, darunter stehen vier breite
const KEYS: [&str; 7] = ["1234567890ß", "qwertzuiopü", "asdfghjklöä", "yxcvbnm,.-_", "!\"§$%&/()=?", "@#+*~:;<>'\\", "|{}[]^€`´° "];
const WIDE: [&str; 4] = ["Umschalt", "Leerzeichen", "Löschen", "Verbinden"];

struct Tile {
    id: String,
    name: String,
    exec: String,
    icon: String,
    image: Option<Image>,
    game: bool,
}

#[derive(Clone, PartialEq, Debug)]
enum Act {
    None,
    Net(String),
    Password(String),
    Bt(Vec<String>),
    Volume,
    Mute,
    Power(&'static str),
    Quit,
}

struct Row {
    title: String,
    sub: String,
    act: Act,
}

fn row(title: impl Into<String>, sub: impl Into<String>, act: Act) -> Row {
    Row { title: title.into(), sub: sub.into(), act }
}

struct Osk {
    ssid: String,
    text: String,
    at: (usize, usize),
    shift: bool,
}

pub struct Konsole {
    tiles: Vec<Tile>,
    /// Kacheln unter „Spiele“: von Hand dazu („+id“) oder weg („-id“)
    marks: BTreeSet<String>,
    conf: PathBuf,
    tab: usize,
    sel: [usize; 5],
    rows: Vec<Row>,
    pads: Pads,
    osk: Option<Osk>,
    note: Option<(String, u64)>,
    /// Ausschalten und Neustart brauchen einen zweiten Druck
    sure: Option<&'static str>,
    bt: String,
    bt_run: Option<Receiver<Result<String, String>>>,
    mixer: Option<lsys::mixer::Mixer>,
    zone: Zone,
    back: Option<Image>,
    focus: bool,
    started: bool,
    polled: u64,
}

fn run_file(name: &str) -> PathBuf {
    Path::new(&std::env::var("LUCENT_RUN").unwrap_or_else(|_| "/run/lucent".into())).join(name)
}

/// Befehl an lucent-net oder lucent-init
fn tell(sock: &str, cmd: &str) {
    if let Ok(fd) = lsys::socket(lsys::AF_UNIX, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC, 0) {
        let _ = lsys::setsockopt_int(fd, lsys::SOL_SOCKET, lsys::SO_PASSCRED, 1);
        let _ = lsys::sendto_unix(fd, cmd.as_bytes(), &run_file(sock).to_string_lossy());
        lsys::close(fd);
    }
}

fn parse(id: &str, text: &str) -> Option<Tile> {
    let get = |k: &str| text.lines().filter_map(|l| l.split_once('=')).find(|l| l.0.trim() == k).map_or("", |l| l.1.trim());
    let (name, exec) = (get("name"), get("exec"));
    if name.is_empty() || exec.is_empty() {
        return None;
    }
    let icon = if get("icon").is_empty() { id } else { get("icon") };
    let image = icon.ends_with(".png").then(|| std::fs::read(icon).ok()).flatten().and_then(|d| png::decode(&d)).map(|i| icons::shrink(i, 256));
    let game = get("category").to_lowercase().split([' ', ';']).any(|c| c == "game");
    Some(Tile { id: id.into(), name: name.into(), exec: exec.into(), icon: icon.into(), image, game })
}

fn installed(dirs: &[&str]) -> Vec<Tile> {
    let files = dirs.iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten()).map(|e| e.path());
    let mut v: Vec<Tile> = files.filter(|p| p.extension().is_some_and(|x| x == "app")).filter_map(|p| parse(&p.file_stem()?.to_string_lossy(), &std::fs::read_to_string(&p).ok()?)).collect();
    if v.iter().any(|t| t.id == "box-steam") {
        v.retain(|t| t.id != "steam");
    }
    v.retain(|t| t.id != "konsole");
    v
}

/// Eigene Spiele ohne Installation: Startdateien in ~/Spiele, höchstens zwei Ordner tief
fn own_games(dir: &Path, depth: u8, out: &mut Vec<Tile>) {
    for p in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if p.is_dir() {
            if depth > 0 {
                own_games(&p, depth - 1, out);
            }
        } else if matches!(ext.as_str(), "sh" | "appimage" | "x86_64") {
            let path = p.to_string_lossy().into_owned();
            let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            out.push(Tile { id: format!("datei:{path}"), name, exec: argv::join(&[BOX, "run", &path]), icon: "steam".into(), image: None, game: true });
        }
    }
}

fn get<'a>(t: &'a str, k: &str) -> &'a str {
    t.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or("")
}

fn wifi_rows(w: &str) -> Vec<Row> {
    let (cur, state) = (get(w, "ssid"), get(w, "state"));
    let scanning = get(w, "scanning") == "1";
    let mut v = vec![row("Neu suchen", if scanning { "Suche läuft …" } else { get(w, "error") }, Act::Net("scan".into()))];
    for l in w.lines().filter_map(|l| l.strip_prefix("net=")) {
        let f: Vec<&str> = l.splitn(4, '\t').collect();
        let [signal, sec, saved, ssid] = f[..] else { continue };
        let strength = match signal.parse().unwrap_or(-90) {
            -55.. => "sehr gut",
            -67.. => "gut",
            -78.. => "mäßig",
            _ => "schwach",
        };
        let here = ssid == cur && state != "disconnected";
        let (sub, act) = match (here, sec) {
            (true, _) if state == "connected" => ("Verbunden · drücken zum Trennen".into(), Act::Net("disconnect".into())),
            (true, _) => ("Verbinde …".into(), Act::None),
            (_, "offen") => (format!("{strength} · offen"), Act::Net(format!("connect\n{ssid}\n"))),
            (_, "wpa2" | "wpa3") if saved == "1" => (format!("{strength} · gespeichert"), Act::Net(format!("connect\n{ssid}\n"))),
            (_, "wpa2" | "wpa3") => (format!("{strength} · {}", sec.to_uppercase()), Act::Password(ssid.into())),
            _ => ("wird nicht unterstützt".into(), Act::None),
        };
        v.push(row(ssid, sub, act));
    }
    v
}

fn bt_rows(t: &str, busy: bool) -> Vec<Row> {
    let cmd = |a: &[&str]| if busy { Act::None } else { Act::Bt(a.iter().map(|s| s.to_string()).collect()) };
    if t.is_empty() {
        return vec![row("Bluetooth", if busy { "Lädt …" } else { "Drücken zum Laden" }, cmd(&["status"]))];
    }
    if get(t, "adapter") != "1" {
        return vec![row("Kein Bluetooth-Adapter gefunden", "Drücken, um noch einmal nachzusehen", cmd(&["status"]))];
    }
    let on = get(t, "strom") == "1";
    let mut v = vec![row("Bluetooth", if on { "An" } else { "Aus" }, cmd(&[if on { "aus" } else { "an" }]))];
    if !on {
        return v;
    }
    v.push(row("Geräte suchen", if busy { "Bitte warten …" } else { "Gerät vorher in den Kopplungsmodus bringen" }, cmd(&["suchen"])));
    for l in t.lines().filter_map(|l| l.strip_prefix("geraet=")) {
        let f: Vec<&str> = l.splitn(7, '\t').collect();
        let [mac, paired, connected, .., name] = f[..] else { continue };
        let (sub, c) = match (connected, paired) {
            ("1", _) => ("Verbunden · drücken zum Trennen", "trennen"),
            (_, "1") => ("Gekoppelt", "verbinden"),
            _ => ("Neu · drücken zum Koppeln", "koppeln"),
        };
        v.push(row(name, sub, cmd(&[c, mac])));
    }
    v
}

impl Konsole {
    pub fn new() -> Konsole {
        let mut tiles = installed(&["/usr/share/lucent/apps", "/data/box/apps"]);
        own_games(&kit::home().join("Spiele"), 2, &mut tiles);
        let mut k = Konsole::with(tiles, kit::home().join(".config/lucent/konsole.conf"));
        k.mixer = lsys::mixer::Mixer::open();
        k
    }

    fn with(mut tiles: Vec<Tile>, conf: PathBuf) -> Konsole {
        tiles.sort_by_key(|t| t.name.to_lowercase());
        if tiles.iter().any(|t| t.id == "steam" || t.id == "box-steam") {
            let big = Tile { id: "bigpicture".into(), name: "Steam Big Picture".into(), exec: format!("{BOX} steam steam://open/bigpicture"), icon: "steam".into(), image: None, game: true };
            tiles.insert(0, big);
        }
        let marks = std::fs::read_to_string(&conf).unwrap_or_default().lines().map(String::from).collect();
        Konsole {
            tiles,
            marks,
            conf,
            tab: GAMES,
            sel: [0; 5],
            rows: Vec::new(),
            pads: Pads::default(),
            osk: None,
            note: None,
            sure: None,
            bt: String::new(),
            bt_run: None,
            mixer: None,
            zone: Zone::load(),
            back: None,
            focus: false,
            started: false,
            polled: 0,
        }
    }

    pub fn demo(tab: &str) -> Konsole {
        let t = |id: &str, name: &str, icon: &str, game| Tile { id: id.into(), name: name.into(), exec: "true".into(), icon: icon.into(), image: None, game };
        let mut v = vec![t("steam", "Steam", "steam", true), t("files", "Dateien", "files", false), t("mail", "Mail", "mail", false), t("bilder", "Medienvorschau", "bilder", false)];
        v.extend(["Sternenfahrt", "Waldlicht", "Nachtzug", "Kartenhaus", "Tiefsee"].map(|n| t(n, n, "spiel", true)));
        let mut k = Konsole::with(v, "/nirgends/konsole.conf".into());
        k.tab = match tab {
            "konsole-apps" => APPS,
            "konsole-wlan" | "konsole-tastatur" => WIFI,
            "konsole-system" => SYSTEM,
            _ => GAMES,
        };
        k.sel[GAMES] = 1;
        if tab == "konsole-tastatur" {
            k.osk = Some(Osk { ssid: "Heimnetz".into(), text: "geheim12".into(), at: (1, 4), shift: false });
        }
        k.started = true;
        k.rows = if k.tab == WIFI { wifi_rows("state=connected\nssid=Heimnetz\nnet=-50\twpa2\t1\tHeimnetz\nnet=-70\twpa3\t0\tNachbar\n") } else { k.make_rows() };
        k
    }

    fn in_games(&self, t: &Tile) -> bool {
        (t.game || self.marks.contains(&format!("+{}", t.id))) && !self.marks.contains(&format!("-{}", t.id))
    }

    /// Kacheln des offenen Bereichs
    fn shown(&self) -> Vec<usize> {
        (0..self.tiles.len()).filter(|&i| self.tab == APPS || self.in_games(&self.tiles[i])).collect()
    }

    fn count(&self) -> usize {
        if self.tab <= APPS { self.shown().len() } else { self.rows.len() }
    }

    fn make_rows(&self) -> Vec<Row> {
        match self.tab {
            WIFI => match std::fs::read_to_string(run_file("wifi")) {
                Ok(w) => wifi_rows(&w),
                Err(_) => vec![row("Keine WLAN-Karte gefunden", "", Act::None)],
            },
            BT => bt_rows(&self.bt, self.bt_run.is_some()),
            SYSTEM => {
                let (vol, muted) = self.mixer.as_ref().map_or((0, false), |m| (m.volume(), m.muted()));
                let ask = |w: &str| if self.sure == Some(w) { "Zum Bestätigen noch einmal drücken" } else { "" };
                vec![
                    row("Lautstärke", if self.mixer.is_some() { format!("◀  {vol} %  ▶") } else { "Kein Tongerät".into() }, Act::Volume),
                    row("Stumm", if muted { "An" } else { "Aus" }, Act::Mute),
                    row("Zum Desktop", "Konsolen-Modus beenden", Act::Quit),
                    row("Neu starten", ask("reboot"), Act::Power("reboot")),
                    row("Ausschalten", ask("poweroff"), Act::Power("poweroff")),
                ]
            }
            _ => Vec::new(),
        }
    }

    fn refresh(&mut self) {
        self.rows = self.make_rows();
        let n = self.count();
        self.sel[self.tab] = self.sel[self.tab].min(n.saturating_sub(1));
    }

    fn say(&mut self, t: impl Into<String>) {
        self.note = Some((t.into(), ticks() + 4000));
    }

    fn go_tab(&mut self, t: usize) {
        (self.tab, self.sure) = (t, None);
        match t {
            WIFI => tell("net.sock", "scan"),
            BT if self.bt.is_empty() => self.bt_start(vec!["status".into()]),
            _ => {}
        }
        self.refresh();
    }

    fn bt_start(&mut self, args: Vec<String>) {
        if self.bt_run.is_some() {
            return;
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(match Command::new(BOX).arg("bt").args(&args).stdin(Stdio::null()).output() {
                Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
                Ok(o) => Err(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("Fehler").trim_start_matches("lucent-box: ").to_string()),
                Err(e) => Err(e.to_string()),
            });
        });
        self.bt_run = Some(rx);
    }

    fn launch(&mut self, i: usize) {
        use std::os::unix::process::CommandExt;
        let t = &self.tiles[i];
        let mut words = argv::split(&t.exec).into_iter();
        let Some(cmd) = words.next() else { return };
        let mut c = Command::new(cmd);
        c.args(words).stdin(Stdio::null());
        // Eigene Sitzung: Das Spiel überlebt das Ende des Konsolen-Modus
        unsafe {
            c.pre_exec(|| {
                let _ = lsys::setsid();
                Ok(())
            });
        }
        let text = match c.spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
                format!("{} startet …", t.name)
            }
            Err(e) => format!("{} startet nicht: {e}", t.name),
        };
        self.say(text);
    }

    /// Kachel unter „Spiele“ aufnehmen oder herausnehmen
    fn toggle_game(&mut self, i: usize) {
        let t = &self.tiles[i];
        let (id, game, inside) = (t.id.clone(), t.game, self.in_games(t));
        let text = format!("{} {}", t.name, if inside { "steht nicht mehr unter Spiele" } else { "steht jetzt unter Spiele" });
        self.marks.remove(&format!("+{id}"));
        self.marks.remove(&format!("-{id}"));
        // Nur merken, was von der Vorgabe abweicht
        if game == inside {
            self.marks.insert(format!("{}{id}", if inside { '-' } else { '+' }));
        }
        let list: Vec<&str> = self.marks.iter().map(String::as_str).collect();
        match kit::write_file(&self.conf, list.join("\n").as_bytes()) {
            Ok(()) => self.say(text),
            Err(e) => self.say(format!("Nicht gespeichert: {e}")),
        }
        self.refresh();
    }

    fn volume(&mut self, step: i32) {
        if let Some(m) = &self.mixer {
            m.set_volume((m.volume() as i32 + step).clamp(0, 100) as u8);
        }
        self.refresh();
    }

    fn act(&mut self, ui: &mut Ui) {
        let s = self.sel[self.tab];
        if self.tab <= APPS {
            if let Some(&i) = self.shown().get(s) {
                self.launch(i);
            }
            return;
        }
        let Some(act) = self.rows.get(s).map(|r| r.act.clone()) else { return };
        let sure = self.sure.take();
        match act {
            Act::None | Act::Volume => {}
            Act::Net(c) => tell("net.sock", &c),
            Act::Password(ssid) => self.osk = Some(Osk { ssid, text: String::new(), at: (1, 0), shift: false }),
            Act::Bt(a) => self.bt_start(a),
            Act::Mute => {
                if let Some(m) = &self.mixer {
                    m.set_muted(!m.muted());
                }
            }
            Act::Power(w) if sure == Some(w) => tell("init.sock", w),
            Act::Power(w) => self.sure = Some(w),
            Act::Quit => ui.quit = true,
        }
        self.refresh();
    }

    fn osk_nav(&mut self, n: Nav) {
        let Some(o) = &mut self.osk else { return };
        let (r, c) = o.at;
        let wide = r == KEYS.len();
        let cols = if wide { WIDE.len() } else { 11 };
        match n {
            Nav::Left => o.at.1 = (c + cols - 1) % cols,
            Nav::Right => o.at.1 = (c + 1) % cols,
            Nav::Up | Nav::Down => {
                let all = KEYS.len() + 1;
                let to = if n == Nav::Up { (r + all - 1) % all } else { (r + 1) % all };
                // Zwischen schmalen und breiten Tasten an derselben Stelle bleiben
                o.at = (to, if wide { c * 11 / 4 + 1 } else if to == KEYS.len() { c * 4 / 11 } else { c });
            }
            Nav::Ok if !wide => {
                let ch = KEYS[r].chars().nth(c).unwrap_or(' ');
                // „ß“ groß wären zwei Zeichen: bleibt klein
                let up = ch.to_uppercase().next().filter(|_| o.shift && ch != 'ß').unwrap_or(ch);
                o.text.push(up);
                o.shift = false;
            }
            Nav::Ok => match c {
                0 => o.shift = !o.shift,
                1 => o.text.push(' '),
                2 => drop(o.text.pop()),
                _ => self.connect(),
            },
            Nav::Alt => drop(o.text.pop()),
            Nav::Prev | Nav::Next => o.shift = !o.shift,
            Nav::Back => self.osk = None,
        }
    }

    fn connect(&mut self) {
        match self.osk.take() {
            Some(o) if o.text.chars().count() >= 8 => {
                tell("net.sock", &format!("connect\n{}\n{}", o.ssid, o.text));
                self.say(format!("Verbinde mit „{}“ …", o.ssid));
            }
            o => {
                self.osk = o;
                self.say("Das Passwort hat mindestens 8 Zeichen");
            }
        }
    }

    fn nav(&mut self, ui: &mut Ui, n: Nav) {
        ui.dirty = true;
        if self.osk.is_some() {
            return self.osk_nav(n);
        }
        let (count, s) = (self.count(), self.sel[self.tab]);
        let volume = self.tab == SYSTEM && self.rows.get(s).is_some_and(|r| r.act == Act::Volume);
        let step = if self.tab == APPS { COLS } else { 1 };
        let to = match n {
            Nav::Prev => return self.go_tab((self.tab + TABS.len() - 1) % TABS.len()),
            Nav::Next => return self.go_tab((self.tab + 1) % TABS.len()),
            Nav::Ok => return self.act(ui),
            Nav::Back if self.tab != GAMES => return self.go_tab(GAMES),
            Nav::Back => return self.say("Zum Desktop geht es unter System"),
            Nav::Alt if self.tab <= APPS => {
                if let Some(&i) = self.shown().get(s) {
                    self.toggle_game(i);
                }
                return;
            }
            Nav::Alt => return,
            Nav::Left if volume => return self.volume(-5),
            Nav::Right if volume => return self.volume(5),
            Nav::Left | Nav::Right if self.tab > APPS => return,
            Nav::Up | Nav::Down if self.tab == GAMES => return,
            Nav::Left => s.saturating_sub(1),
            Nav::Right => s + 1,
            Nav::Up => s.checked_sub(step).unwrap_or(s),
            // Letzte Reihe ist kürzer: auf ihr Ende
            Nav::Down if s + step >= count && s / step < count.saturating_sub(1) / step => count - 1,
            Nav::Down => s + step,
        };
        if to < count {
            self.sel[self.tab] = to;
            self.sure = None;
            self.refresh();
        }
    }

    fn tile(&self, ui: &mut Ui, cv: &mut Canvas, i: usize, r: Rect, on: f32) {
        let t = &self.tiles[i];
        let rad = r.w as f32 * 0.14;
        ui.round(cv, r, rad, Color::WHITE.with_alpha(0.07 + 0.07 * on));
        if on > 0.01 {
            ui.ring(cv, rect(r.x as f32 - 5.0, r.y as f32 - 5.0, r.w as f32 + 10.0, r.h as f32 + 10.0), rad + 5.0, 3.0, Color::WHITE.with_alpha(0.9 * on));
        }
        let m = r.w as f32 * 0.17;
        let p = ui.px(rect(r.x as f32 + m, r.y as f32 + m, r.w as f32 - 2.0 * m, r.w as f32 - 2.0 * m));
        icons::draw_app(cv, ui.font(F::Bold), &t.icon, &t.name, t.image.as_ref(), p.x, p.y, p.w);
    }

    fn draw_games(&mut self, ui: &mut Ui, cv: &mut Canvas, u: f32) {
        let list = self.shown();
        let s = self.sel[GAMES];
        let at = ui.glide(900, s as f32);
        let (small, big, gap) = (170.0 * u, 270.0 * u, 26.0 * u);
        let (x0, y0) = (90.0 * u, 300.0 * u);
        for (n, &i) in list.iter().enumerate() {
            let d = n as f32 - at;
            let on = (1.0 - d.abs()).clamp(0.0, 1.0);
            // Die gewählte Kachel ist groß und steht links, die anderen rücken um sie herum
            let x = x0 + d * (small + gap) + if d > 0.0 { (big - small) * d.min(1.0) } else { 0.0 };
            let w = small + (big - small) * on;
            if x > ui.w || x + w < 0.0 {
                continue;
            }
            let r = rect(x, y0, w, w);
            self.tile(ui, cv, i, r, on);
            ui.hit(r, 100 + n as u32);
        }
        match list.get(s) {
            Some(&i) => {
                let t = &self.tiles[i];
                ui.text(cv, F::Bold, x0, y0 + big + 74.0 * u, &t.name, 52.0 * u, Color::WHITE);
            }
            None => ui.text(cv, F::Ui, x0, y0, "Noch keine Spiele. Unter „Apps“ nimmst du welche auf.", 28.0 * u, Color::WHITE),
        }
    }

    fn draw_apps(&mut self, ui: &mut Ui, cv: &mut Canvas, u: f32) {
        let list = self.shown();
        let s = self.sel[APPS];
        let (w, cell_h) = (150.0 * u, 240.0 * u);
        let cell = (ui.w - 180.0 * u) / COLS as f32;
        let (top, bottom) = (200.0 * u, ui.h - 110.0 * u);
        // Die gewählte Reihe steht an zweiter Stelle, sobald es mehr als drei gibt
        let row = (s / COLS) as f32;
        let last = (list.len().div_ceil(COLS) as f32 - 3.0).max(0.0);
        let scroll = ui.glide(901, (row - 1.0).clamp(0.0, last)) * cell_h;
        ui.clip(cv, rect(0.0, top - 12.0 * u, ui.w, bottom - top + 12.0 * u));
        for (n, &i) in list.iter().enumerate() {
            let x = 90.0 * u + cell * (n % COLS) as f32 + (cell - w) / 2.0;
            let y = top + cell_h * (n / COLS) as f32 - scroll;
            if y > bottom || y + cell_h < top {
                continue;
            }
            let r = rect(x, y, w, w);
            self.tile(ui, cv, i, r, (n == s) as u8 as f32);
            let name = rect(x - 40.0 * u, y + w + 8.0 * u, w + 80.0 * u, 34.0 * u);
            ui.label(cv, F::Ui, name, &self.tiles[i].name, 21.0 * u, Color::WHITE.with_alpha(if n == s { 1.0 } else { 0.75 }), 1);
            if self.in_games(&self.tiles[i]) {
                ui.circle(cv, x + w - 4.0 * u, y + 4.0 * u, 9.0 * u, GREEN);
            }
            ui.hit(r, 100 + n as u32);
        }
        cv.reset_clip();
    }

    fn draw_rows(&mut self, ui: &mut Ui, cv: &mut Canvas, u: f32) {
        let s = self.sel[self.tab];
        let (h, w) = (92.0 * u, (1100.0 * u).min(ui.w - 180.0 * u));
        let x = (ui.w - w) / 2.0;
        let (top, bottom) = (200.0 * u, ui.h - 110.0 * u);
        let fit = ((bottom - top) / h).floor().max(1.0) as usize;
        let first = s.saturating_sub(fit - 1);
        for (n, r) in self.rows.iter().enumerate().skip(first).take(fit) {
            let b = rect(x, top + h * (n - first) as f32, w, h - 12.0 * u);
            let on = n == s;
            ui.round(cv, b, 20.0 * u, Color::WHITE.with_alpha(if on { 0.92 } else { 0.08 }));
            let c = if on { Color::rgb(0x14, 0x14, 0x1A) } else { Color::WHITE };
            let inner = |f: f32, g: f32| rect(x + 30.0 * u + w * f, b.y as f32, w * g - 60.0 * u, b.h as f32);
            ui.label(cv, F::Bold, inner(0.0, 0.5), &r.title, 26.0 * u, c, 0);
            ui.label(cv, F::Ui, inner(0.45, 0.55), &r.sub, 21.0 * u, c.with_alpha(0.72), 2);
            ui.hit(b, 100 + n as u32);
        }
    }

    fn draw_osk(&mut self, ui: &mut Ui, cv: &mut Canvas, u: f32) {
        let Some(o) = &self.osk else { return };
        let (key, gap) = (84.0 * u, 10.0 * u);
        let w = 11.0 * (key + gap) - gap;
        let (x, y) = ((ui.w - w) / 2.0, 190.0 * u);
        ui.text(cv, F::Bold, x, y, &format!("Passwort für „{}“", o.ssid), 34.0 * u, Color::WHITE);
        // Nur das letzte Zeichen ist lesbar
        let n = o.text.chars().count();
        let dots: String = o.text.chars().enumerate().map(|(i, c)| if i + 1 == n { c } else { '•' }).collect();
        let field = rect(x, y + 60.0 * u, w, 70.0 * u);
        ui.round(cv, field, 16.0 * u, Color::WHITE.with_alpha(0.12));
        ui.label(cv, F::Mono, rect(x + 24.0 * u, field.y as f32, w - 48.0 * u, field.h as f32), &dots, 30.0 * u, Color::WHITE, 0);
        let top = y + 156.0 * u;
        let mut put = |r: usize, c: usize, b: Rect, label: &str, lit: bool| {
            let on = o.at == (r, c);
            ui.round(cv, b, 14.0 * u, Color::WHITE.with_alpha(if on { 0.92 } else if lit { 0.34 } else { 0.10 }));
            ui.label(cv, F::Ui, b, label, 27.0 * u, if on { Color::rgb(0x14, 0x14, 0x1A) } else { Color::WHITE }, 1);
            ui.hit(b, 10_000 + (r * 100 + c) as u32);
        };
        let line = 66.0 * u;
        for (r, keys) in KEYS.iter().enumerate() {
            for (c, ch) in keys.chars().enumerate() {
                let t = if o.shift && ch != 'ß' { ch.to_uppercase().to_string() } else { ch.to_string() };
                put(r, c, rect(x + (key + gap) * c as f32, top + (line + gap) * r as f32, key, line), &t, false);
            }
        }
        let ww = (w - 3.0 * gap) / 4.0;
        for (c, t) in WIDE.iter().enumerate() {
            put(KEYS.len(), c, rect(x + (ww + gap) * c as f32, top + (line + gap) * KEYS.len() as f32, ww, line), t, c == 0 && o.shift);
        }
    }
}

impl App for Konsole {
    fn draw(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        let u = (ui.h / 1080.0).min(ui.w / 1600.0);
        if self.back.as_ref().is_none_or(|b| (b.w, b.h) != (cv.w, cv.h)) {
            let mut b = glass::aurora(cv.w, cv.h);
            let all = b.canvas().bounds();
            b.canvas().fill_rect(all, Color::rgb(0x08, 0x08, 0x10).with_alpha(0.62));
            self.back = Some(b);
        }
        if let Some(b) = &self.back {
            cv.copy_image(b, 0, 0);
        }
        // Kopfzeile: Bereiche links, Uhr rechts
        let mut x = 90.0 * u;
        for (i, t) in TABS.iter().enumerate() {
            let w = ui.width(F::Bold, t, 27.0 * u) + 48.0 * u;
            let r = rect(x, 66.0 * u, w, 58.0 * u);
            let on = i == self.tab;
            ui.round(cv, r, 29.0 * u, Color::WHITE.with_alpha(if on { 0.18 } else { 0.0 }));
            ui.label(cv, F::Bold, r, t, 27.0 * u, Color::WHITE.with_alpha(if on { 1.0 } else { 0.6 }), 1);
            ui.hit(r, 1 + i as u32);
            x += w + 8.0 * u;
        }
        let unix = now_unix();
        let clock = DateTime::from_unix(unix + self.zone.offset_at(unix) as i64).time_hm();
        ui.label(cv, F::Bold, rect(ui.w - 390.0 * u, 66.0 * u, 300.0 * u, 58.0 * u), &clock, 32.0 * u, Color::WHITE, 2);

        if self.osk.is_some() {
            self.draw_osk(ui, cv, u);
        } else {
            match self.tab {
                GAMES => self.draw_games(ui, cv, u),
                APPS => self.draw_apps(ui, cv, u),
                _ => self.draw_rows(ui, cv, u),
            }
        }
        // Fußzeile: Meldung oder Bedienung
        let foot = rect(90.0 * u, ui.h - 84.0 * u, ui.w - 180.0 * u, 44.0 * u);
        let help = match (self.osk.is_some(), self.tab) {
            (true, _) => "Unten: Zeichen   ·   Rechts: abbrechen   ·   Oben oder links: löschen   ·   L1/R1: Umschalt",
            (_, GAMES) => "Unten: starten   ·   Oben oder links: aus Spiele entfernen   ·   L1/R1: Bereich",
            (_, APPS) => "Unten: starten   ·   Oben oder links: unter Spiele zeigen oder entfernen   ·   L1/R1: Bereich",
            _ => "Unten: wählen   ·   Rechts: zurück   ·   L1/R1: Bereich",
        };
        let text = self.note.as_ref().map_or(help, |n| n.0.as_str());
        ui.label(cv, F::Ui, foot, text, 21.0 * u, Color::WHITE.with_alpha(0.7), 0);
        if self.pads.any() {
            ui.label(cv, F::Ui, foot, "Controller verbunden", 21.0 * u, Color::WHITE.with_alpha(0.7), 2);
        }
    }

    fn press(&mut self, ui: &mut Ui, id: u32) {
        match id {
            1..=5 => {
                self.osk = None;
                self.go_tab(id as usize - 1);
            }
            10_000.. => {
                if let Some(o) = &mut self.osk {
                    o.at = ((id - 10_000) as usize / 100, (id - 10_000) as usize % 100);
                    self.osk_nav(Nav::Ok);
                }
            }
            100.. => {
                let n = (id - 100) as usize;
                let same = std::mem::replace(&mut self.sel[self.tab], n) == n;
                // Kacheln: erster Klick wählt, zweiter startet
                if same || self.tab > APPS {
                    self.act(ui);
                }
            }
            _ => {}
        }
    }

    fn scroll(&mut self, ui: &mut Ui, dy: f32) -> bool {
        if self.osk.is_none() {
            let (back, on) = if self.tab == GAMES { (Nav::Left, Nav::Right) } else { (Nav::Up, Nav::Down) };
            self.nav(ui, if dy < 0.0 { back } else { on });
        }
        true
    }

    fn key(&mut self, ui: &mut Ui, key: Key) {
        // Mit echter Tastatur wird das Passwort einfach getippt
        if let (Some(o), Key::Char(c)) = (&mut self.osk, key) {
            return o.text.push(c);
        }
        let typing = self.osk.is_some();
        let n = match key {
            Key::Up => Nav::Up,
            Key::Down => Nav::Down,
            Key::Left => Nav::Left,
            Key::Right => Nav::Right,
            Key::Enter if typing => return self.connect(),
            Key::Enter | Key::Char(' ') => Nav::Ok,
            Key::Escape => Nav::Back,
            Key::Tab => Nav::Next,
            Key::Backspace | Key::Delete => Nav::Alt,
            _ => return,
        };
        self.nav(ui, n);
    }

    fn focus(&mut self, ui: &mut Ui, on: bool) {
        self.focus = on;
        // Im Spiel nicht mitlesen: kostet sonst bei jeder Stickbewegung Rechenzeit
        if !on {
            self.pads.close();
        }
        ui.dirty = true;
    }

    fn fds(&self) -> Vec<i32> {
        self.pads.fds()
    }

    fn tick(&mut self, ui: &mut Ui) {
        if !std::mem::replace(&mut self.started, true) {
            ui.full = true;
        }
        if let Some(r) = self.bt_run.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.bt_run = None;
            match r {
                Ok(t) => self.bt = t,
                Err(e) => self.say(e),
            }
            self.refresh();
            ui.dirty = true;
        }
        if !self.focus {
            return;
        }
        let now = ticks();
        for n in self.pads.read(now) {
            self.nav(ui, n);
        }
        if now >= self.polled + 1000 {
            self.polled = now;
            self.pads.rescan();
            if self.note.as_ref().is_some_and(|n| now > n.1) {
                self.note = None;
            }
            if self.tab > APPS {
                self.refresh();
            }
            ui.dirty = true;
        }
    }

    fn timeout(&self) -> i32 {
        match (self.focus, self.pads.holding(), self.bt_run.is_some()) {
            (true, true, _) => 30,
            (true, ..) => 1000,
            (_, _, true) => 500,
            _ => -1,
        }
    }

    fn title(&self) -> String {
        "Konsolen-Modus".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spiele_aufnehmen_und_entfernen() {
        let conf = std::env::temp_dir().join(format!("konsole-{}.conf", std::process::id()));
        let apps = || ["a|Spiel|game", "b|Büro|office"].map(|l| { let f: Vec<&str> = l.split('|').collect(); parse(f[0], &format!("name = {}\nexec = true\ncategory = {}", f[1], f[2])).unwrap() }).into();
        let mut k = Konsole::with(apps(), conf.clone());
        let names = |k: &Konsole| k.shown().iter().map(|&i| k.tiles[i].id.clone()).collect::<Vec<_>>();
        assert_eq!(names(&k), ["a"]);
        let at = |k: &Konsole, id: &str| k.tiles.iter().position(|t| t.id == id).unwrap();
        let (a, b) = (at(&k, "a"), at(&k, "b"));
        k.toggle_game(b);
        k.toggle_game(a);
        assert_eq!(names(&k), ["b"]);
        assert_eq!(names(&Konsole::with(apps(), conf.clone())), ["b"], "bleibt nach dem Neustart");
        k.toggle_game(a);
        k.toggle_game(b);
        assert!(k.marks.is_empty() && names(&k) == ["a"]);
        let _ = std::fs::remove_file(conf);
    }

    #[test]
    fn listen_lesen() {
        let w = wifi_rows("state=connected\nssid=A\nnet=-50\twpa2\t1\tA\nnet=-60\twpa3\t0\tB\nnet=-60\twpa2\t1\tC\nnet=-80\tveraltet\t0\tD\nkaputt\n");
        let acts: Vec<&Act> = w.iter().skip(1).map(|r| &r.act).collect();
        assert_eq!(acts, [&Act::Net("disconnect".into()), &Act::Password("B".into()), &Act::Net("connect\nC\n".into()), &Act::None]);
        let b = bt_rows("adapter=1\nstrom=1\ngeraet=AA:BB\t1\t0\t1\t1\tinput-gaming\tPad\n", false);
        assert_eq!((b.len(), &b[2].act), (3, &Act::Bt(vec!["verbinden".into(), "AA:BB".into()])));
        assert_eq!(bt_rows("adapter=0\n", false).len(), 1);
    }

    #[test]
    fn tastatur() {
        assert!(KEYS.iter().all(|k| k.chars().count() == 11));
        let mut k = Konsole::demo("konsole-tastatur");
        for n in [Nav::Next, Nav::Ok, Nav::Ok, Nav::Alt] {
            k.osk_nav(n);
        }
        assert_eq!(k.osk.as_ref().unwrap().text, "geheim12T");
        // Überall hin und zurück, ohne aus dem Raster zu fallen
        for n in [Nav::Up, Nav::Left, Nav::Down, Nav::Right].into_iter().cycle().take(200) {
            k.osk_nav(n);
            let (r, c) = k.osk.as_ref().unwrap().at;
            assert!(r < KEYS.len() && c < 11 || r == KEYS.len() && c < WIDE.len());
        }
    }
}
