//! Ansicht des Dateimanagers: Liste oder Symbole, Sortierung, Vorschaubilder, Favoriten.
//! Alles davon merkt sich `~/.config/lucent/dateien.conf`.

use crate::fsops::{self, Entry};
use lucent_ui::canvas::{Image, Rect};
use lucent_ui::photo;
use lucent_ui::settings::Settings;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};

/// Kantenlänge der Symbole: klein, mittel, groß
pub const EDGES: [f32; 3] = [48.0, 80.0, 128.0];
/// So viele Favoriten passen sinnvoll in die Seitenleiste
pub const STARS: usize = 20;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sort {
    Name,
    Size,
    Date,
    Kind,
}

const SORTS: [(Sort, &str); 4] = [(Sort::Name, "name"), (Sort::Size, "groesse"), (Sort::Date, "datum"), (Sort::Kind, "art")];

#[derive(Clone, PartialEq, Debug)]
pub struct View {
    pub grid: bool,
    pub zoom: usize,
    pub sort: Sort,
    pub reverse: bool,
    pub folders_first: bool,
    pub hidden: bool,
    pub thumbs: bool,
    /// Spalte rechts mit der Vorschau des Markierten
    pub pane: bool,
    /// Dateiendungen zeigen
    pub endings: bool,
    /// Ein Klick öffnet, statt nur zu markieren
    pub one_click: bool,
    pub stars: Vec<PathBuf>,
}

impl Default for View {
    fn default() -> View {
        View { grid: false, zoom: 1, sort: Sort::Name, reverse: false, folders_first: true, hidden: false, thumbs: true, pane: true, endings: true, one_click: false, stars: Vec::new() }
    }
}

impl View {
    pub fn file() -> PathBuf {
        Path::new(&Settings::path()).with_file_name("dateien.conf")
    }

    pub fn load() -> View {
        std::fs::read_to_string(View::file()).map(|t| View::decode(&t)).unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let f = View::file();
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = f.with_extension("neu");
        std::fs::write(&tmp, self.encode())?;
        std::fs::rename(tmp, f)
    }

    pub fn encode(&self) -> String {
        let yn = |b: bool| if b { "ja" } else { "nein" };
        let sort = SORTS.iter().find(|s| s.0 == self.sort).map_or("name", |s| s.1);
        let mut t = format!(
            "# Ansicht von „Dateien“ – schreibt das Programm selbst\nsymbole = {}\ngroesse = {}\nsortierung = {sort}\nabsteigend = {}\nordner-zuerst = {}\nversteckte = {}\nvorschau = {}\nvorschau-spalte = {}\nendungen = {}\nein-klick = {}\n",
            yn(self.grid),
            self.zoom,
            yn(self.reverse),
            yn(self.folders_first),
            yn(self.hidden),
            yn(self.thumbs),
            yn(self.pane),
            yn(self.endings),
            yn(self.one_click)
        );
        for s in &self.stars {
            // Ein Zeilenumbruch im Namen würde die Datei zerlegen
            if let Some(p) = s.to_str().filter(|p| !p.contains('\n')) {
                t.push_str(&format!("favorit = {p}\n"));
            }
        }
        t
    }

    pub fn decode(t: &str) -> View {
        let mut v = View::default();
        for l in t.lines().filter(|l| !l.starts_with('#')) {
            let Some((k, x)) = l.split_once(" = ") else { continue };
            let on = x == "ja";
            match k {
                "symbole" => v.grid = on,
                "groesse" => v.zoom = x.parse::<usize>().unwrap_or(1).min(EDGES.len() - 1),
                "sortierung" => v.sort = SORTS.iter().find(|s| s.1 == x).map_or(Sort::Name, |s| s.0),
                "absteigend" => v.reverse = on,
                "ordner-zuerst" => v.folders_first = on,
                "versteckte" => v.hidden = on,
                "vorschau" => v.thumbs = on,
                "vorschau-spalte" => v.pane = on,
                "endungen" => v.endings = on,
                "ein-klick" => v.one_click = on,
                "favorit" if x.starts_with('/') && v.stars.len() < STARS => v.stars.push(x.into()),
                _ => {}
            }
        }
        v
    }

    pub fn edge(&self) -> f32 {
        EDGES[self.zoom.min(EDGES.len() - 1)]
    }

    /// Breite und Höhe einer Kachel samt zwei Zeilen Name
    pub fn tile(&self) -> (f32, f32) {
        (self.edge().max(72.0) + 28.0, self.edge() + 58.0)
    }

    pub fn sort(&self, v: &mut [Entry]) {
        v.sort_by(|a, b| {
            let first = if self.folders_first { b.dir.cmp(&a.dir) } else { Ordering::Equal };
            let by = match self.sort {
                Sort::Name => Ordering::Equal,
                // Ordner haben keine eigene Größe
                Sort::Size => (!a.dir).cmp(&!b.dir).then(if a.dir { Ordering::Equal } else { a.size.cmp(&b.size) }),
                Sort::Date => a.mtime.cmp(&b.mtime),
                Sort::Kind => fsops::kind(a).cmp(&fsops::kind(b)),
            };
            // Bei Gleichstand immer von A bis Z, nur die Namensliste selbst dreht sich um
            let name = natural(&a.name, &b.name);
            let own = if self.sort == Sort::Name { name } else { by };
            first.then(if self.reverse { own.reverse() } else { own }).then(name)
        });
    }

    /// Name, wie er in der Liste steht
    pub fn shown(&self, e: &Entry) -> String {
        match e.name.rfind('.') {
            Some(p) if !self.endings && !e.dir && p > 0 => e.name[..p].into(),
            _ => e.name.clone(),
        }
    }
}

/// Wie ein Mensch sortiert: „Bild 2“ vor „Bild 10“, Groß/klein ist egal
pub fn natural(a: &str, b: &str) -> Ordering {
    let (x, y) = (a.to_lowercase(), b.to_lowercase());
    let (mut p, mut q) = (x.as_str(), y.as_str());
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    loop {
        let (m, n) = (digits(p), digits(q));
        if m > 0 && n > 0 {
            let (u, v) = (p[..m].trim_start_matches('0'), q[..n].trim_start_matches('0'));
            let o = u.len().cmp(&v.len()).then_with(|| u.cmp(v));
            if o != Ordering::Equal {
                return o;
            }
            (p, q) = (&p[m..], &q[n..]);
            continue;
        }
        match (p.chars().next(), q.chars().next()) {
            (Some(c), Some(d)) if c == d => (p, q) = (&p[c.len_utf8()..], &q[d.len_utf8()..]),
            (None, None) => return a.cmp(b),
            (c, d) => return c.cmp(&d),
        }
    }
}

// ---------------------------------------------------------------------- Vorschaubilder

/// Größere Dateien bekommen ihr Symbol statt einer Vorschau
const HEAVY: u64 = 60 << 20;

/// Datei, Stand und gewünschte Kante
type Want = (PathBuf, i64, i32);

/// Bild und seine Größe im Original
type Shot = (Image, (i32, i32));

struct Done {
    stamp: i64,
    edge: i32,
    shot: Option<Shot>,
    used: u64,
}

/// Programm im Container, das aus dieser Datei ein Bild macht: Videos und PDFs
fn painter(p: &Path) -> Option<&'static str> {
    let h = match p.extension()?.to_string_lossy().to_lowercase().as_str() {
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" => "ffmpeg",
        "pdf" => "pdftoppm",
        _ => return None,
    };
    Path::new("/data/arch/usr/bin").join(h).exists().then_some(h)
}

/// Lässt sich von dieser Datei ein Bild zeigen?
pub fn pictured(e: &Entry) -> bool {
    // Videos liest ffmpeg nur stückweise, da ist die Größe egal
    !e.dir && e.size > 0 && (painter(&e.path) == Some("ffmpeg") || e.size <= HEAVY && (painter(&e.path).is_some() || photo::readable(&e.path)))
}

fn paint(p: &Path) -> Option<Image> {
    let Some(prog) = painter(p) else { return photo::open(p).ok() };
    let mut c = std::process::Command::new("/bin/lucent-box");
    c.args(["run", "timeout", "20", prog]);
    if prog == "ffmpeg" {
        c.args(["-v", "error", "-ss", "1", "-i"]).arg(p).args(["-frames:v", "1", "-vf", "scale='min(1600,iw)':-2", "-f", "image2pipe", "-c:v", "png", "-"]);
    } else {
        c.args(["-png", "-r", "110", "-f", "1", "-l", "1"]).arg(p);
    }
    let o = c.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
    photo::read(&o.stdout).ok()
}

struct Queue {
    todo: Mutex<(VecDeque<Want>, bool)>,
    bell: Condvar,
}

/// Vorschaubilder, gerechnet in zwei eigenen Fäden: Die Oberfläche wartet nie darauf
pub struct Thumbs {
    queue: Arc<Queue>,
    tx: Sender<(Want, Option<Shot>)>,
    rx: Receiver<(Want, Option<Shot>)>,
    have: HashMap<PathBuf, Done>,
    /// So viele fertige Bilder bleiben im Speicher
    keep: usize,
    waiting: HashSet<PathBuf>,
    workers: bool,
    clock: u64,
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        self.queue.todo.lock().unwrap_or_else(|e| e.into_inner()).1 = true;
        self.queue.bell.notify_all();
    }
}

impl Thumbs {
    pub fn new(keep: usize) -> Thumbs {
        let (tx, rx) = channel();
        Thumbs { queue: Arc::new(Queue { todo: Mutex::new((VecDeque::new(), false)), bell: Condvar::new() }), tx, rx, keep, have: HashMap::new(), waiting: HashSet::new(), workers: false, clock: 0 }
    }

    /// Fertiges Bild holen oder bestellen. `edge` in echten Bildpunkten
    pub fn get(&mut self, e: &Entry, edge: i32) -> Option<&Shot> {
        if !pictured(e) {
            return None;
        }
        self.clock += 1;
        let fresh = self.have.get(&e.path).is_some_and(|h| h.stamp == e.mtime && h.edge >= edge);
        if !fresh && !self.waiting.contains(&e.path) {
            self.order((e.path.clone(), e.mtime, edge));
        }
        // Eine ältere Fassung überbrückt, bis die neue da ist
        let h = self.have.get_mut(&e.path)?;
        h.used = self.clock;
        h.shot.as_ref()
    }

    fn order(&mut self, w: Want) {
        if !std::mem::replace(&mut self.workers, true) {
            for _ in 0..2 {
                let (q, tx) = (self.queue.clone(), self.tx.clone());
                std::thread::spawn(move || work(&q, &tx));
            }
        }
        self.waiting.insert(w.0.clone());
        self.queue.todo.lock().unwrap_or_else(|e| e.into_inner()).0.push_back(w);
        self.queue.bell.notify_one();
    }

    pub fn busy(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Anderer Ordner: Bestelltes ist nicht mehr gefragt
    pub fn forget(&mut self) {
        let mut q = self.queue.todo.lock().unwrap_or_else(|e| e.into_inner());
        for w in q.0.drain(..) {
            self.waiting.remove(&w.0);
        }
    }

    /// Fertiges abholen. true = es gibt Neues zu zeichnen
    pub fn poll(&mut self) -> bool {
        let mut any = false;
        while let Ok(((p, stamp, edge), shot)) = self.rx.try_recv() {
            self.waiting.remove(&p);
            self.have.insert(p, Done { stamp, edge, shot, used: self.clock });
            any = true;
        }
        if self.have.len() > self.keep {
            // Am längsten nicht Gezeigtes zuerst weg
            let mut t: Vec<u64> = self.have.values().map(|h| h.used).collect();
            t.sort_unstable();
            let limit = t[t.len() - self.keep];
            self.have.retain(|_, h| h.used >= limit);
        }
        any
    }
}

fn work(q: &Queue, tx: &Sender<(Want, Option<Shot>)>) {
    loop {
        let w = {
            let mut t = q.todo.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if t.1 {
                    return;
                }
                // Zuletzt Bestelltes ist das, was gerade zu sehen ist
                if let Some(w) = t.0.pop_back() {
                    break w;
                }
                t = q.bell.wait(t).unwrap_or_else(|e| e.into_inner());
            }
        };
        // Ein kaputtes Bild darf den Faden nicht mitreißen
        let (p, edge) = (w.0.clone(), w.2);
        let img = std::panic::catch_unwind(move || paint(&p).map(|i| {
            let dim = (i.w, i.h);
            (shrink(i, edge), dim)
        })).ok().flatten();
        if tx.send((w, img)).is_err() {
            return;
        }
    }
}

/// Auf höchstens `edge` Bildpunkte verkleinern (kleinere Bilder bleiben, wie sie sind)
fn shrink(i: Image, edge: i32) -> Image {
    let big = i.w.max(i.h);
    if big <= edge || edge < 1 {
        return i;
    }
    let f = edge as f32 / big as f32;
    let (w, h) = (((i.w as f32 * f).round() as i32).max(1), ((i.h as f32 * f).round() as i32).max(1));
    // Erst Hälfte um Hälfte, sonst flimmern feine Muster
    let l = photo::halves(i, edge);
    let mut out = Image::new(w, h);
    out.canvas().draw_image_scaled(&l, Rect::new(0, 0, w, h), 1.0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, dir: bool, size: u64, mtime: i64) -> Entry {
        Entry { name: name.into(), path: Path::new("/x").join(name), dir, size, mtime }
    }

    #[test]
    fn sortieren() {
        let mut l = vec![e("Bild 10.png", false, 5, 3), e("bild 2.png", false, 9, 1), e("Zoo", true, 0, 9), e("alt.txt", false, 5, 2)];
        let names = |l: &[Entry]| l.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        let mut v = View::default();
        v.sort(&mut l);
        assert_eq!(names(&l), ["Zoo", "alt.txt", "bild 2.png", "Bild 10.png"]);
        v.reverse = true;
        v.sort(&mut l);
        assert_eq!(names(&l), ["Zoo", "Bild 10.png", "bild 2.png", "alt.txt"]);
        v.sort = Sort::Size;
        v.sort(&mut l);
        assert_eq!(names(&l), ["Zoo", "bild 2.png", "alt.txt", "Bild 10.png"]);
        (v.sort, v.folders_first) = (Sort::Date, false);
        v.sort(&mut l);
        assert_eq!(names(&l), ["Zoo", "Bild 10.png", "alt.txt", "bild 2.png"]);
        assert_eq!(natural("a01", "a1"), "a01".cmp("a1"));
        assert_eq!(natural("a99999999999999999999999", "a100000000000000000000000"), Ordering::Less);
    }

    #[test]
    fn merken() {
        let v = View { grid: true, zoom: 2, sort: Sort::Kind, reverse: true, folders_first: false, hidden: true, thumbs: false, pane: false, endings: false, one_click: true, stars: vec!["/home/x/Mein = Ordner".into()] };
        assert_eq!(View::decode(&v.encode()), v);
        assert_eq!(View::decode("groesse = 99\nUnsinn\nsortierung = x\nfavorit = relativ\n"), View { zoom: 2, ..View::default() });
        assert_eq!(v.shown(&e("Foto.tar.gz", false, 1, 0)), "Foto.tar");
        assert_eq!(v.shown(&e(".bashrc", false, 1, 0)), ".bashrc");
    }

    #[test]
    fn vorschaubilder() {
        let d = std::env::temp_dir().join(format!("lucent-vorschau-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("a.png");
        std::fs::write(&p, lucent_ui::png::encode(&Image::new(300, 150))).unwrap();
        std::fs::write(d.join("kaputt.png"), "kein Bild").unwrap();
        let mut t = Thumbs::new(300);
        let l: Vec<Entry> = ["a.png", "kaputt.png"].iter().map(|n| fsops::entry(d.join(n), n.to_string()).unwrap()).collect();
        for x in &l {
            assert!(t.get(x, 60).is_none());
        }
        while t.busy() {
            t.poll();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(t.get(&l[0], 60).map(|i| (i.0.w, i.0.h, i.1)), Some((60, 30, (300, 150))));
        // Unlesbares wird nicht immer wieder versucht
        assert!(t.get(&l[1], 60).is_none() && !t.busy());
        let _ = std::fs::remove_dir_all(d);
    }
}
