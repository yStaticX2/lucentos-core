//! Bildschirmaufnahme: Die Shell legt fertige Bilder in einen Vorrat, ein eigener Faden reicht sie
//! an `ffmpeg` im Arch-Container weiter. Kommt der nicht nach, fallen Bilder der Aufnahme weg, nie
//! Bilder auf dem Schirm. Ton: was aus den Lautsprechern kommt, auf Wunsch dazu das Mikrofon.

use super::shot::Taken;
use super::*;
use lucent_ui::argv::{has_tool, tool};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// Millisekunden je Bild (60 je Sekunde)
const STEP: f64 = 1000.0 / 60.0;
/// So viel Platz bleibt frei
const SPARE: u64 = 500 << 20;
// shortcut: die erste Grafikkarte, bei mehreren die der Shell nehmen
const CARD: &str = "/dev/dri/renderD128";

pub fn folder() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home/lucent".into());
    Path::new(&home).join("Videos/Bildschirmaufnahmen")
}

/// Wie es ausging: gespeicherte Datei und, falls die Aufnahme von selbst endete, der Grund
pub type Outcome = (Option<String>, Option<String>);

struct Run {
    /// Leere Bilder zurück vom Faden, volle zu ihm. Fällt `full` weg, endet die Aufnahme.
    free: Receiver<Image>,
    full: SyncSender<Image>,
    dead: Arc<AtomicBool>,
}

/// Gehört der Hauptschleife
#[derive(Default)]
pub struct Recorder {
    run: Option<Run>,
    /// Seit dem letzten aufgenommenen Bild hat sich etwas geändert
    pub changed: bool,
    next: f64,
}

impl Recorder {
    pub fn on(&self) -> bool {
        self.run.is_some()
    }

    /// Kürzel, Kachel oder roter Punkt: anfangen oder aufhören. `done` läuft im Faden.
    pub fn toggle(&mut self, desk: &mut Desktop, now: u64, done: impl FnOnce(Outcome) + Send + 'static) {
        if self.on() {
            self.run = None;
            return desk.set_recording(None);
        }
        if desk.lock.is_some() {
            return;
        }
        if !has_tool("ffmpeg") {
            desk.notify("settings", "Aufnehmen geht noch nicht", "Dafür fehlt der Baustein „ffmpeg“", now);
            desk.actions.push(Action::Launch("/bin/lucent-settings apps ffmpeg".into()));
            return;
        }
        let (w, h) = (desk.w, desk.h);
        let name = desk.shown_name(desk.screen(), Taken::Screen);
        let name = format!("{name} {}.mp4", desk.stamp());
        let mic = desk.settings.bool("record.mic");
        // Drei Bilder: eins wird gefüllt, eins wartet, eins geht gerade hinaus
        let (give, free) = channel();
        (0..3).for_each(|_| drop(give.send(Image::new(w, h))));
        let (full, take) = sync_channel(3);
        let dead: Arc<AtomicBool> = Arc::default();
        self.run = Some(Run { free, full, dead: dead.clone() });
        (self.changed, self.next) = (true, now as f64);
        desk.set_recording(Some(now));
        std::thread::spawn(move || {
            let r = write(&name, (w, h), mic, take, give);
            dead.store(true, Relaxed);
            done(r);
        });
    }

    pub fn stop(&mut self) {
        self.run = None;
    }

    /// Einmal je Runde: gesperrt oder von selbst zu Ende?
    pub fn check(&mut self, desk: &mut Desktop) {
        if desk.lock.is_some() || self.run.as_ref().is_some_and(|r| r.dead.load(Relaxed)) {
            self.run = None;
        }
        if self.run.is_none() && desk.recording.is_some() {
            desk.set_recording(None);
        }
    }

    pub fn due(&self, now: u64) -> bool {
        self.on() && self.changed && now as f64 >= self.next
    }

    /// So lange (ms) darf die Hauptschleife höchstens schlafen
    pub fn wait(&self, now: u64) -> Option<i32> {
        (self.on() && self.changed).then(|| (self.next - now as f64).max(0.0).ceil() as i32)
    }

    /// Fertiges Bild aufnehmen. `cursor`: Zeigerbild mit linker oberer Ecke, falls er noch fehlt
    pub fn frame(&mut self, img: &Image, cursor: Option<(&Image, i32, i32)>, now: u64) {
        let Some(run) = &self.run else { return };
        // Im Raster bleiben, nach einer Pause neu anfangen
        let (next, now) = (self.next + STEP, now as f64);
        self.next = if next > now { next } else { now + STEP };
        match run.free.try_recv() {
            Ok(mut to) if to.px.len() == img.px.len() => {
                to.px.copy_from_slice(&img.px);
                if let Some((c, x, y)) = cursor {
                    to.canvas().draw_image(c, x, y, 1.0);
                }
                let _ = run.full.try_send(to);
                self.changed = false;
            }
            Ok(_) | Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.run = None,
        }
    }
}

/// Kann die Grafikkarte Bilder dieser Größe kodieren? Die Antwort gilt bis zum Abmelden.
fn hardware((w, h): (i32, i32)) -> bool {
    static YES: OnceLock<bool> = OnceLock::new();
    *YES.get_or_init(|| {
        let mut c = tool("ffmpeg");
        c.args(["-v", "quiet", "-vaapi_device", CARD, "-f", "lavfi", "-i", &format!("color=black:size={w}x{h}"), "-frames:v", "1"]);
        c.args(["-vf", "format=bgr0,hwupload,scale_vaapi=format=nv12", "-c:v", "h264_vaapi", "-f", "h264", "-"]).stdout(Stdio::piped());
        let mut b = Vec::new();
        // Nur die Ausgabe zählt: Den Rückgabewert der Kinder bekommt die Shell nicht
        spawn(&mut c).is_ok_and(|mut p| p.stdout.take().is_some_and(|mut o| o.read_to_end(&mut b).is_ok()) && !b.is_empty())
    })
}

fn spawn(c: &mut Command) -> std::io::Result<std::process::Child> {
    unsafe {
        c.pre_exec(|| {
            lsys::default_signal(lsys::SIGCHLD);
            // Eigene Sitzung: Der Kernel teilt die Rechenzeit gerecht zwischen Sitzungen auf
            let _ = lsys::setsid();
            Ok(())
        });
    }
    c.spawn()
}

/// Argumente für `env`: Rohbilder von der Standardeingabe, Ton von PulseAudio, eine MP4-Datei
fn args((w, h): (i32, i32), gpu: bool, sound: bool, mic: bool, out: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let mut add = |t: &str| v.extend(t.split(' ').map(String::from));
    if !mic {
        // Kopfhörer mit Bluetooth sollen das nicht für ein Telefonat halten
        add("PULSE_PROP=stream.monitor=true");
    }
    add("ffmpeg -nostdin -v error -y");
    if gpu {
        add(&format!("-vaapi_device {CARD}"));
    }
    add("-probesize 32 -analyzeduration 0 -use_wallclock_as_timestamps 1");
    // 1000: Zeiten auf die Millisekunde genau, gleichmäßige 60 Bilder macht erst die Ausgabe
    add(&format!("-f rawvideo -pix_fmt bgr0 -video_size {w}x{h} -framerate 1000 -i pipe:0"));
    // -isync: Bild und Ton haben dieselbe Uhr
    if sound {
        add("-isync 0 -f pulse -i @DEFAULT_MONITOR@");
    }
    // Hier abgegriffen ist der Ton etwa 30 ms früher da, als er aus den Lautsprechern kommt
    if sound && mic {
        add("-isync 0 -f pulse -i @DEFAULT_SOURCE@");
        add("-filter_complex [1:a]adelay=30:all=1[s];[s][2:a]amix=inputs=2:duration=first:normalize=0,aresample=async=1000[a] -map 0:v -map [a]");
    } else if sound {
        add("-af adelay=30:all=1,aresample=async=1000");
    }
    if gpu {
        add("-vf hwupload,scale_vaapi=format=nv12:out_color_matrix=bt709:out_range=tv -c:v h264_vaapi -qp 22");
    } else {
        add("-vf scale=out_color_matrix=bt709:out_range=tv,format=yuv420p -c:v libx264 -preset superfast -crf 21");
    }
    add("-color_primaries bt709 -color_trc bt709 -colorspace bt709 -r 60 -fps_mode cfr -g 120");
    // Jede Sekunde landet auf der Platte: Bricht etwas ab, bleibt die Datei bis dahin abspielbar.
    // Mit B-Bildern (bf) schreibt ffmpeg 9.1 oft erst am Ende.
    add("-bf 0 -c:a aac -b:a 192k -shortest -movflags +hybrid_fragmented -frag_duration 1000000 -flush_packets 1");
    v.push(out.into());
    v
}

/// Der Faden: läuft, bis `take` keine Bilder mehr bringt oder etwas schiefgeht
fn write(name: &str, size: (i32, i32), mic: bool, take: Receiver<Image>, give: Sender<Image>) -> Outcome {
    let dir = folder();
    let name = match std::fs::create_dir_all(&dir).and_then(|_| crate::system::write_new(&dir, name, &[])) {
        Ok(n) => n,
        Err(e) => return (None, Some(e.to_string())),
    };
    let path = dir.join(&name);
    let space = || lsys::disk_space(&dir.to_string_lossy()).is_none_or(|s| s.0 > SPARE);
    let sound = std::env::var("XDG_RUNTIME_DIR").is_ok_and(|d| Path::new(&d).join("pulse/native").exists());
    let mut c = tool("env");
    c.args(args(size, hardware(size), sound, mic, &path.to_string_lossy())).stdin(Stdio::piped()).stderr(Stdio::inherit());
    let mut why = None;
    match spawn(&mut c) {
        Err(e) => why = Some(e.to_string()),
        Ok(mut kid) => {
            if let Some(mut pipe) = kid.stdin.take() {
                let _ = lsys::fcntl(pipe.as_raw_fd(), 1031, 1 << 20); // F_SETPIPE_SZ
                let mut last: Option<Image> = None;
                let mut looked = Instant::now();
                loop {
                    // Steht das Bild still, hält es ein gelegentliches Doppel am Laufen
                    match take.recv_timeout(Duration::from_millis(100)) {
                        Ok(i) => drop(last.replace(i).map(|old| give.send(old))),
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                    let Some(i) = &last else { continue };
                    let bytes = unsafe { std::slice::from_raw_parts(i.px.as_ptr() as *const u8, i.px.len() * 4) };
                    if pipe.write_all(bytes).is_err() {
                        why = Some("ffmpeg hat aufgehört".into());
                        break;
                    }
                    if looked.elapsed() > Duration::from_secs(2) {
                        looked = Instant::now();
                        if !space() {
                            why = Some("Speicher fast voll".into());
                            break;
                        }
                    }
                }
            }
            let _ = kid.wait();
        }
    }
    // Darunter ist es nur ein Dateikopf ohne Bilder
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1000) {
        return (Some(name), why);
    }
    let _ = std::fs::remove_file(&path);
    let why = if mic { Some("Vielleicht ist kein Mikrofon angeschlossen".into()) } else { why };
    (None, Some(why.unwrap_or_else(|| "Es kam kein Bild an".into())))
}

/// Sekunden als „0:07“, „12:30“, „1:02:03“
fn clock(s: u64) -> String {
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

impl Desktop {
    pub fn set_recording(&mut self, since: Option<u64>) {
        self.recording = since.map(|t| (t, 0));
        if let Some(now) = since.filter(|_| self.fullscreen().is_some()) {
            // Im Vollbild fehlt die Leiste. In der Aufnahme ist die Karte nicht zu sehen.
            let how = format!("{} beendet sie", shortcuts::hint(&self.settings, "record"));
            self.notes.push("bilder", "Aufnahme läuft", &how);
            self.notes.update(now, true, self.settings.bool("anim.enabled"));
            self.add_damage(self.notes_geo().area());
        }
        self.bar_changed();
        self.control_changed();
    }

    /// Ergebnis einer Aufnahme melden
    pub fn recorded(&mut self, (file, why): Outcome, now: u64) {
        let why = why.unwrap_or_default();
        match file {
            // Der Text ist der Dateiname: Ein Klick öffnet ihn
            Some(f) if why.is_empty() => self.notify("bilder", "Bildschirmaufnahme gespeichert", &f, now),
            Some(f) => self.notify("bilder", &format!("Aufnahme gestoppt: {why}"), &f, now),
            None => self.notify("bilder", "Bildschirmaufnahme nicht gespeichert", &why, now),
        }
    }

    pub(super) fn record_label(&self) -> Option<String> {
        self.recording.map(|r| clock(r.1))
    }

    /// Breite in der Leiste; alle Ziffern zählen gleich breit, damit nichts wackelt
    pub(super) fn record_width(&self, k: f32) -> Option<i32> {
        let t: String = self.record_label()?.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
        Some(self.fonts.bold().map_or(30.0, |f| f.measure(&t, 13.0 * self.s * k)).ceil() as i32 + self.px(32.0 * k))
    }

    /// Roter Punkt mit der Zeit
    pub(super) fn draw_record(&self, cv: &mut Canvas, r: Rect, ink: Color, k: f32) {
        let (Some(t), Some(f)) = (self.record_label(), self.fonts.bold()) else { return };
        let (s, cy) = (self.s * k, r.y as f32 + r.h as f32 / 2.0);
        cv.fill_circle(r.x as f32 + 13.0 * s, cy, 4.5 * s, Color::rgb(0xFF, 0x3B, 0x30));
        f.draw(cv, r.x as f32 + 23.0 * s, cy + (f.ascent(13.0 * s) + f.descent(13.0 * s)) / 2.0, &t, 13.0 * s, ink);
    }

    /// Wann die Zeit in der Leiste weiterspringt
    pub(super) fn record_deadline(&self) -> Option<u64> {
        let (since, shown) = self.recording.filter(|_| self.fullscreen().is_none())?;
        Some(since + (shown + 1) * 1000)
    }

    pub(super) fn record_tick(&mut self, now: u64) {
        if self.record_deadline().is_none_or(|t| now < t) {
            return;
        }
        if let Some((since, shown)) = &mut self.recording {
            *shown = now.saturating_sub(*since) / 1000;
        }
        // Bei 10:00 wird die Anzeige breiter
        self.bar_changed();
        self.control_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aufnahme_steht_in_der_leiste() {
        let mut d = Desktop::new(1280, 800, "");
        for c in [125, 42, 19] {
            d.key(c, true, 1000);
        }
        assert!(d.actions.contains(&Action::Record), "Super+Umschalt+R");
        let place = |d: &Desktop| {
            let k: Vec<BarKind> = d.bar_items().iter().map(|i| i.kind).collect();
            k.iter().position(|&k| k == BarKind::Record).map(|i| k[i + 1])
        };
        for design in ["menu", "classic"] {
            d.settings.set("bar.design", design);
            d.set_recording(None);
            assert_eq!(place(&d), None);
            d.set_recording(Some(1000));
            assert_eq!(place(&d), Some(BarKind::Clock), "{design}: vor der Uhr");
        }
        assert_eq!(d.record_deadline(), Some(2000));
        d.record_tick(1999);
        assert_eq!(d.record_label().unwrap(), "0:00");
        d.record_tick(62_100);
        assert_eq!((d.record_label().unwrap().as_str(), d.record_deadline()), ("1:01", Some(63_000)));
        assert_eq!(clock(3723), "1:02:03");
        // Gesperrt oder von selbst zu Ende: Die Anzeige verschwindet
        Recorder::default().check(&mut d);
        assert_eq!((d.recording, place(&d)), (None, None));
    }

    #[test]
    fn langsames_ffmpeg_kostet_nur_aufnahmebilder() {
        let (give, free) = channel();
        give.send(Image::new(4, 2)).unwrap();
        let (full, take) = sync_channel(3);
        let mut r = Recorder { run: Some(Run { free, full, dead: Arc::default() }), changed: true, next: 0.0 };
        let mut img = Image::new(4, 2);
        img.px.fill(7);
        assert!(r.due(100));
        r.frame(&img, None, 100);
        assert_eq!((take.try_recv().unwrap().px[0], r.changed), (7, false));
        r.changed = true;
        assert!(!r.due(110) && r.due(117) && r.wait(110) == Some(7), "60 je Sekunde");
        // Kein leeres Bild da: nichts wartet, der Stand kommt beim nächsten Mal
        r.frame(&img, None, 117);
        assert!(take.try_recv().is_err() && r.changed && r.on());
        // Der Sperrbildschirm beendet die Aufnahme
        let mut d = Desktop::new(400, 300, "");
        d.set_recording(Some(1));
        r.check(&mut d);
        assert!(r.on() && d.recording.is_some());
        d.lock(true, 200, false);
        r.check(&mut d);
        assert!(!r.on() && d.recording.is_none() && take.recv().is_err());
    }

    #[test]
    fn ton_und_mikrofon() {
        let a = |sound, mic| args((1920, 1080), true, sound, mic, "/x/Bildschirm a b.mp4");
        let pulse = |v: &[String]| v.iter().filter(|x| *x == "pulse").count();
        assert_eq!([a(false, true), a(true, false), a(true, true)].map(|v| pulse(&v)), [0, 1, 2]);
        assert_eq!(a(true, false)[0], "PULSE_PROP=stream.monitor=true");
        assert_eq!(a(true, true)[0], "ffmpeg");
        assert_eq!(a(true, true).last().unwrap(), "/x/Bildschirm a b.mp4");
    }
}
