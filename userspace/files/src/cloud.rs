//! Was iCloud Drive noch hochladen muss.
//!
//! rclone nimmt Dateien sofort an und lädt sie danach im Hintergrund hoch. Solange es läuft, sagt
//! es über seinen Socket, was in der Warteschlange steht. Ist iCloud nicht eingehängt, verraten
//! die Merkdateien des Zwischenspeichers, was beim letzten Mal liegen geblieben ist.

use lucent_ui::json::Json;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Pfad innerhalb von iCloud Drive
    pub path: String,
    pub size: u64,
    /// Läuft gerade: Anteil 0 … 1 (0, solange rclone noch nichts meldet)
    pub sending: Option<f32>,
    /// So viele Versuche sind schon gescheitert
    pub failed: u32,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Cloud {
    pub items: Vec<Item>,
    /// Eingehängt: nur dann wird auch wirklich hochgeladen
    pub live: bool,
}

/// Zustand einer Zeile (Ordner: alles darin zusammen)
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Sending(f32),
    Waiting,
}

impl Cloud {
    pub fn sending(&self) -> usize {
        self.items.iter().filter(|i| i.sending.is_some()).count()
    }

    pub fn mark(&self, rel: &Path) -> Option<Mark> {
        let (mut total, mut done, mut any, mut run) = (0u64, 0.0f64, false, false);
        for i in self.items.iter().filter(|i| Path::new(&i.path).starts_with(rel)) {
            any = true;
            total += i.size;
            if let Some(p) = i.sending {
                run = true;
                done += p as f64 * i.size as f64;
            }
        }
        match (any, run) {
            (false, _) => None,
            (_, true) => Some(Mark::Sending((done / total.max(1) as f64).clamp(0.0, 1.0) as f32)),
            _ => Some(Mark::Waiting),
        }
    }

    /// Satz für die Fußzeile
    pub fn text(&self) -> Option<String> {
        let all = self.items.len();
        if all == 0 {
            return None;
        }
        let files = |n: usize| format!("{n} Datei{}", if n == 1 { "" } else { "en" });
        let (run, failed) = (self.sending(), self.items.iter().filter(|i| i.failed > 0 && i.sending.is_none()).count());
        if !self.live {
            return Some(format!("{} noch nicht hochgeladen. Öffne iCloud Drive, dann geht es weiter", files(all)));
        }
        let mut s = if run > 0 { format!("{} wird hochgeladen", files(run)) } else { format!("{} noch nicht hochgeladen", files(all)) };
        if run > 1 {
            s = s.replace("wird", "werden");
        }
        if run > 0 && all > run {
            s.push_str(&format!(", {} noch", if all - run == 1 { "1 wartet".into() } else { format!("{} warten", all - run) }));
        }
        let size = self.items.iter().map(|i| i.size as f64 * (1.0 - i.sending.unwrap_or(0.0) as f64)).sum::<f64>() as u64;
        s.push_str(&format!(" · noch {}", crate::fsops::human(size)));
        if failed > 0 {
            s.push_str(&format!(" · bei {failed} klappte es noch nicht, neuer Versuch folgt"));
        }
        Some(s)
    }
}

fn num(j: &Json, key: &str) -> f64 {
    match j.get(key) {
        Some(Json::Num(n)) => *n,
        _ => 0.0,
    }
}

/// Antworten von `vfs/queue` und `core/stats` zusammenführen
fn merge(queue: &Json, stats: Option<&Json>) -> Vec<Item> {
    let list = |j: Option<&Json>, key: &str| j.and_then(|j| j.get(key)).map(|a| a.arr().to_vec()).unwrap_or_default();
    let running = list(stats, "transferring");
    let mut v: Vec<Item> = list(Some(queue), "queue")
        .iter()
        .filter_map(|q| {
            let path = q.str("name")?.to_string();
            let up = q.get("uploading") == Some(&Json::Bool(true));
            let part = running.iter().find(|t| t.str("name") == Some(path.as_str())).map_or(0.0, |t| num(t, "bytes") / num(t, "size").max(1.0));
            let tries = num(q, "tries") as u32;
            // Der laufende Versuch zählt schon mit
            Some(Item { size: num(q, "size").max(0.0) as u64, sending: up.then_some(part.clamp(0.0, 1.0) as f32), failed: if up { tries.saturating_sub(1) } else { tries }, path })
        })
        .collect();
    v.sort_by(|a, b| a.path.cmp(&b.path));
    v
}

fn ask(sock: &Path, call: &str) -> Option<Json> {
    let mut s = UnixStream::connect(sock).ok()?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(3)));
    // HTTP/1.0: Die Antwort endet mit der Verbindung und kommt nicht in Stücken
    // In einem Stück senden, `write!` schickte jeden Teil einzeln
    let req = format!("POST /{call} HTTP/1.0\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}");
    s.write_all(req.as_bytes()).ok()?;
    let mut b = Vec::new();
    s.take(8 << 20).read_to_end(&mut b).ok()?;
    let t = String::from_utf8_lossy(&b);
    let (head, body) = t.split_once("\r\n\r\n")?;
    if head.split_whitespace().nth(1) != Some("200") {
        return None;
    }
    Json::parse(body).ok()
}

/// Liegen gebliebenes aus dem Zwischenspeicher: Merkdateien mit „Dirty“
fn left_over(cache: &Path) -> Vec<Item> {
    let mut out = Vec::new();
    let mut todo: Vec<(PathBuf, PathBuf)> = std::fs::read_dir(cache.join("vfsMeta")).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("icloud")).map(|e| (e.path(), PathBuf::new())).collect();
    let mut seen = 0;
    while let Some((dir, rel)) = todo.pop() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            seen += 1;
            if seen > 20_000 {
                return out;
            }
            let rel = rel.join(e.file_name());
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                todo.push((e.path(), rel));
                continue;
            }
            let Some(j) = std::fs::read_to_string(e.path()).ok().and_then(|t| Json::parse(&t).ok()) else { continue };
            if j.get("Dirty") == Some(&Json::Bool(true)) {
                out.push(Item { path: rel.to_string_lossy().into_owned(), size: num(&j, "Size").max(0.0) as u64, sending: None, failed: 0 });
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Fragt im Hintergrund nach und meldet sich nur, wenn sich etwas geändert hat
pub struct Watch {
    rx: Receiver<Cloud>,
    wake: UnixStream,
}

impl Watch {
    pub fn start(home: PathBuf) -> Option<Watch> {
        let (wake, mut tell) = UnixStream::pair().ok()?;
        let _ = wake.set_nonblocking(true);
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let (sock, cache) = (home.join(".cache/lucent/icloud.sock"), home.join(".cache/rclone"));
            let mut last = Cloud::default();
            loop {
                let now = match ask(&sock, "vfs/queue") {
                    Some(q) => {
                        let busy = q.get("queue").is_some_and(|a| !a.arr().is_empty());
                        let stats = if busy { ask(&sock, "core/stats") } else { None };
                        Cloud { items: merge(&q, stats.as_ref()), live: true }
                    }
                    None => Cloud { items: left_over(&cache), live: false },
                };
                let pause = match (now.live, now.items.is_empty()) {
                    (true, false) => 1,
                    (true, true) => 3,
                    _ => 15,
                };
                if now != last {
                    last = now.clone();
                    if tx.send(now).is_err() || tell.write_all(&[1]).is_err() {
                        return;
                    }
                }
                std::thread::sleep(Duration::from_secs(pause));
            }
        });
        Some(Watch { rx, wake })
    }

    pub fn fd(&self) -> i32 {
        self.wake.as_raw_fd()
    }

    /// Neuester Stand, falls es einen gibt
    pub fn news(&mut self) -> Option<Cloud> {
        let _ = self.wake.read(&mut [0u8; 64]);
        self.rx.try_iter().last()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUEUE: &str = r#"{"queue":[
        {"name":"Fotos/b.jpg","id":2,"size":1000,"expiry":-1.5,"tries":1,"delay":5,"uploading":true},
        {"name":"Fotos/a.jpg","id":1,"size":3000,"expiry":2.5,"tries":0,"delay":5,"uploading":false},
        {"name":"Brief.txt","id":3,"size":10,"expiry":9,"tries":2,"delay":20,"uploading":false}]}"#;
    const STATS: &str = r#"{"bytes":5,"transferring":[{"name":"Fotos/b.jpg","bytes":400,"size":1000,"eta":null}]}"#;

    #[test]
    fn warteschlange() {
        let (q, s) = (Json::parse(QUEUE).unwrap(), Json::parse(STATS).unwrap());
        let c = Cloud { items: merge(&q, Some(&s)), live: true };
        assert_eq!(c.mark(Path::new("Fotos/b.jpg")), Some(Mark::Sending(0.4)));
        assert_eq!(c.mark(Path::new("Fotos/a.jpg")), Some(Mark::Waiting));
        assert_eq!(c.mark(Path::new("Fotos")), Some(Mark::Sending(0.1)), "Ordner: alles darin zusammen");
        assert_eq!(c.mark(Path::new("Foto")), None);
        let t = c.text().unwrap();
        assert!(t.starts_with("1 Datei wird hochgeladen, 2 warten noch · noch ") && t.contains("bei 1 klappte"), "{t}");
        assert!(Cloud { items: merge(&Json::parse(r#"{"queue":null}"#).unwrap(), None), live: true }.text().is_none());
    }

    #[test]
    fn fragen_und_liegengebliebenes() {
        let d = std::env::temp_dir().join(format!("lucent-wolke-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let meta = d.join(".cache/rclone/vfsMeta/icloud/Fotos");
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::create_dir_all(d.join(".cache/lucent")).unwrap();
        std::fs::write(meta.join("neu.jpg"), r#"{"Size":7,"Dirty":true}"#).unwrap();
        std::fs::write(meta.join("alt.jpg"), r#"{"Size":7,"Dirty":false}"#).unwrap();
        let v = left_over(&d.join(".cache/rclone"));
        assert_eq!(v.iter().map(|i| i.path.as_str()).collect::<Vec<_>>(), ["Fotos/neu.jpg"]);
        assert!(Cloud { items: v, live: false }.text().unwrap().starts_with("1 Datei noch nicht hochgeladen"));
        // Nachgestelltes rclone
        let sock = d.join(".cache/lucent/icloud.sock");
        let l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = c.unwrap();
                let mut b = [0u8; 1024];
                let n = c.read(&mut b).unwrap();
                let body = if b[..n].starts_with(b"POST /vfs/queue ") { QUEUE } else { STATS };
                let _ = write!(c, "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{body}");
            }
        });
        let mut w = Watch::start(d.clone()).unwrap();
        let c = w.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(c.live && c.items.len() == 3 && c.sending() == 1);
        assert!(w.news().is_none());
        let _ = std::fs::remove_dir_all(d);
    }
}
