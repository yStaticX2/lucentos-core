//! Dateisuche im Hintergrund: im aktuellen Ordner (samt Unterordnern) oder überall.

use crate::fsops::{self, Entry};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

/// Mehr Treffer liest niemand durch
pub const MAX: usize = 1000;

pub struct Search {
    rx: Receiver<Entry>,
    stop: Arc<AtomicBool>,
    pub running: bool,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Search {
    /// Alle Wörter müssen im Namen vorkommen, Groß/klein ist egal
    pub fn start(query: &str, roots: Vec<PathBuf>, hidden: bool) -> Search {
        let words: Vec<String> = query.to_lowercase().split_whitespace().map(String::from).collect();
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let halt = stop.clone();
        std::thread::spawn(move || {
            let mut found = 0;
            for (i, root) in roots.iter().enumerate() {
                // Breitensuche: Naheliegendes erscheint zuerst
                let mut queue = std::collections::VecDeque::from([root.clone()]);
                while let Some(dir) = queue.pop_front() {
                    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                        if halt.load(Ordering::Relaxed) || found >= MAX {
                            return;
                        }
                        let name = e.file_name().to_string_lossy().into_owned();
                        if !hidden && name.starts_with('.') {
                            continue;
                        }
                        let path = e.path();
                        let low = name.to_lowercase();
                        if words.iter().all(|w| low.contains(w.as_str())) {
                            if let Some(x) = fsops::entry(path.clone(), name) {
                                found += 1;
                                if tx.send(x).is_err() {
                                    return;
                                }
                            }
                        }
                        // Links nicht folgen (Kreise), bereits durchsuchte Bereiche auslassen
                        if e.file_type().is_ok_and(|t| t.is_dir()) && !skip(&path) && !roots[..i].contains(&path) {
                            queue.push_back(path);
                        }
                    }
                }
            }
        });
        Search { rx, stop, running: true }
    }

    /// Neue Treffer abholen
    pub fn poll(&mut self) -> Vec<Entry> {
        let mut v = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(e) => v.push(e),
                Err(TryRecvError::Empty) => return v,
                Err(TryRecvError::Disconnected) => {
                    self.running = false;
                    return v;
                }
            }
        }
    }
}

/// Ohne eigene Dateien: Kernel-Ansichten, doppelt eingehängte Ordner, das Netzlaufwerk iCloud
fn skip(p: &Path) -> bool {
    ["/proc", "/sys", "/dev", "/run", "/data/home"].iter().any(|s| p == Path::new(s)) || p == crate::home().join("iCloud")
}

/// „Überall“: erst eigene Dateien, dann eingesteckte Laufwerke, dann das System
pub fn everywhere() -> Vec<PathBuf> {
    vec![crate::home(), "/run/media".into(), "/".into()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn findet_in_unterordnern() {
        let d = std::env::temp_dir().join(format!("lucent-suche-{}", std::process::id()));
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        std::fs::create_dir_all(d.join(".x")).unwrap();
        for f in ["Rechnung 2026.pdf", "a/b/alte rechnung.txt", "a/bild.png", ".x/rechnung"] {
            std::fs::write(d.join(f), "").unwrap();
        }
        let run = |q: &str, hidden: bool| {
            let mut s = Search::start(q, vec![d.clone()], hidden);
            let mut v = Vec::new();
            while s.running {
                v.extend(s.poll().into_iter().map(|e| e.name));
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            v
        };
        assert_eq!(run("RECHNUNG", false), ["Rechnung 2026.pdf", "alte rechnung.txt"]);
        assert_eq!(run("txt rech", false), ["alte rechnung.txt"]);
        assert_eq!(run("rechnung", true).len(), 3);
        let _ = std::fs::remove_dir_all(d);
    }
}
