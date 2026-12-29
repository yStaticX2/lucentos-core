//! Videos abspielen. Lesen und Entschlüsseln übernimmt `ffmpeg` aus dem Arch-Container; hier
//! kommen fertige Bilder und Töne an, laufen im Takt und gehen an Fenster und `pw-cat`.

use lucent_ui::canvas::Image;
use lucent_ui::json::Json;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const RATE: f64 = 48_000.0;
/// Ton geht in Häppchen von 1024 Proben zu zweimal 16 Bit hinaus
const BLOCK: usize = 4096;
/// So lange nach dem Abgeben ist ein Häppchen zu hören (Pipe, pw-cat, PipeWire), in Sekunden
const LAG: f64 = 0.075;
/// Mehr Bilder je Sekunde und Bildpunkte rechnet der Abspieler nicht
const FPS: f64 = 60.0;
const DOTS: f64 = 1920.0 * 1080.0;

/// Programm aus dem Container; in Tests läuft diese App schon darin
fn tool(name: &str) -> Command {
    let direct = Path::new("/usr/bin").join(name);
    let mut c = if direct.exists() { Command::new(direct) } else { Command::new("/bin/lucent-box") };
    if c.get_program() == "/bin/lucent-box" {
        c.args(["run", name]);
    }
    c.stdin(Stdio::null()).stderr(Stdio::null());
    c
}

/// Ist der Baustein für Videos installiert?
pub fn ready() -> bool {
    ["/data/arch/usr/bin/ffmpeg", "/usr/bin/ffmpeg"].iter().any(|p| Path::new(p).exists())
}

/// Puffer einer Pipe einstellen (F_SETPIPE_SZ)
fn pipe_size(f: &impl AsRawFd, bytes: usize) {
    let _ = lsys::fcntl(f.as_raw_fd(), 1031, bytes);
}

/// Beendet das Programm, sobald es niemand mehr braucht
struct Kid(Option<Child>);

impl Drop for Kid {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            // Das Aufräumen auf der Grafikkarte dauert: Die Oberfläche wartet nicht darauf
            std::thread::spawn(move || c.wait());
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    /// Größe, wie sie zu sehen ist (gedreht, mit richtigem Seitenverhältnis)
    pub w: f64,
    pub h: f64,
    pub fps: f64,
    pub len: f64,
    pub sound: bool,
}

/// Antwort von `ffprobe -of json`
fn parse(text: &str) -> Option<Info> {
    let j = Json::parse(text).ok()?;
    let num = |v: Option<&Json>| match v {
        Some(Json::Num(n)) => Some(*n),
        Some(Json::Str(s)) => s.parse().ok(),
        _ => None,
    };
    // „30000/1001“ oder „4:3“
    let ratio = |s: Option<&str>| {
        let (a, b) = s?.split_once(['/', ':'])?;
        let r = a.parse::<f64>().ok()? / b.parse::<f64>().ok()?;
        (r.is_finite() && r > 0.0).then_some(r)
    };
    let streams = j.get("streams")?.arr();
    let kind = |s: &&Json, k: &str| s.str("codec_type") == Some(k);
    // Titelbilder in Musikdateien sind keine Videos
    let v = streams.iter().filter(|s| kind(s, "video")).find(|s| num(s.get("disposition").and_then(|d| d.get("attached_pic"))) != Some(1.0))?;
    let (mut w, mut h) = (num(v.get("width"))? * ratio(v.str("sample_aspect_ratio")).unwrap_or(1.0), num(v.get("height"))?);
    let turn = v.get("side_data_list").map_or(&[][..], |l| l.arr()).iter().find_map(|s| num(s.get("rotation"))).unwrap_or(0.0);
    if (turn / 90.0).round() as i64 % 2 != 0 {
        (w, h) = (h, w);
    }
    let len = num(j.get("format").and_then(|f| f.get("duration"))).unwrap_or(0.0).max(0.0);
    let fps = ratio(v.str("avg_frame_rate")).or(ratio(v.str("r_frame_rate"))).unwrap_or(25.0).clamp(1.0, FPS);
    (w >= 1.0 && h >= 1.0).then_some(Info { w, h, fps, len, sound: streams.iter().any(|s| kind(&s, "audio")) })
}

fn probe(p: &Path) -> Result<Info, String> {
    let mut c = tool("ffprobe");
    c.args(["-v", "error", "-show_entries", "stream=codec_type,width,height,sample_aspect_ratio,avg_frame_rate,r_frame_rate:stream_disposition=attached_pic:stream_side_data=rotation:format=duration", "-of", "json"]).arg(plain(p));
    let o = c.output().map_err(|e| format!("Video lässt sich nicht lesen: {e}"))?;
    parse(&String::from_utf8_lossy(&o.stdout)).ok_or_else(|| "Dieses Video lässt sich nicht lesen".into())
}

/// Pfad so, dass ffmpeg ihn immer als Datei nimmt, nie als Adresse oder Schalter
fn plain(p: &Path) -> std::ffi::OsString {
    let mut s = std::ffi::OsString::from("file:");
    s.push(p);
    s
}

pub struct Frame {
    /// Zeit im Video, in Sekunden
    pub t: f64,
    pub img: Image,
}

/// Bilder ab einer Stelle, in fester Größe. Rechnet höchstens drei voraus.
struct Reel {
    rx: Receiver<Frame>,
    back: Sender<Image>,
    _kid: Kid,
}

impl Reel {
    fn open(p: &Path, i: &Info, from: f64, (w, h): (i32, i32)) -> Option<Reel> {
        let mut c = tool("ffmpeg");
        c.args(["-v", "error", "-nostdin", "-hwaccel", "auto", "-ss", &format!("{from:.3}"), "-i"]).arg(plain(p));
        c.args(["-map", "0:V:0", "-an", "-sn", "-vf", &format!("fps={:.6}:start_time=0,scale={w}:{h}:flags=bilinear,setsar=1", i.fps), "-pix_fmt", "bgra", "-f", "rawvideo", "-"]);
        let mut child = c.stdout(Stdio::piped()).spawn().ok()?;
        let out = child.stdout.take();
        let kid = Kid(Some(child));
        let mut out = out?;
        pipe_size(&out, 1 << 20);
        let (tx, rx) = sync_channel(3);
        let (back, used) = channel::<Image>();
        let fps = i.fps;
        std::thread::spawn(move || {
            for n in 0u64.. {
                let mut img = used.try_recv().unwrap_or_else(|_| Image::new(w, h));
                // Dieselben Bytes wie Image::px: B, G, R, A
                let px = unsafe { std::slice::from_raw_parts_mut(img.px.as_mut_ptr() as *mut u8, img.px.len() * 4) };
                if out.read_exact(px).is_err() || tx.send(Frame { t: from + n as f64 / fps, img }).is_err() {
                    return;
                }
            }
        });
        Some(Reel { rx, back, _kid: kid })
    }
}

/// Lautsprecher: läuft durch, solange das Video offen ist, und spielt bei Pause Stille. So geht
/// es ohne Verzögerung weiter, und PipeWire wartet nie auf ausbleibende Daten.
struct Speaker {
    tx: Sender<Order>,
    volume: Arc<AtomicU32>,
    /// Wann welche Stelle zuletzt abgegeben wurde
    at: Arc<Mutex<Option<(Instant, f64)>>>,
}

/// Entschlüsselter Ton als Strom von Proben
struct Song {
    out: ChildStdout,
    _kid: Kid,
}

impl Song {
    fn open(mut c: Command) -> Option<Song> {
        let mut child = c.stdout(Stdio::piped()).spawn().ok()?;
        let out = child.stdout.take();
        let kid = Kid(Some(child));
        Some(Song { out: out?, _kid: kid })
    }

    /// Liegen Daten bereit (oder ist der Ton zu Ende)?
    fn waiting(&self) -> bool {
        let mut p = [lsys::PollFd::new(self.out.as_raw_fd())];
        let _ = lsys::poll(&mut p, 5);
        p[0].readable() || p[0].hangup()
    }
}

enum Order {
    /// Ton ab dieser Stelle bereitlegen
    Load(Option<Song>, f64),
    Play(bool),
}

/// Lautstärke ohne Knacken: über das Häppchen hinweg von `a` nach `b`
fn fade(d: &mut [u8], a: f32, b: f32) {
    let n = (d.len() / 4).max(1) as f32;
    for (i, f) in d.chunks_exact_mut(4).enumerate() {
        let v = a + (b - a) * (i as f32 + 1.0) / n;
        for s in f.chunks_exact_mut(2) {
            let x = i16::from_le_bytes([s[0], s[1]]) as f32 * v;
            s.copy_from_slice(&(x as i16).to_le_bytes());
        }
    }
}

impl Speaker {
    fn new() -> Speaker {
        let (tx, rx) = channel();
        let volume = Arc::new(AtomicU32::new(1.0f32.to_bits()));
        let at = Arc::new(Mutex::new(None));
        let (vol, told) = (volume.clone(), at.clone());
        std::thread::spawn(move || {
            let mut c = tool("pw-cat");
            c.args(["--playback", "--raw", "--rate", "48000", "--channels", "2", "--format", "s16", "--latency", "20ms", "--media-category", "Playback", "--media-role", "Movie", "-"]);
            let Ok(mut child) = c.stdin(Stdio::piped()).stdout(Stdio::null()).spawn() else { return };
            let to = child.stdin.take();
            let _kid = Kid(Some(child));
            let Some(mut to) = to else { return };
            pipe_size(&to, BLOCK);
            let mut song: Option<Song> = None;
            let (mut pos, mut on, mut last) = (0.0, false, 0.0f32);
            loop {
                loop {
                    match rx.try_recv() {
                        Ok(Order::Load(k, p)) => {
                            (song, pos) = (k, p);
                            *told.lock().unwrap() = None;
                        }
                        Ok(Order::Play(p)) => {
                            on = p;
                            *told.lock().unwrap() = None;
                        }
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => return,
                    }
                }
                let (mut d, mut heard) = ([0u8; BLOCK], false);
                let want = if on { f32::from_bits(vol.load(Relaxed)).powi(3) } else { 0.0 };
                // Nach dem Anhalten noch ein Häppchen zum Ausblenden
                if on || last > 0.0 {
                    let late = song.as_ref().is_some_and(|s| !s.waiting());
                    if late {
                        // Noch nichts da: lieber Stille als PipeWire warten lassen
                        last = 0.0;
                    } else if song.as_mut().is_some_and(|s| s.out.read_exact(&mut d).is_ok()) {
                        fade(&mut d, last, want);
                        pos += BLOCK as f64 / 4.0 / RATE;
                        last = want;
                        heard = on;
                    } else {
                        (song, d, last) = (None, [0; BLOCK], 0.0);
                    }
                }
                if to.write_all(&d).is_err() {
                    return;
                }
                if heard {
                    *told.lock().unwrap() = Some((Instant::now(), pos));
                }
            }
        });
        Speaker { tx, volume, at }
    }

    fn load(&self, p: &Path, from: f64) {
        let mut c = tool("ffmpeg");
        c.args(["-v", "error", "-nostdin", "-ss", &format!("{from:.3}"), "-i"]).arg(plain(p));
        c.args(["-map", "0:a:0", "-vn", "-sn", "-af", "aresample=48000:async=1:first_pts=0", "-ac", "2", "-f", "s16le", "-"]);
        let _ = self.tx.send(Order::Load(Song::open(c), from));
    }
}

/// Uhr des Videos: steht oder läuft ab einer Stelle
#[derive(Clone, Copy)]
struct Clock {
    pos: f64,
    since: Option<Instant>,
}

impl Clock {
    fn at(&self, now: Instant) -> f64 {
        self.pos + self.since.map_or(0.0, |s| now.saturating_duration_since(s).as_secs_f64())
    }

    /// Neue Stelle, Laufen oder Stehen bleibt
    fn set(&mut self, pos: f64, now: Instant) {
        self.pos = pos;
        self.since = self.since.map(|_| now);
    }
}

pub struct Player {
    path: PathBuf,
    pub info: Info,
    size: (i32, i32),
    reel: Option<Reel>,
    speaker: Option<Speaker>,
    clock: Clock,
    pub playing: bool,
    /// Nach einem Sprung: Die Uhr wartet auf das erste Bild
    waiting: bool,
    pub ended: bool,
    /// Es kam kein einziges Bild
    pub broken: bool,
    /// Bild für gleich
    next: Option<Frame>,
    pub shown: Option<Frame>,
    volume: f32,
}

/// Bildgröße für eine Fläche in Bildschirmpunkten: ganz zu sehen, gerade Zahlen für ffmpeg
pub fn fitting(i: &Info, w: f64, h: f64) -> (i32, i32) {
    let k = (w / i.w).min(h / i.h).min((DOTS / (i.w * i.h)).sqrt()).max(0.001);
    let even = |v: f64| ((v * k / 2.0).round() as i32 * 2).max(2);
    (even(i.w), even(i.h))
}

impl Player {
    /// Öffnen dauert einen Moment (`ffprobe`): in einem eigenen Faden rufen
    pub fn open(path: &Path) -> Result<Player, String> {
        if !ready() {
            return Err(MISSING.into());
        }
        let info = probe(path)?;
        Ok(Player { path: path.into(), info, size: (0, 0), reel: None, speaker: None, clock: Clock { pos: 0.0, since: None }, playing: false, waiting: true, ended: false, broken: false, next: None, shown: None, volume: 1.0 })
    }

    /// Passende Größe; beim ersten Mal kommt damit das erste Bild
    pub fn resize(&mut self, size: (i32, i32)) {
        if size != self.size {
            self.size = size;
            self.decode(self.pos());
        }
    }

    pub fn size(&self) -> (i32, i32) {
        self.size
    }

    fn decode(&mut self, from: f64) {
        self.next = None;
        self.reel = None;
        if self.size.0 < 1 {
            return;
        }
        // Ganz am Ende gibt es kein Bild mehr: das letzte davor zeigen
        let last = (self.info.len - 1.5 / self.info.fps).max(0.0);
        self.reel = Reel::open(&self.path, &self.info, if self.info.len > 0.0 { from.min(last) } else { from }, self.size);
    }

    pub fn pos(&self) -> f64 {
        let p = self.clock.at(Instant::now()).max(0.0);
        if self.info.len > 0.0 { p.min(self.info.len) } else { p }
    }

    /// Ist der letzte Sprung angekommen?
    pub fn settled(&self) -> bool {
        !self.waiting
    }

    pub fn seek(&mut self, to: f64) {
        let to = to.clamp(0.0, if self.info.len > 0.0 { self.info.len } else { f64::MAX });
        self.clock = Clock { pos: to, since: None };
        (self.waiting, self.ended) = (true, false);
        if let Some(s) = &self.speaker {
            let _ = s.tx.send(Order::Play(false));
            s.load(&self.path, to);
        }
        self.decode(to);
    }

    pub fn play(&mut self, on: bool) {
        if on && self.ended {
            self.seek(0.0);
        }
        self.playing = on;
        if on && self.info.sound && self.speaker.is_none() {
            let s = Speaker::new();
            s.volume.store(self.volume.to_bits(), Relaxed);
            self.speaker = Some(s);
            // Bild und Ton gemeinsam von hier aus vorbereiten
            self.seek(self.pos());
        }
        if !self.waiting {
            self.run(on);
        }
    }

    /// Uhr und Ton zusammen laufen lassen oder anhalten
    fn run(&mut self, on: bool) {
        let now = Instant::now();
        self.clock = Clock { pos: self.clock.at(now), since: on.then_some(now) };
        if let Some(s) = &self.speaker {
            let _ = s.tx.send(Order::Play(on));
        }
    }

    pub fn set_volume(&mut self, v: f32) {
        self.volume = v;
        if let Some(s) = &self.speaker {
            s.volume.store(v.to_bits(), Relaxed);
        }
    }

    /// Weiterrücken. true = es gibt ein neues Bild
    pub fn tick(&mut self) -> bool {
        let Some(p) = self.reel.take() else { return false };
        let fresh = self.advance(&p);
        self.reel = Some(p);
        fresh
    }

    fn advance(&mut self, p: &Reel) -> bool {
        let now = Instant::now();
        // Der Ton gibt den Takt vor: Die Uhr folgt ihm langsam, große Sprünge sofort
        if let Some((t, pos)) = self.speaker.as_ref().filter(|_| !self.waiting).and_then(|s| *s.at.lock().unwrap()) {
            let off = pos - LAG + now.saturating_duration_since(t).as_secs_f64() - self.clock.at(now);
            self.clock.set(self.clock.at(now) + if off.abs() > 0.25 { off } else { off * 0.03 }, now);
        }
        let mut fresh = false;
        let mut over = false;
        loop {
            if self.next.is_none() {
                match p.rx.try_recv() {
                    Ok(f) => self.next = Some(f),
                    Err(TryRecvError::Disconnected) => {
                        over = true;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            // Nach einem Sprung zählt das erste Bild sofort
            if !self.waiting && self.next.as_ref().is_some_and(|f| f.t > self.clock.at(now)) {
                break;
            }
            let old = std::mem::replace(&mut self.shown, self.next.take());
            if let Some(o) = old.filter(|o| self.shown.as_ref().is_some_and(|s| (s.img.w, s.img.h) == (o.img.w, o.img.h))) {
                let _ = p.back.send(o.img);
            }
            fresh = true;
            if self.waiting {
                self.waiting = false;
                if self.playing {
                    // Der Ton braucht bis zum Lautsprecher etwas länger als das Bild
                    self.clock.pos -= if self.speaker.is_some() { LAG } else { 0.0 };
                    self.run(true);
                }
            }
        }
        let none = over && std::mem::take(&mut self.waiting);
        self.broken |= none && self.shown.is_none();
        // Keine Bilder mehr und die Zeit ist um
        if over && self.playing && !self.ended && (none || self.clock.at(now) >= self.info.len - 0.02) {
            (self.playing, self.ended) = (false, true);
            self.run(false);
            self.clock = Clock { pos: self.info.len, since: None };
            return true;
        }
        fresh || none
    }

    /// Bis zum nächsten Bild, in ms
    pub fn timeout(&self) -> i32 {
        if self.waiting {
            return 8;
        }
        if !self.playing {
            return -1;
        }
        match &self.next {
            Some(f) => ((f.t - self.clock.at(Instant::now())) * 1000.0).ceil().clamp(1.0, 100.0) as i32,
            None => 4,
        }
    }
}

pub const MISSING: &str = "Für Videos fehlt noch der Baustein „ffmpeg“";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angaben_lesen() {
        let hoch = r#"{"streams":[{"codec_type":"audio","disposition":{"attached_pic":0}},{"codec_type":"video","width":600,"height":600,"disposition":{"attached_pic":1}},
            {"codec_type":"video","width":1920,"height":1080,"sample_aspect_ratio":"1:1","r_frame_rate":"120/1","avg_frame_rate":"30000/1001","disposition":{"attached_pic":0},"side_data_list":[{"rotation":-90}]}],"format":{"duration":"12.5"}}"#;
        let i = parse(hoch).unwrap();
        assert_eq!((i.w, i.h, i.len, i.sound), (1080.0, 1920.0, 12.5, true));
        assert!((i.fps - 29.97).abs() < 0.01);
        // Breite Bildpunkte, ohne Ton, ohne Dauer, unmögliche Bildrate
        let i = parse(r#"{"streams":[{"codec_type":"video","width":720,"height":576,"sample_aspect_ratio":"16:11","r_frame_rate":"0/0","avg_frame_rate":"0/0"}],"format":{}}"#).unwrap();
        assert_eq!((i.w.round(), i.fps, i.len, i.sound), (1047.0, 25.0, 0.0, false));
        assert!(parse("").is_none() && parse(r#"{"streams":[{"codec_type":"audio"}],"format":{"duration":"3"}}"#).is_none());
        // Ganz zu sehen, höchstens so viele Punkte wie Full HD, gerade Zahlen
        let i = Info { w: 3840.0, h: 2160.0, fps: 60.0, len: 1.0, sound: false };
        assert_eq!(fitting(&i, 960.0, 634.0), (960, 540));
        assert_eq!(fitting(&i, 3840.0, 2160.0), (1920, 1080));
        assert_eq!(fitting(&Info { w: 1080.0, h: 1920.0, ..i }, 1920.0, 1080.0), (608, 1080));
    }

    #[test]
    fn lautstaerke_ohne_sprung() {
        let mut d: Vec<u8> = [10_000i16, -10_000].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>().repeat(100);
        fade(&mut d, 0.0, 1.0);
        let s: Vec<i16> = d.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        assert!(s[0] <= 100 && s[198] == 10_000 && s[199] == -10_000);
        assert!(s.chunks(2).map(|f| f[0]).collect::<Vec<_>>().windows(2).all(|w| (0..=101).contains(&(w[1] - w[0]))));
    }

    /// Laufen lassen, bis `done` gilt oder die Zeit um ist
    fn run(p: &mut Player, secs: f64, mut done: impl FnMut(&Player) -> bool) -> bool {
        let t = Instant::now();
        while t.elapsed().as_secs_f64() < secs {
            p.tick();
            if done(p) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(p.timeout().clamp(1, 20) as u64));
        }
        false
    }

    /// Braucht ffmpeg; ohne Ton, damit nichts zu hören ist
    #[test]
    fn abspielen_springen_ende() {
        if !Path::new("/usr/bin/ffmpeg").exists() {
            return;
        }
        let f = std::env::temp_dir().join(format!("lucent-video-{}.mkv", std::process::id()));
        let ok = Command::new("ffmpeg").args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=3", "-c:v", "libx264", "-threads", "2"]).arg(&f).status().unwrap().success();
        assert!(ok);
        let mut p = Player::open(&f).unwrap();
        assert_eq!((p.info.w, p.info.fps, p.info.sound), (320.0, 30.0, false));
        p.resize((160, 90));
        // Nur geblättert: Das erste Bild steht, die Zeit auch
        assert!(run(&mut p, 5.0, |p| p.shown.is_some()));
        assert_eq!((p.shown.as_ref().unwrap().t, p.pos(), p.timeout()), (0.0, 0.0, -1));
        p.play(true);
        let t = Instant::now();
        assert!(run(&mut p, 3.0, |p| p.shown.as_ref().unwrap().t >= 0.5));
        let took = t.elapsed().as_secs_f64();
        assert!((0.45..0.75).contains(&took), "halbe Sekunde dauerte {took}");
        // Neue Größe mitten im Lauf: Die Zeit läuft weiter
        p.resize((320, 180));
        assert!(run(&mut p, 3.0, |p| p.shown.as_ref().unwrap().img.w == 320));
        assert!((p.shown.as_ref().unwrap().t - p.pos()).abs() < 0.2, "{} {}", p.shown.as_ref().unwrap().t, p.pos());
        p.play(false);
        let here = p.pos();
        std::thread::sleep(std::time::Duration::from_millis(60));
        assert_eq!(p.pos(), here);
        p.seek(2.7);
        assert!(run(&mut p, 3.0, |p| p.settled()) && (p.shown.as_ref().unwrap().t - 2.7).abs() < 0.05);
        p.play(true);
        assert!(run(&mut p, 3.0, |p| p.ended) && !p.playing && (p.pos() - p.info.len).abs() < 0.01);
        // Noch einmal: von vorn
        p.play(true);
        assert!(run(&mut p, 3.0, |p| p.settled()) && p.pos() < 0.2);
        // Ganz ans Ende gesprungen: letztes Bild, kein Fehler
        p.seek(99.0);
        assert!(run(&mut p, 3.0, |p| p.ended) && !p.broken);
        std::fs::write(&f, "kein Video").unwrap();
        assert!(Player::open(&f).is_err());
        let _ = std::fs::remove_file(f);
    }

    /// Versatz von Bild und Ton messen: LUCENT_TAKT=video, dessen Bild zu jeder vollen Sekunde
    /// aufblitzt, während der Ton piept; dazu ein stummes PipeWire mit dem Ausgang „stumm“
    #[test]
    fn takt_messen() {
        let Ok(f) = std::env::var("LUCENT_TAKT") else { return };
        let mut rec = Command::new("pw-record").args(["--target", "stumm", "-P", "stream.capture.sink=true", "--raw", "--rate", "48000", "--channels", "2", "--format", "s16", "--latency", "256", "-"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let mut out = rec.stdout.take().unwrap();
        let (tx, beeps) = channel();
        std::thread::spawn(move || {
            let (mut d, mut quiet) = ([0u8; 1024], 0usize);
            while out.read_exact(&mut d).is_ok() {
                let now = Instant::now();
                for (i, s) in d.chunks_exact(4).enumerate() {
                    if i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 2000 {
                        if quiet > 9600 {
                            let _ = tx.send(now - std::time::Duration::from_secs_f64((256 - i) as f64 / RATE));
                        }
                        quiet = 0;
                    } else {
                        quiet += 1;
                    }
                }
            }
        });
        let mut p = Player::open(Path::new(&f)).unwrap();
        p.resize((320, 180));
        p.play(true);
        let (mut flashes, mut lit, mut drops, mut last) = (Vec::new(), true, 0, 0.0);
        let mut seek = false;
        run(&mut p, 24.0, |p| {
            let Some(s) = &p.shown else { return false };
            let white = s.img.px[0] & 0xff > 128;
            if white && !lit {
                flashes.push(Instant::now());
            }
            lit = white;
            if s.t > last {
                drops += (((s.t - last) * p.info.fps).round() as i32 - 1).max(0);
                last = s.t;
            }
            seek |= flashes.len() == 8;
            seek
        });
        // Nach Pause und Sprung muss es genauso passen
        p.play(false);
        std::thread::sleep(std::time::Duration::from_millis(700));
        p.play(true);
        run(&mut p, 3.2, |_| false);
        p.seek(12.5);
        let mut lit = true;
        let mut later = Vec::new();
        run(&mut p, 5.0, |p| {
            let white = p.shown.as_ref().is_some_and(|s| s.img.px[0] & 0xff > 128);
            if white && !lit {
                later.push(Instant::now());
            }
            lit = white;
            false
        });
        let _ = rec.kill();
        let _ = rec.wait();
        let beeps: Vec<Instant> = beeps.try_iter().collect();
        for (name, list) in [("Anfang", flashes), ("nach Sprung", later)] {
            let off: Vec<i64> = list.iter().filter_map(|f| beeps.iter().map(|b| if b > f { (*b - *f).as_millis() as i64 } else { -((*f - *b).as_millis() as i64) }).min_by_key(|d| d.abs())).collect();
            println!("{name}: Ton nach Bild {off:?} ms");
        }
        println!("{drops} Bilder ausgelassen");
    }
}
