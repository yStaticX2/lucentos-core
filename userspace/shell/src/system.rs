//! Verbindung des Kontrollzentrums zum System: Bluetooth, Tonausgabe, Helligkeit und
//! Wiedergabe. Alles Langsame läuft in eigenen Fäden; die Ergebnisse wecken die Hauptschleife.

use crate::desktop::{Action, Desktop, Levels, Media, Outcome};
use lsys::dbus::{self, V};
use lucent_ui::canvas::Image;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

enum Event {
    /// Ausgabe von `lucent-box bt …`, sonst die Fehlermeldung
    Bt(Result<String, String>),
    Outputs(String),
    Media(Option<Media>),
    /// Helligkeit des Geräts (None: lässt sich nicht stellen)
    Bright(Option<u8>),
    /// Kopiertes; mit Vorschau, wenn es ein Bild ist
    Clip(Arc<Vec<u8>>, Option<Image>),
    /// Bildschirmfoto gespeichert (PNG und kleine Vorschau)
    Shot(Result<(Arc<Vec<u8>>, Image, String), String>),
    /// Bildschirmaufnahme zu Ende
    Record(Outcome),
}

#[derive(Clone)]
struct Out {
    tx: Sender<Event>,
    wake: Arc<UnixStream>,
}

impl Out {
    fn send(&self, e: Event) {
        let _ = self.tx.send(e);
        let _ = (&*self.wake).write(&[1]);
    }
}

type Player = Arc<Mutex<Option<(UnixStream, String)>>>;

pub struct System {
    rx: Receiver<Event>,
    wake: UnixStream,
    out: Out,
    player: Player,
    bright: Sender<Option<u8>>,
    /// Ohne regelbaren Bildschirm dunkelt die Grafikkarte ab
    soft: bool,
    /// Für den Equalizer mithören?
    listen: Arc<AtomicBool>,
    /// Wiedergabe protokollieren (nur im Test)
    log: bool,
}

const ARCH: &str = "/data/arch/usr/bin";

/// `lucent-box …` ausführen. Die Shell sammelt ihre Kinder nicht selbst ein, deshalb zählt nur
/// die Ausgabe, nicht der Rückgabewert.
fn run_box(args: &[String]) -> Result<String, String> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut c = Command::new("/bin/lucent-box");
    c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    unsafe {
        c.pre_exec(|| {
            lsys::default_signal(lsys::SIGCHLD);
            Ok(())
        });
    }
    let mut p = c.spawn().map_err(|e| e.to_string())?;
    let (mut out, mut err) = (String::new(), String::new());
    if let Some(mut o) = p.stdout.take() {
        let _ = o.read_to_string(&mut out);
    }
    if let Some(mut e) = p.stderr.take() {
        let _ = e.read_to_string(&mut err);
    }
    if out.trim().is_empty() && !err.trim().is_empty() {
        return Err(err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("Fehler").trim_start_matches("lucent-box: ").to_string());
    }
    Ok(out)
}

fn running(name: &str) -> bool {
    std::fs::read_dir("/proc").map(|d| d.flatten().any(|e| std::fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim() == name))).unwrap_or(false)
}

/// Neue Datei schreiben, nie eine vorhandene überschreiben: „Name (2).png“. Antwort: der Name
pub fn write_new(dir: &std::path::Path, name: &str, data: &[u8]) -> std::io::Result<String> {
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    for n in 1.. {
        let name = if n == 1 { name.to_string() } else { format!("{stem} ({n}).{ext}") };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(&name)) {
            Ok(mut f) => return std::io::Write::write_all(&mut f, data).map(|_| name),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

impl System {
    pub fn start(levels: Arc<Mutex<Levels>>) -> Option<System> {
        let (tx, rx) = channel();
        let (wake, w2) = UnixStream::pair().ok()?;
        let _ = wake.set_nonblocking(true);
        let _ = w2.set_nonblocking(true);
        let out = Out { tx, wake: Arc::new(w2) };
        let player: Player = Arc::default();
        {
            let (out, player) = (out.clone(), player.clone());
            std::thread::spawn(move || media_loop(&out, &player));
        }
        // Helligkeit: None = nachfragen. Beim Ziehen zählt nur der letzte Wert.
        let (bright, jobs) = channel::<Option<u8>>();
        {
            let out = out.clone();
            std::thread::spawn(move || {
                while let Ok(mut job) = jobs.recv() {
                    while let Ok(j) = jobs.try_recv() {
                        job = j.or(job);
                    }
                    let cmd = job.map(|v| format!("helligkeit {v}")).unwrap_or_else(|| "helligkeit".into());
                    let got = lsys::request("/run/lucent/init.sock", cmd.as_bytes(), 4000).ok().and_then(|b| String::from_utf8_lossy(&b).trim().parse().ok());
                    if job.is_none() {
                        out.send(Event::Bright(got));
                    }
                }
            });
        }
        let listen: Arc<AtomicBool> = Arc::default();
        {
            let listen = listen.clone();
            std::thread::spawn(move || hear_loop(&listen, &levels));
        }
        let _ = bright.send(None);
        Some(System { listen, rx, wake, out, player, bright, soft: true, log: std::env::var_os("LUCENT_TEST").is_some() })
    }

    pub fn fd(&self) -> i32 {
        self.wake.as_raw_fd()
    }

    /// Kontrollzentrum geöffnet: Stand von Bluetooth, Ton und Bildschirm holen
    pub fn refresh(&self, desk: &mut Desktop) {
        let adapter = std::fs::read_dir("/sys/class/bluetooth").is_ok_and(|mut d| d.next().is_some());
        let installed = std::path::Path::new(ARCH).join("bluetoothctl").exists();
        if !adapter || !installed {
            desk.control_bt(adapter, installed, "");
        } else if running("bluetoothd") {
            self.bt("status");
        } else {
            // Dienst nur fürs Nachsehen nicht starten
            desk.control_bt(true, true, "adapter=1\nstrom=0\n");
        }
        if std::path::Path::new(ARCH).join("wpctl").exists() {
            self.outputs(None);
        }
        if !self.soft {
            let _ = self.bright.send(None);
        }
    }

    /// „an“, „aus“, „status“, „verbinden MAC“, „trennen MAC“
    pub fn bt(&self, cmd: &str) {
        let (out, cmd) = (self.out.clone(), cmd.to_string());
        std::thread::spawn(move || {
            let args: Vec<String> = std::iter::once("bt").chain(cmd.split(' ')).map(String::from).collect();
            let r = run_box(&args);
            let failed = r.is_err();
            out.send(Event::Bt(r));
            // Nach einem Fehler zeigt der wahre Stand, wie es weitergeht
            if failed && cmd != "status" {
                if let Ok(t) = run_box(&["bt".into(), "status".into()]) {
                    out.send(Event::Bt(Ok(t)));
                }
            }
        });
    }

    /// Ausgabegeräte lesen, vorher nach Wunsch eines davon wählen
    pub fn outputs(&self, pick: Option<u32>) {
        let out = self.out.clone();
        std::thread::spawn(move || {
            if let Some(id) = pick {
                let _ = run_box(&["ton".into(), "standard".into(), id.to_string()]);
            }
            out.send(Event::Outputs(run_box(&["ton".into(), "liste".into()]).unwrap_or_default()));
        });
    }

    pub fn save_shot(&self, img: Image, name: String) {
        let out = self.out.clone();
        std::thread::spawn(move || {
            let data = lucent_ui::png::encode_small(&img);
            let home = std::env::var("HOME").unwrap_or_else(|_| "/home/lucent".into());
            let dir = std::path::Path::new(&home).join("Bilder/Bildschirmfotos");
            let r = std::fs::create_dir_all(&dir).and_then(|_| write_new(&dir, &name, &data));
            out.send(Event::Shot(r.map(|name| (Arc::new(data), lucent_ui::wallpaper::cover(&img, 160, 100), name)).map_err(|e| e.to_string())));
        });
    }

    /// Nimmt das Ergebnis einer Bildschirmaufnahme entgegen
    pub fn recorded(&self) -> impl FnOnce(Outcome) + Send + 'static {
        let out = self.out.clone();
        move |r| out.send(Event::Record(r))
    }

    /// Kopiertes aus der App lesen (höchstens 16 MB, höchstens 3 s ohne neue Daten)
    pub fn capture(&self, fd: i32, image: bool) {
        use std::os::fd::FromRawFd;
        let out = self.out.clone();
        std::thread::spawn(move || {
            let mut f = unsafe { std::fs::File::from_raw_fd(fd) };
            let mut data = Vec::new();
            let mut buf = vec![0u8; 65536];
            loop {
                let mut p = [lsys::PollFd::new(fd)];
                if lsys::poll(&mut p, 3000).is_err() || !(p[0].readable() || p[0].hangup()) {
                    return;
                }
                match f.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) if data.len() + n <= 16 << 20 => data.extend_from_slice(&buf[..n]),
                    _ => return,
                }
            }
            if data.is_empty() {
                return;
            }
            let thumb = if image {
                let Some(i) = lucent_ui::png::decode(&data) else { return };
                Some(lucent_ui::wallpaper::cover(&i, 160, 100))
            } else {
                None
            };
            out.send(Event::Clip(Arc::new(data), thumb));
        });
    }

    pub fn listen(&self, on: bool) {
        self.listen.store(on, Ordering::Relaxed);
    }

    /// Befehl an das Programm, das gerade spielt („PlayPause“, „Next“, „Previous“)
    pub fn media(&self, member: &str) {
        let mut p = self.player.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((s, name)) = p.as_mut() {
            let m = call(u32::MAX, name, "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player", member, "", &[]);
            let _ = s.write_all(&m);
        }
    }

    /// Helligkeit stellen. Gibt zurück, wie stark die Grafikkarte abdunkeln soll (100 = gar nicht).
    pub fn brightness(&self, v: u8) -> Option<u8> {
        if self.soft {
            return Some(v);
        }
        let _ = self.bright.send(Some(v));
        None
    }

    /// Ergebnisse der Fäden übernehmen. `Some(v)`: Grafikkarte auf `v` Prozent abdunkeln
    pub fn drain(&mut self, desk: &mut Desktop, now: u64) -> Option<u8> {
        let mut b = [0u8; 64];
        while matches!(self.wake.read(&mut b), Ok(n) if n > 0) {}
        let mut dim = None;
        while let Ok(e) = self.rx.try_recv() {
            match e {
                Event::Bt(Ok(t)) => desk.control_bt(!t.contains("adapter=0"), true, &t),
                Event::Bt(Err(e)) => desk.control_bt_error(e),
                Event::Outputs(t) => desk.control_outputs(&t),
                Event::Media(t) => {
                    if let Some(t) = t.as_ref().filter(|_| self.log) {
                        eprintln!("lucent-shell: Wiedergabe „{}“ von „{}“, läuft: {}, Bild: {}", t.title, t.artist, t.playing, t.art.is_some());
                    }
                    desk.control_media(t.map(|t| Media { at: now, ..t }));
                }
                Event::Bright(Some(v)) => {
                    self.soft = false;
                    desk.control_brightness(v);
                }
                Event::Bright(None) if self.soft => {
                    let v = desk.settings.num("display.brightness", 100.0).clamp(10.0, 100.0) as u8;
                    desk.control_brightness(v);
                    dim = Some(v);
                }
                Event::Bright(None) => {}
                Event::Shot(Ok((data, thumb, name))) => {
                    desk.actions.push(Action::Clip(data.clone(), true, true));
                    desk.clip_add(data, Some(thumb));
                    desk.notify("files", "Bildschirmfoto gespeichert", &name, now);
                }
                Event::Shot(Err(e)) => desk.notify("files", "Bildschirmfoto nicht gespeichert", &e, now),
                Event::Record(r) => desk.recorded(r, now),
                Event::Clip(data, thumb) => {
                    desk.actions.push(Action::Clip(data.clone(), thumb.is_some(), false));
                    desk.clip_add(data, thumb);
                }
            }
        }
        dim
    }
}

// ---------------------------------------------------------------- Equalizer

/// Mithören, was aus den Lautsprechern kommt, solange der Equalizer zu sehen ist. Gespeichert
/// oder weitergegeben wird nichts davon, nur die Höhe der Säulen.
fn hear_loop(on: &AtomicBool, levels: &Mutex<Levels>) {
    let nap = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
    loop {
        if !on.load(Ordering::Relaxed) || !std::path::Path::new(ARCH).join("parec").exists() {
            nap(400);
            continue;
        }
        let from = std::time::Instant::now();
        hear(on, levels);
        // Gleich wieder vorbei: es geht gerade nicht (Tondienst startet noch)
        if from.elapsed().as_secs() < 3 {
            nap(5000);
        }
    }
}

fn hear(on: &AtomicBool, levels: &Mutex<Levels>) {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut c = Command::new("/bin/lucent-box");
    c.args(["ton", "hoeren"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    unsafe {
        c.pre_exec(|| {
            lsys::default_signal(lsys::SIGCHLD);
            lsys::default_signal(13); // SIGPIPE: endet, sobald hier niemand mehr liest
            Ok(())
        });
    }
    let Ok(mut p) = c.spawn() else { return };
    let Some(mut o) = p.stdout.take() else { return };
    let mut s = lucent_ui::spectrum::Spectrum::default();
    let mut buf = [0u8; 4096];
    let mut left = 0;
    let mut idle: Option<std::time::Instant> = None;
    loop {
        let n = match o.read(&mut buf[left..]) {
            Ok(n) if n > 0 => n + left,
            _ => return,
        };
        let v: Vec<f32> = buf[..n].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
        // Ein halber Wert am Ende gehört zum nächsten Stück
        left = n % 2;
        buf[0] = buf[n - 1];
        s.push(&v);
        let b = s.bands();
        if let Ok(mut l) = levels.lock() {
            (l.v, l.n) = (b, l.n + 1);
        }
        if on.load(Ordering::Relaxed) {
            idle = None;
        } else if idle.get_or_insert_with(std::time::Instant::now).elapsed().as_secs() >= 3 {
            return;
        }
    }
}

// ---------------------------------------------------------------- Wiedergabe (MPRIS)

const PREFIX: &str = "org.mpris.MediaPlayer2.";

fn call(serial: u32, dest: &str, path: &str, iface: &str, member: &str, sig: &str, body: &[u8]) -> Vec<u8> {
    dbus::frame(1, serial, &[(1, "o", path), (6, "s", dest), (2, "s", iface), (3, "s", member)], 0, sig, body)
}

fn to_bus(serial: u32, member: &str, arg: Option<&str>) -> Vec<u8> {
    let mut b = Vec::new();
    if let Some(a) = arg {
        dbus::put_str(&mut b, a);
    }
    call(serial, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", member, if arg.is_some() { "s" } else { "" }, &b)
}

fn media_loop(out: &Out, player: &Player) {
    loop {
        let sock = dbus::wait_session();
        let _ = watch(&sock, out, player);
        *player.lock().unwrap_or_else(|e| e.into_inner()) = None;
        out.send(Event::Media(None));
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}

/// Dem Sitzungsbus zuhören, welche Programme etwas abspielen
fn watch(sock: &std::path::Path, out: &Out, player: &Player) -> std::io::Result<()> {
    let mut s = dbus::connect(sock)?;
    s.write_all(&to_bus(1, "Hello", None))?;
    s.write_all(&to_bus(2, "AddMatch", Some("type='signal',path='/org/mpris/MediaPlayer2'")))?;
    s.write_all(&to_bus(3, "AddMatch", Some("type='signal',member='NameOwnerChanged',arg0namespace='org.mpris.MediaPlayer2'")))?;
    s.write_all(&to_bus(4, "ListNames", None))?;
    let mut serial = 10u32;
    let mut asked: HashMap<u32, String> = HashMap::new();
    let mut tracks: Vec<(String, Media, String)> = Vec::new();
    let mut shown: Option<(String, Media, String)> = None;
    let mut art: (String, Option<Arc<Image>>) = Default::default();
    loop {
        let Some(m) = dbus::receive(&mut s)? else { continue };
        let mut ask: Vec<String> = Vec::new();
        match (m.kind, m.member.as_str()) {
            (2, _) if m.reply == 4 => ask = m.args.first().map(|l| l.list().iter().filter_map(|v| v.str()).filter(|n| n.starts_with(PREFIX)).map(String::from).collect()).unwrap_or_default(),
            (2, _) => {
                let Some(name) = asked.remove(&m.reply) else { continue };
                let Some((t, url)) = m.args.first().map(|a| parse_track(&name, a)) else { continue };
                match tracks.iter_mut().find(|x| x.0 == name) {
                    Some(x) => (x.1, x.2) = (t, url),
                    None => tracks.push((name, t, url)),
                }
            }
            (3, _) => {
                asked.remove(&m.reply);
                continue;
            }
            (4, "NameOwnerChanged") => {
                let (Some(name), Some(owner)) = (m.args.first().and_then(|a| a.str()), m.args.get(2).and_then(|a| a.str())) else { continue };
                if owner.is_empty() {
                    tracks.retain(|t| t.0 != name);
                } else {
                    ask.push(name.to_string());
                }
            }
            // Absender ist ein Kurzname (:1.42): einfach alle bekannten neu fragen
            (4, "PropertiesChanged" | "Seeked") => ask = tracks.iter().map(|t| t.0.clone()).collect(),
            _ => continue,
        }
        for name in ask {
            if asked.values().filter(|n| **n == name).count() >= 2 {
                continue; // Antwort steht noch aus, danach ist der Stand aktuell genug
            }
            serial += 1;
            let mut b = Vec::new();
            dbus::put_str(&mut b, "org.mpris.MediaPlayer2.Player");
            s.write_all(&call(serial, &name, "/org/mpris/MediaPlayer2", "org.freedesktop.DBus.Properties", "GetAll", "s", &b))?;
            asked.insert(serial, name);
        }
        // Was läuft, geht vor; sonst bleibt das zuletzt gezeigte
        let pick = tracks.iter().find(|t| t.1.playing).or_else(|| tracks.iter().find(|t| shown.as_ref().is_some_and(|s| s.0 == t.0))).or_else(|| tracks.iter().find(|t| !t.1.title.is_empty())).cloned();
        if pick != shown {
            *player.lock().unwrap_or_else(|e| e.into_inner()) = match &pick {
                Some(p) => Some((s.try_clone()?, p.0.clone())),
                None => None,
            };
            if let Some(p) = &pick {
                if p.2 != art.0 {
                    art = (p.2.clone(), load_art(&p.2).map(Arc::new));
                }
            }
            out.send(Event::Media(pick.as_ref().map(|p| Media { art: art.1.clone(), ..p.1.clone() })));
            shown = pick;
        }
    }
}

/// Eigenschaften eines Players → Titel und Adresse des Bildes
fn parse_track(name: &str, v: &V) -> (Media, String) {
    let text = |v: Option<&V>| match v {
        Some(V::S(s)) => s.clone(),
        Some(V::L(l)) => l.iter().filter_map(|x| x.str()).collect::<Vec<_>>().join(", "),
        _ => String::new(),
    };
    let num = |v: Option<&V>| if let Some(V::N(n)) = v { *n } else { 0 };
    let meta = v.get("Metadata");
    let field = |k: &str| meta.and_then(|m| m.get(k));
    let short = name[PREFIX.len()..].split('.').next().unwrap_or("");
    let mut app = short.to_string();
    if let Some(f) = app.get_mut(0..1) {
        f.make_ascii_uppercase();
    }
    let m = Media {
        app,
        title: text(field("xesam:title")),
        artist: text(field("xesam:artist")),
        playing: text(v.get("PlaybackStatus")) == "Playing",
        next: num(v.get("CanGoNext")) != 0,
        prev: num(v.get("CanGoPrevious")) != 0,
        // Mikrosekunden; negative Werte gibt es bei Livestreams
        len: (num(field("mpris:length")) as i64).max(0) as u64 / 1000,
        pos: (num(v.get("Position")) as i64).max(0) as u64 / 1000,
        at: 0,
        art: None,
    };
    (m, text(field("mpris:artUrl")))
}

/// Nur Bilder auf diesem Rechner; aus dem Netz lädt die Shell nichts nach
fn load_art(url: &str) -> Option<Image> {
    let p = url.starts_with("file://").then(|| dbus::from_uri(url)).flatten()?;
    if std::fs::metadata(&p).ok()?.len() > 8 << 20 {
        return None;
    }
    let img = lucent_ui::wallpaper::load_file(&p.to_string_lossy()).ok()?;
    Some(lucent_ui::wallpaper::cover(&img, 160, 160))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titel_lesen() {
        let d = |v: Vec<(&str, V)>| V::L(v.into_iter().map(|(k, v)| V::L(vec![V::S(k.into()), v])).collect());
        let meta = d(vec![("xesam:title", V::S("Lied".into())), ("xesam:artist", V::L(vec![V::S("A".into()), V::S("B".into())])), ("mpris:length", V::N(200_000_000)), ("mpris:artUrl", V::S("file:///tmp/a.png".into()))]);
        let (t, url) = parse_track("org.mpris.MediaPlayer2.firefox.instance_1", &d(vec![("PlaybackStatus", V::S("Playing".into())), ("CanGoNext", V::N(1)), ("Position", V::N(5_000_000)), ("Metadata", meta)]));
        assert_eq!((t.app.as_str(), t.title.as_str(), t.artist.as_str()), ("Firefox", "Lied", "A, B"));
        assert!(t.playing && t.next && !t.prev);
        assert_eq!((t.len, t.pos, url.as_str()), (200_000, 5_000, "file:///tmp/a.png"));
        // Livestream: negative Länge; leere Antwort
        let (t, _) = parse_track("org.mpris.MediaPlayer2.x", &d(vec![("Metadata", d(vec![("mpris:length", V::N(u64::MAX))]))]));
        assert_eq!((t.len, t.playing), (0, false));
        assert_eq!(parse_track("org.mpris.MediaPlayer2.", &V::L(vec![])).0.title, "");
    }

    #[test]
    fn foto_ueberschreibt_nichts() {
        let dir = std::env::temp_dir().join(format!("lucent-foto-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(write_new(&dir, "A 1.2.png", b"eins").unwrap(), "A 1.2.png");
        assert_eq!(write_new(&dir, "A 1.2.png", b"zwei").unwrap(), "A 1.2 (2).png");
        assert_eq!(std::fs::read(dir.join("A 1.2.png")).unwrap(), b"eins");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
