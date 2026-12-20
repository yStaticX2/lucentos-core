//! Texteditor: öffnen, bearbeiten, suchen und ersetzen, sichern. Standard für .txt, .md & Co.

use crate::editor::{Editor, MAX};
use crate::kit::*;
use lucent_ui::canvas::Canvas;
use lucent_ui::icons::Icon;
use lucent_ui::keymap::Key;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

const EDIT: u32 = 1;
const OPEN: u32 = 2;
const SAVE: u32 = 3;
const FIND: u32 = 4;
const NEW: u32 = 5;
const BIG: u32 = 6;
const SMALL: u32 = 7;
const FIND_FIELD: u32 = 8;
const WITH_FIELD: u32 = 9;
const PREV: u32 = 10;
const NEXT: u32 = 11;
const REPLACE: u32 = 12;
const ASK_SAVE: u32 = 13;
const ASK_DROP: u32 = 14;
const ASK_STAY: u32 = 15;
const PANEL: u32 = 900;
const SLIDE: u32 = 901;

/// Was nach „Sichern?“ geschehen soll
#[derive(Clone, PartialEq)]
enum Then {
    Quit,
    New,
    Open(PathBuf),
}

#[derive(PartialEq)]
enum Focus {
    Text,
    Find,
    With,
}

pub struct Text {
    ed: Editor,
    path: Option<PathBuf>,
    changed: bool,
    /// Zeilenenden der Datei waren \r\n
    crlf: bool,
    /// Stand der Datei beim Laden oder Sichern, um fremde Änderungen zu bemerken
    seen: Option<std::time::SystemTime>,
    status: Option<(String, bool)>,
    finding: bool,
    focus: Focus,
    find: Field,
    with: Field,
    ask: Option<Then>,
    /// Auswahlfenster läuft: Antwort, und ob es ums Sichern geht
    chooser: Option<(Receiver<Option<PathBuf>>, bool)>,
    after: Option<Then>,
}

/// Datei als Text: (Inhalt, war CRLF)
fn decode(d: &[u8]) -> Result<(String, bool), String> {
    if d.len() > MAX {
        return Err("Die Datei ist zu groß für den Editor (über 16 MB)".into());
    }
    if d.contains(&0) {
        return Err("Das ist keine Textdatei".into());
    }
    let d = d.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(d);
    // Alte Dateien in Latin-1 statt UTF-8: jedes Byte ist ein Zeichen
    let t = std::str::from_utf8(d).map(String::from).unwrap_or_else(|_| d.iter().map(|&b| b as char).collect());
    let crlf = t.contains("\r\n");
    Ok((if crlf { t.replace("\r\n", "\n") } else { t }, crlf))
}

/// „file:///a%20b“ → /a b
pub fn from_uri(u: &str) -> Option<PathBuf> {
    let b = u.trim().strip_prefix("file://")?.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let code = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(code.unwrap_or(b[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    Some(PathBuf::from(<std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(out)))
}

impl Text {
    pub fn new(path: Option<PathBuf>) -> Text {
        let mut ed = Editor::new(EDIT);
        ed.numbers = true;
        let mut t = Text {
            ed,
            path: None,
            changed: false,
            crlf: false,
            seen: None,
            status: None,
            finding: false,
            focus: Focus::Text,
            find: Field::default(),
            with: Field::default(),
            ask: None,
            chooser: None,
            after: None,
        };
        if let Some(p) = path {
            t.load(&p);
        }
        t
    }

    fn load(&mut self, p: &Path) {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let text = match std::fs::read(p) {
            Ok(d) => decode(&d),
            // Neue Datei unter diesem Namen
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((String::new(), false)),
            Err(e) => Err(format!("„{name}“ lässt sich nicht öffnen: {e}")),
        };
        match text {
            Ok((t, crlf)) => {
                let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                self.ed.markdown = matches!(ext.as_str(), "md" | "markdown");
                self.ed.mono = !matches!(ext.as_str(), "md" | "markdown" | "txt" | "");
                self.ed.numbers = self.ed.mono;
                self.ed.set(t);
                (self.crlf, self.changed, self.status) = (crlf, false, None);
                self.seen = std::fs::metadata(p).and_then(|m| m.modified()).ok();
                self.path = Some(p.to_path_buf());
            }
            Err(e) => self.status = Some((e, false)),
        }
    }

    fn choose(&mut self, save: bool) {
        if self.chooser.is_some() {
            return;
        }
        let dir = self.path.as_ref().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| home().join("Dokumente"));
        let name = self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or("Ohne Titel.txt".into());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut c = std::process::Command::new("/bin/lucent-files");
            c.args(["--waehlen", if save { "speichern" } else { "oeffnen" }]).arg(format!("ordner={}", dir.display()));
            if save {
                c.arg(format!("name={name}"));
            }
            let out = c.stdin(std::process::Stdio::null()).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
            let _ = tx.send(out.and_then(|o| from_uri(o.split('\0').next().unwrap_or(""))));
        });
        self.chooser = Some((rx, save));
    }

    /// true = gesichert (sonst läuft die Frage nach dem Namen oder es gab einen Fehler)
    fn save(&mut self) -> bool {
        let Some(p) = self.path.clone() else {
            self.choose(true);
            return false;
        };
        let now = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
        if now.is_some() && now != self.seen && self.status.as_ref().is_none_or(|s| !s.0.starts_with("Die Datei wurde")) {
            self.status = Some(("Die Datei wurde inzwischen woanders geändert. Noch einmal sichern überschreibt sie.".into(), false));
            return false;
        }
        let t = if self.crlf { self.ed.text.replace('\n', "\r\n") } else { self.ed.text.clone() };
        match write_file(&p, t.as_bytes()) {
            Ok(()) => {
                self.changed = false;
                self.seen = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
                self.status = Some(("Gesichert".into(), true));
                true
            }
            Err(e) => {
                self.status = Some((e, false));
                false
            }
        }
    }

    /// Erst nachfragen, wenn etwas verloren ginge
    fn leave(&mut self, ui: &mut Ui, then: Then) {
        if self.changed {
            self.ask = Some(then);
            ui.kick(SLIDE, 1.0);
        } else {
            self.go(ui, then);
        }
    }

    fn go(&mut self, ui: &mut Ui, then: Then) {
        (self.ask, self.after) = (None, None);
        match then {
            Then::Quit => ui.quit = true,
            Then::New => {
                self.ed.set(String::new());
                (self.ed.markdown, self.ed.mono, self.ed.numbers) = (false, false, false);
                (self.path, self.changed, self.crlf, self.status, self.seen) = (None, false, false, None, None);
            }
            Then::Open(p) => self.load(&p),
        }
        ui.dirty = true;
    }

    fn search(&mut self, back: bool) {
        self.ed.find = self.find.text.to_lowercase();
        self.status = match self.ed.find_next(back) {
            Some((i, n)) => Some((format!("Treffer {i} von {n}"), true)),
            None if self.ed.find.is_empty() => None,
            None => Some(("Nichts gefunden".into(), false)),
        };
    }

    fn open_find(&mut self, ui: &mut Ui, on: bool) {
        if on {
            let s = self.ed.caret.selected(&self.ed.text).to_string();
            if !s.is_empty() && !s.contains('\n') {
                self.find.set(&s);
            }
            self.find.caret.select_all(&self.find.text);
            self.ed.find = self.find.text.to_lowercase();
        } else {
            self.ed.find.clear();
            self.status = None;
        }
        self.finding = on;
        self.focus = if on { Focus::Find } else { Focus::Text };
        ui.dirty = true;
    }
}

impl App for Text {
    fn title(&self) -> String {
        let n = self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or("Ohne Titel".into());
        if self.changed { format!("{n} – geändert") } else { n }
    }

    fn timeout(&self) -> i32 {
        if self.chooser.is_some() { 80 } else { -1 }
    }

    fn close(&mut self, ui: &mut Ui) -> bool {
        self.leave(ui, Then::Quit);
        false
    }

    fn tick(&mut self, ui: &mut Ui) {
        let Some((rx, save)) = &self.chooser else { return };
        let save = *save;
        let Ok(p) = rx.try_recv() else { return };
        self.chooser = None;
        ui.dirty = true;
        match p {
            Some(p) if save => {
                self.seen = std::fs::metadata(&p).and_then(|m| m.modified()).ok(); // Überschreiben ist dort schon bestätigt
                self.path = Some(p);
                if self.save() {
                    if let Some(t) = self.after.take() {
                        self.go(ui, t);
                    }
                }
            }
            Some(p) => self.leave(ui, Then::Open(p)),
            None => self.after = None,
        }
    }

    fn draw(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        let (w, h) = (ui.w, ui.h);
        let pal = ui.pal.clone();
        let mut x = 10.0;
        for (icon, id) in [(Icon::Plus, NEW), (Icon::Folder, OPEN), (Icon::Download, SAVE), (Icon::Search, FIND)] {
            ui.tool(cv, x, 8.0, icon, id, id == FIND && self.finding);
            x += 34.0;
        }
        let t = self.title();
        ui.label(cv, F::Bold, rect(x + 10.0, 8.0, w - 2.0 * x - 20.0, 30.0), &t, 13.5, pal.text, 1);
        ui.button(cv, rect(w - 74.0, 9.0, 30.0, 28.0), "A−", SMALL, false);
        ui.button(cv, rect(w - 40.0, 9.0, 30.0, 28.0), "A+", BIG, false);
        ui.fill(cv, rect(0.0, 46.0, w, 1.0), pal.line);

        // Suchleiste gleitet von oben herein
        let open = ui.glide(PANEL, self.finding as u8 as f32).clamp(0.0, 1.1);
        let bar = 46.0 * open;
        let foot = 28.0;
        let body = rect(0.0, 47.0 + bar, w, h - 47.0 - bar - foot);
        self.ed.draw(ui, cv, body, self.focus == Focus::Text && self.ask.is_none(), "Schreib los …");
        if open > 0.02 {
            let old = cv.clip();
            ui.clip(cv, rect(0.0, 47.0, w, bar));
            let y = 47.0 + bar - 38.0;
            let fw = ((w - 330.0) / 2.0).max(90.0);
            self.find.draw(ui, cv, rect(12.0, y, fw, 30.0), "Suchen", Some(Icon::Search), FIND_FIELD, self.focus == Focus::Find);
            ui.tool(cv, 16.0 + fw, y, Icon::ChevronUp, PREV, false);
            ui.tool(cv, 48.0 + fw, y, Icon::ChevronDown, NEXT, false);
            self.with.draw(ui, cv, rect(88.0 + fw, y, fw, 30.0), "Ersetzen durch", None, WITH_FIELD, self.focus == Focus::With);
            ui.button(cv, rect(98.0 + 2.0 * fw, y, 130.0, 30.0), "Alle ersetzen", REPLACE, false);
            cv.set_clip(old);
        }

        // Fußzeile
        ui.fill(cv, rect(0.0, h - foot, w, 1.0), pal.line);
        let (line, col) = self.ed.place();
        let words = self.ed.text.split_whitespace().count();
        let right = format!("Zeile {line}, Spalte {col}  ·  {words} Wörter");
        ui.label(cv, F::Ui, rect(w * 0.5, h - foot, w * 0.5 - 14.0, foot), &right, 12.0, pal.text_dim, 2);
        if let Some((s, ok)) = &self.status {
            ui.label(cv, F::Ui, rect(14.0, h - foot, w * 0.6, foot), s, 12.0, if *ok { pal.text_dim } else { RED }, 0);
        }

        if self.ask.is_some() {
            let (off, arrival) = ui.arrive(cv, SLIDE, rect(0.0, 0.0, w, h), 1.0);
            ui.fill(cv, rect(0.0, 0.0, w, h), lucent_ui::Color::BLACK.with_alpha(0.35));
            ui.hit(rect(0.0, 0.0, w, h), 0);
            let r = rect((w - 400.0) / 2.0, (h - 150.0) / 2.0 - 40.0 * off, 400.0, 150.0);
            ui.round(cv, r, 16.0, pal.window_solid);
            ui.ring(cv, r, 16.0, 1.0, pal.border);
            let (x, y) = (r.x as f32, r.y as f32);
            ui.label(cv, F::Bold, rect(x + 20.0, y + 18.0, 360.0, 24.0), "Änderungen sichern?", 15.0, pal.text, 0);
            ui.label(cv, F::Ui, rect(x + 20.0, y + 46.0, 360.0, 22.0), "Sonst gehen sie verloren.", 13.0, pal.text_dim, 0);
            ui.button(cv, rect(x + 20.0, y + 102.0, 100.0, 32.0), "Verwerfen", ASK_DROP, false);
            ui.button(cv, rect(x + 170.0, y + 102.0, 100.0, 32.0), "Abbrechen", ASK_STAY, false);
            ui.button(cv, rect(x + 280.0, y + 102.0, 100.0, 32.0), "Sichern", ASK_SAVE, true);
            arrival.settle(cv);
        }
    }

    fn press(&mut self, ui: &mut Ui, id: u32) {
        match id {
            EDIT => {
                self.focus = Focus::Text;
                self.ed.press(ui);
            }
            NEW => self.leave(ui, Then::New),
            OPEN => self.choose(false),
            SAVE => _ = self.save(),
            FIND => self.open_find(ui, !self.finding),
            BIG | SMALL => {
                self.ed.size = (self.ed.size + if id == BIG { 1.0 } else { -1.0 }).clamp(9.0, 32.0);
                self.ed.relayout();
            }
            FIND_FIELD => {
                self.focus = Focus::Find;
                self.find.press(ui);
            }
            WITH_FIELD => {
                self.focus = Focus::With;
                self.with.press(ui);
            }
            PREV => self.search(true),
            NEXT => self.search(false),
            REPLACE => {
                self.ed.find = self.find.text.to_lowercase();
                let n = self.ed.replace_all(&self.with.text);
                self.changed |= n > 0;
                self.status = Some((format!("{n} Stellen ersetzt"), n > 0));
            }
            ASK_DROP => {
                if let Some(t) = self.ask.take() {
                    self.go(ui, t);
                }
            }
            ASK_STAY => self.ask = None,
            ASK_SAVE => {
                let t = self.ask.take();
                if self.save() {
                    if let Some(t) = t {
                        self.go(ui, t);
                    }
                } else if self.chooser.is_some() {
                    self.after = t;
                }
            }
            _ => {}
        }
    }

    fn drag(&mut self, ui: &mut Ui) {
        match self.focus {
            Focus::Text => self.ed.drag(ui),
            Focus::Find => self.find.drag(ui),
            Focus::With => self.with.drag(ui),
        }
    }

    fn release(&mut self, _: &mut Ui) {
        self.ed.release();
        self.find.mouse.release();
        self.with.mouse.release();
    }

    fn key(&mut self, ui: &mut Ui, key: Key) {
        if self.ask.is_some() {
            match key {
                Key::Enter => self.press(ui, ASK_SAVE),
                Key::Escape => self.ask = None,
                _ => {}
            }
            return;
        }
        if ui.mods.ctrl && !ui.mods.altgr {
            match key {
                Key::Char('s') => {
                    self.save();
                    return;
                }
                Key::Char('S') => return self.choose(true),
                Key::Char('o') => return self.choose(false),
                Key::Char('n') => return self.leave(ui, Then::New),
                Key::Char('f' | 'h') => return self.open_find(ui, true),
                Key::Char('+' | '=') => return self.press(ui, BIG),
                Key::Char('-') => return self.press(ui, SMALL),
                Key::Char('0') => {
                    self.ed.size = 14.0;
                    return self.ed.relayout();
                }
                _ => {}
            }
        }
        match (key, &self.focus) {
            (Key::Escape, _) if self.finding => self.open_find(ui, false),
            (Key::F(3), _) => self.search(ui.mods.shift),
            (Key::Tab, Focus::Find) => self.focus = Focus::With,
            (Key::Tab, Focus::With) => self.focus = Focus::Find,
            (Key::Enter, Focus::Find) => self.search(ui.mods.shift),
            (Key::Enter, Focus::With) => self.press(ui, REPLACE),
            (_, Focus::Find) => {
                if self.find.key(ui, key) {
                    let a = self.ed.caret.range().0;
                    (self.ed.caret.pos, self.ed.caret.anchor) = (a, a);
                    self.search(false);
                }
            }
            (_, Focus::With) => _ = self.with.key(ui, key),
            (_, Focus::Text) => {
                if self.ed.key(ui, key) {
                    (self.changed, self.status) = (true, None);
                }
            }
        }
    }

    fn paste(&mut self, _: &mut Ui, t: &str) {
        match self.focus {
            Focus::Text => {
                self.ed.insert(t);
                self.changed = true;
            }
            Focus::Find => {
                self.find.paste(t);
                self.search(false);
            }
            Focus::With => self.with.paste(t),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn laden_und_sichern() {
        let d = std::env::temp_dir().join(format!("lucent-text-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("a b.txt");
        std::fs::write(&p, "eins\r\nzwei\r\n").unwrap();
        let mut t = Text::new(Some(p.clone()));
        assert_eq!(t.ed.text, "eins\nzwei\n");
        t.ed.insert("x");
        t.changed = true;
        let mut ui = Ui::new("");
        assert!(!t.close(&mut ui) && t.ask.is_some() && !ui.quit, "erst fragen");
        t.press(&mut ui, ASK_SAVE);
        assert!(ui.quit);
        assert_eq!(std::fs::read(&p).unwrap(), b"xeins\r\nzwei\r\n", "Zeilenenden bleiben");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "keine Reste");
        // Von außen geändert: nicht stillschweigend überschreiben
        std::fs::write(&p, "fremd").unwrap();
        t.seen = Some(std::time::UNIX_EPOCH);
        assert!(!t.save());
        assert_eq!(std::fs::read(&p).unwrap(), b"fremd");
        assert!(t.save(), "beim zweiten Mal schon");
        let _ = std::fs::remove_dir_all(&d);
        assert!(decode(b"\x00\x01").is_err());
        assert_eq!(decode(b"M\xFCller").unwrap().0, "Müller");
        assert_eq!(from_uri("file:///a%20b/%C3%A4.txt"), Some(PathBuf::from("/a b/ä.txt")));
    }
}
