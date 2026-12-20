//! Notizen: jede Notiz ist eine Markdown-Datei in ~/Dokumente/Notizen und sichert sich selbst.

use crate::editor::Editor;
use crate::kit::*;
use lucent_ui::canvas::Canvas;
use lucent_ui::icons::Icon;
use lucent_ui::keymap::Key;
use lucent_ui::time::{ticks, DateTime, Zone};
use std::path::PathBuf;

const EDIT: u32 = 1;
const NEW: u32 = 2;
const SEARCH: u32 = 3;
const DELETE: u32 = 4;
const LIST: u32 = 5;
const MARK: u32 = 900;
const PAGE: u32 = 901;
const ROW: u32 = 1000;
const SIDE: f32 = 250.0;
const ROW_H: f32 = 62.0;

struct Note {
    path: PathBuf,
    text: String,
    time: i64,
}

impl Note {
    fn lines(&self) -> (String, String) {
        let mut l = self.text.lines().map(|l| l.trim_start_matches(['#', '-', '*', '>', ' ']).trim()).filter(|l| !l.is_empty());
        (l.next().unwrap_or("Neue Notiz").chars().take(80).collect(), l.next().unwrap_or("").chars().take(120).collect())
    }
}

pub struct Notes {
    dir: PathBuf,
    notes: Vec<Note>,
    open: Option<PathBuf>,
    /// Zuletzt gezeichnete Notiz
    shown: Option<PathBuf>,
    ed: Editor,
    search: Field,
    typing_search: bool,
    /// Ungesicherte Änderung, zuletzt getippt (ms)
    changed: Option<u64>,
    error: Option<String>,
    zone: Zone,
}

impl Notes {
    pub fn new(dir: PathBuf) -> Notes {
        let mut ed = Editor::new(EDIT);
        ed.markdown = true;
        ed.size = 15.0;
        let mut n = Notes { dir, notes: Vec::new(), open: None, shown: None, ed, search: Field::default(), typing_search: false, changed: None, error: None, zone: Zone::load() };
        n.reload();
        n.show(n.notes.first().map(|x| x.path.clone()));
        n
    }

    fn reload(&mut self) {
        let mut v = Vec::new();
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let path = e.path();
            let hidden = e.file_name().to_string_lossy().starts_with('.');
            if hidden || !path.extension().is_some_and(|x| x == "md" || x == "txt") {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&path) {
                let time = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
                v.push(Note { path, text, time });
            }
        }
        v.sort_by(|a, b| b.time.cmp(&a.time).then(a.path.cmp(&b.path)));
        self.notes = v;
    }

    fn show(&mut self, p: Option<PathBuf>) {
        self.save();
        let t = p.as_ref().and_then(|p| self.notes.iter().find(|n| n.path == *p)).map(|n| n.text.clone()).unwrap_or_default();
        self.ed.set(t);
        self.open = p;
    }

    fn save(&mut self) {
        if self.changed.take().is_none() {
            return;
        }
        let Some(p) = self.open.clone() else { return };
        let r = std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string()).and_then(|_| write_file(&p, self.ed.text.as_bytes()));
        if let Err(e) = r {
            // Beim nächsten Tippen oder Schließen noch einmal versuchen
            self.changed = Some(ticks());
            self.error = Some(e);
            return;
        }
        self.error = None;
        if let Some(i) = self.notes.iter().position(|n| n.path == p) {
            let mut n = self.notes.remove(i);
            (n.text, n.time) = (self.ed.text.clone(), now_unix());
            self.notes.insert(0, n);
        }
    }

    fn create(&mut self) {
        self.save();
        // Leere neue Notiz weiterverwenden
        if let Some(p) = self.notes.iter().find(|n| n.text.trim().is_empty()).map(|n| n.path.clone()) {
            return self.show(Some(p));
        }
        let t = now_unix();
        let d = DateTime::from_unix(t + self.zone.offset_at(t) as i64);
        let base = format!("Notiz {:04}-{:02}-{:02} {:02}.{:02}.{:02}", d.year, d.month, d.day, d.hour, d.minute, d.second);
        let path = (1..).map(|i| self.dir.join(if i == 1 { format!("{base}.md") } else { format!("{base} ({i}).md") })).find(|p| !p.exists()).unwrap();
        self.notes.insert(0, Note { path: path.clone(), text: String::new(), time: t });
        self.search.set("");
        self.show(Some(path));
    }

    /// In den Papierkorb, von dort lässt sie sich zurückholen
    fn delete(&mut self) {
        let Some(p) = self.open.take() else { return };
        self.changed = None;
        if p.exists() {
            if let Err(e) = trash(&p) {
                self.open = Some(p);
                self.error = Some(e);
                return;
            }
        }
        let i = self.notes.iter().position(|n| n.path == p).unwrap_or(0);
        self.notes.retain(|n| n.path != p);
        self.show(self.notes.get(i.min(self.notes.len().saturating_sub(1))).map(|n| n.path.clone()));
    }

    fn visible(&self) -> Vec<usize> {
        let q = self.search.text.to_lowercase();
        (0..self.notes.len()).filter(|&i| q.is_empty() || self.notes[i].text.to_lowercase().contains(&q)).collect()
    }
}

/// Papierkorb wie im Dateimanager (freedesktop.org)
pub fn trash(p: &std::path::Path) -> Result<(), String> {
    let base = home().join(".local/share/Trash");
    let (files, info) = (base.join("files"), base.join("info"));
    std::fs::create_dir_all(&files).and_then(|_| std::fs::create_dir_all(&info)).map_err(|e| e.to_string())?;
    let name = p.file_name().ok_or("kein Name")?.to_string_lossy().into_owned();
    let name = (1..).map(|i| if i == 1 { name.clone() } else { format!("{i} {name}") }).find(|n| !files.join(n).exists()).unwrap();
    let d = DateTime::from_unix(now_unix());
    let text = format!("[Trash Info]\nPath={}\nDeletionDate={:04}-{:02}-{:02}T{:02}:{:02}:{:02}\n", p.display(), d.year, d.month, d.day, d.hour, d.minute, d.second);
    std::fs::write(info.join(format!("{name}.trashinfo")), text).map_err(|e| e.to_string())?;
    std::fs::rename(p, files.join(name)).map_err(|e| e.to_string())
}

impl App for Notes {
    fn title(&self) -> String {
        "Notizen".into()
    }

    fn timeout(&self) -> i32 {
        if self.changed.is_some() { 250 } else { -1 }
    }

    fn tick(&mut self, ui: &mut Ui) {
        if self.changed.is_some_and(|t| ticks() > t + 700) {
            self.save();
            ui.dirty = true;
        }
    }

    fn close(&mut self, _: &mut Ui) -> bool {
        self.save();
        self.changed.is_none()
    }

    fn draw(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        let (w, h) = (ui.w, ui.h);
        let pal = ui.pal.clone();
        self.search.draw(ui, cv, rect(12.0, 10.0, SIDE - 62.0, 30.0), "Suchen", Some(Icon::Search), SEARCH, self.typing_search);
        ui.tool(cv, SIDE - 42.0, 10.0, Icon::Plus, NEW, false);
        ui.fill(cv, rect(SIDE, 0.0, 1.0, h), pal.line);
        let list = rect(0.0, 50.0, SIDE, h - 50.0);
        let show = self.visible();
        let content = show.len() as f32 * ROW_H + 12.0;
        let off = ui.scroller(LIST, list, content);
        ui.clip(cv, list);
        if let Some(i) = show.iter().position(|&i| Some(&self.notes[i].path) == self.open.as_ref()) {
            let y = ui.glide(MARK, i as f32) * ROW_H;
            ui.round(cv, rect(8.0, 50.0 - off + y, SIDE - 16.0, ROW_H - 4.0), 10.0, pal.accent.with_alpha(0.85));
        }
        let now = now_unix();
        let day = |t: i64| (t + self.zone.offset_at(t) as i64).div_euclid(86400);
        for (n, &i) in show.iter().enumerate() {
            let at = n as f32 * ROW_H;
            if (at - off) > h || at - off < -2.0 * ROW_H {
                continue;
            }
            // Neue und gelöschte Notizen: die anderen rücken weich nach
            let y = 50.0 - off + ui.place(&self.notes[i].path.to_string_lossy(), at);
            let r = rect(8.0, y, SIDE - 16.0, ROW_H - 4.0);
            if !r.overlaps(&list) {
                continue;
            }
            let on = Some(&self.notes[i].path) == self.open.as_ref();
            let g = ui.glow(ROW + i as u32);
            if !on {
                ui.round(cv, r, 10.0, pal.fg.with_alpha(0.08 * g));
            }
            let (a, b) = if on && self.changed.is_some() { Note { path: PathBuf::new(), text: self.ed.text.clone(), time: 0 }.lines() } else { self.notes[i].lines() };
            let d = DateTime::from_unix(self.notes[i].time + self.zone.offset_at(self.notes[i].time) as i64);
            let when = match day(now) - day(self.notes[i].time) {
                0 => d.time_hm(),
                1 => "Gestern".into(),
                _ => format!("{}.{}.{:02}", d.day, d.month, d.year % 100),
            };
            let (c, dim) = if on { (lucent_ui::Color::WHITE, lucent_ui::Color::WHITE.with_alpha(0.8)) } else { (pal.text, pal.text_dim) };
            ui.label(cv, F::Bold, rect(20.0, y + 8.0, SIDE - 40.0, 20.0), &a, 13.5, c, 0);
            let ww = ui.width(F::Ui, &when, 12.0);
            ui.label(cv, F::Ui, rect(20.0, y + 30.0, ww + 2.0, 18.0), &when, 12.0, dim, 0);
            ui.label(cv, F::Ui, rect(28.0 + ww, y + 30.0, SIDE - 50.0 - ww, 18.0), &b, 12.0, dim, 0);
            ui.hit(r.intersect(&list), ROW + i as u32);
        }
        cv.reset_clip();
        ui.scrollbar(cv, list, off, content);
        if show.is_empty() {
            ui.label(cv, F::Ui, rect(12.0, 80.0, SIDE - 24.0, 24.0), if self.notes.is_empty() { "Noch keine Notizen" } else { "Nichts gefunden" }, 13.0, pal.text_dim, 1);
        }

        if self.shown != self.open {
            if self.shown.is_some() {
                ui.kick(PAGE, 1.0);
            }
            self.shown = self.open.clone();
        }
        let (dy, arrival) = ui.arrive(cv, PAGE, rect(SIDE + 1.0, 0.0, w - SIDE - 1.0, h), 16.0);
        if self.open.is_some() {
            let status = match &self.error {
                Some(e) => e.clone(),
                None if self.changed.is_some() => "Wird gesichert …".into(),
                None => "Gesichert".into(),
            };
            ui.label(cv, F::Ui, rect(SIDE + 20.0, 10.0, w - SIDE - 80.0, 30.0), &status, 12.0, if self.error.is_some() { RED } else { pal.text_dim }, 0);
            ui.tool(cv, w - 42.0, 10.0, Icon::Trash, DELETE, false);
            self.ed.draw(ui, cv, rect(SIDE + 6.0, 46.0 + dy, w - SIDE - 6.0, h - 46.0), !self.typing_search, "Erste Zeile wird der Titel");
        } else {
            let r = rect(SIDE, h / 2.0 - 50.0, w - SIDE, 30.0);
            ui.label(cv, F::Ui, r, "Schreib deine erste Notiz", 15.0, pal.text_dim, 1);
            ui.button(cv, rect(SIDE + (w - SIDE) / 2.0 - 65.0, h / 2.0 - 10.0, 130.0, 34.0), "Neue Notiz", NEW, true);
        }
        arrival.settle(cv);
    }

    fn press(&mut self, ui: &mut Ui, id: u32) {
        self.typing_search = id == SEARCH;
        match id {
            EDIT => self.ed.press(ui),
            NEW => self.create(),
            SEARCH => self.search.press(ui),
            DELETE => self.delete(),
            _ if id >= ROW => {
                let p = self.notes.get((id - ROW) as usize).map(|n| n.path.clone());
                if p != self.open {
                    self.show(p);
                }
            }
            _ => {}
        }
    }

    fn drag(&mut self, ui: &mut Ui) {
        if self.typing_search {
            self.search.drag(ui);
        } else {
            self.ed.drag(ui);
        }
    }

    fn release(&mut self, _: &mut Ui) {
        self.ed.release();
        self.search.mouse.release();
    }

    fn key(&mut self, ui: &mut Ui, key: Key) {
        if ui.mods.ctrl && !ui.mods.altgr {
            match key {
                Key::Char('n') => return self.create(),
                Key::Char('s') => return self.save(),
                Key::Char('f') => {
                    self.typing_search = true;
                    return self.search.caret.select_all(&self.search.text);
                }
                _ => {}
            }
        }
        if self.typing_search {
            if matches!(key, Key::Escape | Key::Enter | Key::Tab) {
                if key == Key::Escape {
                    self.search.set("");
                }
                self.typing_search = false;
                return;
            }
            if self.search.key(ui, key) {
                if let Some(&i) = self.visible().first() {
                    self.show(Some(self.notes[i].path.clone()));
                }
            }
        } else {
            if self.open.is_none() && matches!(key, Key::Char(_)) {
                self.create();
            }
            if self.open.is_some() && self.ed.key(ui, key) {
                self.changed = Some(ticks());
            }
        }
    }

    fn paste(&mut self, _: &mut Ui, t: &str) {
        if self.typing_search {
            self.search.paste(t);
        } else if self.open.is_some() {
            self.ed.insert(t);
            self.changed = Some(ticks());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anlegen_sichern_suchen() {
        let d = std::env::temp_dir().join(format!("lucent-notizen-{}", std::process::id()));
        let mut ui = Ui::new("");
        let mut n = Notes::new(d.clone());
        assert!(n.open.is_none());
        n.key(&mut ui, Key::Char('E'));
        n.paste(&mut ui, "inkauf\n- Milch");
        assert!(n.close(&mut ui));
        n.create();
        n.paste(&mut ui, "# Ideen\nMission Control");
        n.save();
        let m = Notes::new(d.clone());
        assert_eq!(m.notes.len(), 2);
        let mut titles: Vec<_> = m.notes.iter().map(|n| n.lines()).collect();
        titles.sort();
        assert_eq!(titles, [("Einkauf".into(), "Milch".into()), ("Ideen".into(), "Mission Control".to_string())]);
        n.search.set("milch");
        assert_eq!(n.visible().len(), 1);
        // Wechsel sichert die offene Notiz
        n.search.set("");
        n.paste(&mut ui, " neu");
        n.show(Some(n.notes[1].path.clone()));
        assert!(std::fs::read_to_string(&n.notes[0].path).unwrap().contains(" neu"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
