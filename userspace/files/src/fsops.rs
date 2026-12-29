//! Dateioperationen des Dateimanagers: Ordner lesen, kopieren, verschieben, Papierkorb,
//! entpacken – längere Arbeiten laufen in einem eigenen Thread.

use lucent_pack as pack;
use lucent_ui::icons::Icon;
use lucent_ui::time::{DateTime, Zone};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub dir: bool,
    pub size: u64,
    pub mtime: i64,
}

/// Ordnerinhalt, unsortiert: Die Reihenfolge bestimmt die Ansicht (view.rs)
pub fn list(dir: &Path, hidden: bool) -> std::io::Result<Vec<Entry>> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(dir)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !hidden && name.starts_with('.') {
            continue;
        }
        v.extend(entry(e.path(), name));
    }
    Ok(v)
}

pub fn entry(path: PathBuf, name: String) -> Option<Entry> {
    // Symlinks folgen (Ordner-Links sollen sich wie Ordner verhalten)
    let md = std::fs::metadata(&path).or_else(|_| std::fs::symlink_metadata(&path)).ok()?;
    let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
    Some(Entry { name, path, dir: md.is_dir(), size: md.len(), mtime })
}

/// Eingestecktes Laufwerk aus /run/lucent/medien (schreibt lucent-init)
#[derive(Clone, PartialEq, Debug)]
pub struct Medium {
    pub dev: String,
    pub name: String,
    pub size: u64,
    pub mount: Option<PathBuf>,
    pub error: String,
}

pub const MEDIA: &str = "/run/lucent/medien";

pub fn media(text: &str) -> Vec<Medium> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() >= 6).then(|| Medium { dev: f[0].into(), name: f[1].into(), size: f[3].parse().unwrap_or(0), mount: (!f[4].is_empty()).then(|| f[4].into()), error: f[5].into() })
        })
        .collect()
}

/// lucent-init bitten, ein Laufwerk einzuhängen oder auszuwerfen
pub fn medium_command(dev: &str, mount: bool) -> Result<(), String> {
    let s = std::os::unix::net::UnixDatagram::unbound().map_err(|e| e.to_string())?;
    let verb = if mount { "einhaengen" } else { "auswerfen" };
    s.send_to(format!("{verb} {dev}").as_bytes(), "/run/lucent/init.sock").map(|_| ()).map_err(|e| e.to_string())
}

/// Liegen beide auf demselben Dateisystem? Dann wird verschoben, sonst kopiert.
pub fn same_disk(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    matches!((std::fs::symlink_metadata(a), std::fs::metadata(b)), (Ok(x), Ok(y)) if x.dev() == y.dev())
}

/// Dateien, Ordner und Bytes samt Unterordnern zählen
pub fn measure(paths: &[PathBuf], stop: &std::sync::atomic::AtomicBool) -> (u64, u64, u64) {
    let mut t = (0, 0, 0);
    let mut todo = paths.to_vec();
    while let Some(p) = todo.pop() {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let Ok(md) = std::fs::symlink_metadata(&p) else { continue };
        if md.is_dir() {
            t.1 += 1;
            todo.extend(std::fs::read_dir(&p).into_iter().flatten().flatten().map(|e| e.path()));
        } else {
            t.0 += 1;
            t.2 += md.len();
        }
    }
    t
}

/// Art einer Datei in Worten
pub fn kind(e: &Entry) -> String {
    let ext = e.name.rsplit_once('.').filter(|x| !x.0.is_empty()).map(|x| x.1.to_uppercase()).unwrap_or_default();
    let k = match icon_for(e) {
        Icon::Folder => return "Ordner".into(),
        Icon::Archive => "Archiv",
        Icon::Image => "Bild",
        Icon::Music => "Musik",
        Icon::Video => "Video",
        Icon::Doc => "Dokument",
        _ => "Datei",
    };
    if ext.is_empty() { k.into() } else { format!("{k} ({ext})") }
}

/// „rwxr-x---“
pub fn rights(mode: u32) -> String {
    (0..9).map(|i| if mode >> (8 - i) & 1 == 1 { ['r', 'w', 'x'][i % 3] } else { '-' }).collect()
}

pub fn human(n: u64) -> String {
    const U: [&str; 5] = ["Byte", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1000.0 && i < U.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} Byte")
    } else {
        format!("{} {}", format!("{v:.1}").replace('.', ","), U[i])
    }
}

pub fn date(t: i64) -> String {
    if t == 0 {
        return String::new();
    }
    let z = Zone::load();
    let d = DateTime::from_unix(t + z.offset_at(t) as i64);
    format!("{:02}.{:02}.{} {:02}:{:02}", d.day, d.month, d.year, d.hour, d.minute)
}

pub fn icon_for(e: &Entry) -> Icon {
    if e.dir {
        return Icon::Folder;
    }
    let n = e.name.to_ascii_lowercase();
    let ext = n.rsplit('.').next().unwrap_or("");
    if pack::archive::kind(&n).is_some() || pack::archive::unsupported(&n) {
        return Icon::Archive;
    }
    match ext {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "heic" | "avif" => Icon::Image,
        "mp3" | "flac" | "ogg" | "wav" | "m4a" | "opus" | "aac" => Icon::Music,
        _ if lucent_ui::photo::is_video(&e.path) => Icon::Video,
        "txt" | "md" | "pdf" | "doc" | "docx" | "odt" | "rtf" | "csv" | "xlsx" | "ods" | "pptx" => Icon::Doc,
        _ => Icon::File,
    }
}

/// Für den eigenen Texteditor? Bekannte Endungen; ohne Endung entscheidet der Inhalt
pub fn is_text(p: &Path) -> bool {
    const EXT: [&str; 30] = ["txt", "md", "markdown", "log", "conf", "cfg", "ini", "toml", "yaml", "yml", "json", "xml", "csv", "sh", "rs", "py", "js", "ts", "c", "h", "cpp", "css", "lua", "java", "go", "nfo", "srt", "tex", "diff", "service"];
    match p.extension() {
        Some(e) => EXT.contains(&e.to_string_lossy().to_lowercase().as_str()),
        None => {
            let mut b = [0u8; 2048];
            let n = std::fs::File::open(p).and_then(|mut f| std::io::Read::read(&mut f, &mut b)).unwrap_or(0);
            !b[..n].contains(&0) && std::str::from_utf8(&b[..n]).map_or_else(|e| e.error_len().is_none(), |_| true)
        }
    }
}

/// Datei mit einem Programm aus dem Arch-Container öffnen (xdg-open, falls installiert)
pub fn open_with_app(p: &Path) -> Result<String, String> {
    if is_text(p) {
        return edit_text(p);
    }
    if lucent_ui::photo::readable(p) || lucent_ui::photo::is_video(p) {
        return std::process::Command::new("/bin/lucent-apps").arg("bilder").arg(p).stdin(std::process::Stdio::null()).spawn().map(|_| "der Medienvorschau".to_string()).map_err(|e| format!("Öffnen fehlgeschlagen: {e}"));
    }
    if !Path::new("/data/arch/usr/bin/xdg-open").exists() {
        return Err("Zum Öffnen fehlt ein Programm – unter Einstellungen → Apps z. B. „xdg-utils“ und einen Bildbetrachter installieren".into());
    }
    std::process::Command::new("/bin/lucent-box")
        .args(["run", "xdg-open"])
        .arg(p)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| "dem Standardprogramm".to_string())
        .map_err(|e| format!("Öffnen fehlgeschlagen: {e}"))
}

// ---------------------------------------------------------------------- Hintergrundarbeit

pub struct Job {
    pub label: String,
    rx: Receiver<Result<String, String>>,
}

impl Job {
    fn spawn(label: String, f: impl FnOnce() -> Result<String, String> + Send + 'static) -> Job {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        Job { label, rx }
    }

    pub fn done(&self) -> Option<Result<String, String>> {
        self.rx.try_recv().ok()
    }

    /// iCloud Drive einhängen (lucent-box startet rclone im Container)
    pub fn icloud() -> Job {
        Job::spawn("Verbinde mit iCloud Drive …".into(), || {
            let out = std::process::Command::new("/bin/lucent-box").arg("icloud-einhaengen").stdin(std::process::Stdio::null()).output().map_err(|e| format!("lucent-box: {e}"))?;
            if out.status.success() {
                Ok("iCloud Drive verbunden".into())
            } else {
                let e = String::from_utf8_lossy(&out.stderr);
                let e = e.lines().last().unwrap_or("unbekannter Fehler").trim_start_matches("lucent-box: ");
                Err(format!("iCloud: {e}"))
            }
        })
    }

    pub fn extract(p: PathBuf) -> Job {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if pack::archive::kind(&name).is_none() {
            return Job::spawn(format!("Entpacke „{name}“"), move || unpack_foreign(&p));
        }
        Job::spawn(format!("Entpacke „{name}“"), move || match pack::archive::unpack(&p) {
            Ok(dest) => Ok(format!("Entpackt nach „{}“", dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())),
            Err(e) => Err(format!("Entpacken fehlgeschlagen: {e}")),
        })
    }

    /// Alles zusammen in ein ZIP-Archiv neben dem ersten Objekt
    pub fn compress(src: Vec<PathBuf>) -> Job {
        Job::spawn(format!("Komprimiere {}", n_obj(src.len())), move || {
            let dir = src.first().and_then(|p| p.parent()).ok_or("nichts ausgewählt")?;
            let stem = match src.as_slice() {
                [p] if p.is_dir() => p.file_name(),
                [p] => p.file_stem(),
                _ => None,
            };
            let to = free_file(dir, &stem.map_or("Archiv".into(), |s| s.to_string_lossy().into_owned()), ".zip");
            let mut c = container("bsdtar");
            c.args(["--format", "zip", "-cf"]).arg(&to);
            for s in &src {
                let (Some(d), Some(n)) = (s.parent(), s.file_name()) else { continue };
                // „./“ davor: Namen wie „-x“ oder „@y“ wären sonst Befehle
                c.arg("-C").arg(d).arg(Path::new(".").join(n));
            }
            match output(c) {
                Ok(_) => Ok(format!("Archiv „{}“ angelegt", name_of(&to))),
                Err(e) => {
                    // Das halbe Archiv stammt von hier
                    let _ = std::fs::remove_file(&to);
                    Err(format!("Komprimieren fehlgeschlagen: {e}"))
                }
            }
        })
    }

    /// Archiv oder Ordner als Symbolpaket für das ganze System übernehmen
    pub fn icon_pack(p: PathBuf) -> Job {
        Job::spawn("Übernehme Symbolpaket".into(), move || {
            let mut c = std::process::Command::new(boxed());
            c.args(["design", "importieren"]).arg(&p);
            let t = output(c)?;
            let n = t.lines().rev().find_map(|l| l.split_once('\t')).map(|x| x.1.to_string()).ok_or("Darin war kein Paket")?;
            Ok(format!("„{n}“ ist da – auswählen unter Einstellungen → Designs"))
        })
    }

    pub fn copy(src: Vec<PathBuf>, dest: PathBuf) -> Job {
        Job::spawn(format!("Kopiere {}", n_obj(src.len())), move || {
            for s in &src {
                let name = s.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if dest.starts_with(s) {
                    return Err(format!("„{name}“ kann nicht in sich selbst kopiert werden"));
                }
                // Kopie im selben Ordner: „Name 2“
                let to = pack::archive::free_name(&dest, &name);
                copy_tree(s, &to).map_err(|e| format!("Kopieren von „{name}“ fehlgeschlagen: {e}"))?;
            }
            Ok(format!("{} kopiert", n_obj(src.len())))
        })
    }

    pub fn moves(src: Vec<PathBuf>, dest: PathBuf) -> Job {
        Job::spawn(format!("Verschiebe {}", n_obj(src.len())), move || {
            for s in &src {
                let name = s.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if s.parent() == Some(dest.as_path()) {
                    continue;
                }
                if dest.starts_with(s) {
                    return Err(format!("„{name}“ kann nicht in sich selbst verschoben werden"));
                }
                let to = pack::archive::free_name(&dest, &name);
                move_path(s, &to).map_err(|e| format!("Verschieben von „{name}“ fehlgeschlagen: {e}"))?;
            }
            Ok(format!("{} verschoben", n_obj(src.len())))
        })
    }

    /// In den Papierkorb (freedesktop: files/ + info/*.trashinfo)
    pub fn trash(src: Vec<PathBuf>) -> Job {
        Job::spawn(format!("{} in den Papierkorb", n_obj(src.len())), move || {
            let files = crate::trash_dir();
            let info = files.parent().unwrap().join("info");
            std::fs::create_dir_all(&files).map_err(|e| e.to_string())?;
            std::fs::create_dir_all(&info).map_err(|e| e.to_string())?;
            for s in &src {
                let name = s.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let to = pack::archive::free_name(&files, &name);
                let tname = to.file_name().unwrap().to_string_lossy().into_owned();
                let now = DateTime::from_unix(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0));
                let stamp = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", now.year, now.month, now.day, now.hour, now.minute, now.second);
                let _ = std::fs::write(info.join(format!("{tname}.trashinfo")), format!("[Trash Info]\nPath={}\nDeletionDate={stamp}\n", s.display()));
                move_path(s, &to).map_err(|e| format!("„{name}“: {e}"))?;
            }
            Ok(format!("{} im Papierkorb", n_obj(src.len())))
        })
    }

    /// Aus dem Papierkorb an den alten Ort zurück
    pub fn restore(src: Vec<PathBuf>) -> Job {
        Job::spawn(format!("Stelle {} wieder her", n_obj(src.len())), move || {
            let info = crate::trash_dir().parent().unwrap().join("info");
            for s in &src {
                let name = s.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let ti = info.join(format!("{name}.trashinfo"));
                let orig = std::fs::read_to_string(&ti).ok().and_then(|t| t.lines().find_map(|l| l.strip_prefix("Path=")).map(PathBuf::from));
                let orig = orig.unwrap_or_else(|| crate::home().join(&name));
                let dir = orig.parent().map(Path::to_path_buf).unwrap_or_else(crate::home);
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let to = pack::archive::free_name(&dir, &orig.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name.clone()));
                move_path(s, &to).map_err(|e| format!("„{name}“: {e}"))?;
                let _ = std::fs::remove_file(ti);
            }
            Ok(format!("{} wiederhergestellt", n_obj(src.len())))
        })
    }

    /// Endgültig löschen (nur im Papierkorb angeboten)
    pub fn delete(src: Vec<PathBuf>) -> Job {
        Job::spawn(format!("Lösche {} endgültig", n_obj(src.len())), move || {
            let info = crate::trash_dir().parent().unwrap().join("info");
            for s in &src {
                let r = if std::fs::symlink_metadata(s).map(|m| m.is_dir()).unwrap_or(false) { std::fs::remove_dir_all(s) } else { std::fs::remove_file(s) };
                r.map_err(|e| format!("„{}“: {e}", s.display()))?;
                if let Some(n) = s.file_name() {
                    let _ = std::fs::remove_file(info.join(format!("{}.trashinfo", n.to_string_lossy())));
                }
            }
            Ok(format!("{} gelöscht", n_obj(src.len())))
        })
    }
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn boxed() -> String {
    std::env::var("LUCENT_BOX").unwrap_or_else(|_| "/bin/lucent-box".into())
}

/// Programm aus dem Arch-Container
fn container(prog: &str) -> std::process::Command {
    let mut c = std::process::Command::new(boxed());
    c.args(["run", prog]);
    c
}

/// Ausgabe eines Programms oder die letzte Zeile seiner Fehlermeldung
fn output(mut c: std::process::Command) -> Result<String, String> {
    let o = c.stdin(std::process::Stdio::null()).output().map_err(|e| format!("Der Arch-Container antwortet nicht ({e})"))?;
    if o.status.success() {
        return Ok(String::from_utf8_lossy(&o.stdout).into_owned());
    }
    let e = String::from_utf8_lossy(&o.stderr);
    Err(e.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("unbekannter Fehler").trim_start_matches("lucent-box: ").to_string())
}

/// „Name.zip“, sonst „Name 2.zip“ …: Die Endung bleibt hinten
pub fn free_file(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let p = dir.join(format!("{stem}{ext}"));
    if std::fs::symlink_metadata(&p).is_err() {
        return p;
    }
    (2..).map(|i| dir.join(format!("{stem} {i}{ext}"))).find(|p| std::fs::symlink_metadata(p).is_err()).unwrap()
}

/// Lässt sich das entpacken (selbst oder mit bsdtar aus dem Container)?
pub fn archive(name: &str) -> bool {
    pack::archive::kind(name).is_some() || pack::archive::unsupported(name)
}

/// 7z, rar, xz und bz2 kann bsdtar; es bleibt von selbst im Zielordner
fn unpack_foreign(p: &Path) -> Result<String, String> {
    let name = name_of(p);
    let low = name.to_ascii_lowercase();
    let end = [".tar.xz", ".tar.bz2", ".tar.lz", ".tar.lzma"].iter().find(|e| low.ends_with(**e)).map_or_else(|| name.rfind('.').unwrap_or(name.len()), |e| name.len() - e.len());
    let dest = pack::archive::free_name(p.parent().unwrap_or(Path::new("/")), &name[..end]);
    std::fs::create_dir(&dest).map_err(|e| format!("Entpacken fehlgeschlagen: {e}"))?;
    let mut c = container("bsdtar");
    c.arg("-xf").arg(p).arg("-C").arg(&dest);
    match output(c) {
        Ok(_) => Ok(format!("Entpackt nach „{}“", name_of(&dest))),
        Err(e) => {
            // Nur wenn er leer geblieben ist
            let _ = std::fs::remove_dir(&dest);
            Err(format!("Entpacken fehlgeschlagen: {e}"))
        }
    }
}

/// Liegt darin ein Symbolthema? Archive lassen sich erst beim Übernehmen prüfen
pub fn maybe_icon_pack(e: &Entry) -> bool {
    if e.dir { e.path.join("index.theme").is_file() } else { archive(&e.name) }
}

/// Terminal in einem Ordner öffnen
pub fn terminal(dir: &Path) -> Result<(), String> {
    let mut c = std::process::Command::new("/bin/lucent-term").current_dir(dir).stdin(std::process::Stdio::null()).spawn().map_err(|e| format!("Terminal: {e}"))?;
    std::thread::spawn(move || c.wait());
    Ok(())
}

pub fn edit_text(p: &Path) -> Result<String, String> {
    let mut c = std::process::Command::new("/bin/lucent-apps").arg("text").arg(p).stdin(std::process::Stdio::null()).spawn().map_err(|e| format!("Öffnen fehlgeschlagen: {e}"))?;
    std::thread::spawn(move || c.wait());
    Ok("dem Texteditor".into())
}

fn n_obj(n: usize) -> String {
    if n == 1 {
        "1 Objekt".into()
    } else {
        format!("{n} Objekte")
    }
}

/// Ordner samt Inhalt kopieren; Symlinks bleiben Symlinks
fn copy_tree(src: &Path, dest: &Path) -> std::io::Result<()> {
    let md = std::fs::symlink_metadata(src)?;
    if md.file_type().is_symlink() {
        let target = std::fs::read_link(src)?;
        return std::os::unix::fs::symlink(target, dest);
    }
    if md.is_dir() {
        std::fs::create_dir(dest)?;
        for e in std::fs::read_dir(src)?.flatten() {
            copy_tree(&e.path(), &dest.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(src, dest).map(|_| ())
    }
}

/// Umbenennen; über Dateisystemgrenzen hinweg kopieren und dann löschen
fn move_path(src: &Path, dest: &Path) -> std::io::Result<()> {
    match std::fs::rename(src, dest) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(18) => {
            copy_tree(src, dest)?;
            if std::fs::symlink_metadata(src)?.is_dir() {
                std::fs::remove_dir_all(src)
            } else {
                std::fs::remove_file(src)
            }
        }
        Err(e) => Err(e),
    }
}
