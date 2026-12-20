//! Bewegte Leisten: Kommt ein Symbol dazu oder fällt eins weg, gleiten die anderen an ihren
//! neuen Platz, das neue wächst heraus und das alte schrumpft weg. Die Rechnung, wo alles
//! hingehört, bleibt davon unberührt – hier wird nur die Abweichung davon gefedert.

use lucent_ui::anim::{self, Anim};
use lucent_ui::canvas::Rect;

/// Was beim Verschwinden noch zu zeichnen ist
#[derive(Clone)]
pub enum Ghost {
    App(super::App),
    /// Text, fett, Schriftgröße
    Text(String, bool, f32),
    None,
}

struct Entry {
    key: String,
    rect: Rect,
    off: Anim,
    show: Anim,
    gone: bool,
    ghost: Ghost,
}

#[derive(Default)]
pub struct Slide {
    list: Vec<Entry>,
    /// Maße, bei deren Änderung nichts gleiten soll (Bildschirm, Maßstab)
    scale: (i32, i32),
}

pub struct Item {
    pub key: String,
    pub rect: Rect,
    pub ghost: Ghost,
}

/// Ganz kleine Verschiebungen (die Uhr springt um eine Minute) lohnen keine Bewegung
const MIN: i32 = 6;

impl Slide {
    /// Neue Anordnung übernehmen. `ms` = 0: ohne Bewegung. Antwort: hat sich etwas geändert?
    pub fn sync(&mut self, items: Vec<Item>, scale: (i32, i32), now: u64, ms: u64) -> bool {
        self.list.retain(|e| !e.gone || e.show.running(now));
        let fresh = self.list.is_empty() || self.scale != scale || ms == 0;
        self.scale = scale;
        if fresh {
            self.list = items.into_iter().map(|i| Entry { key: i.key, rect: i.rect, off: Anim::fixed(0.0), show: Anim::fixed(1.0), gone: false, ghost: i.ghost }).collect();
            return false;
        }
        let mut changed = false;
        for e in self.list.iter_mut().filter(|e| !e.gone) {
            if !items.iter().any(|i| i.key == e.key) {
                e.gone = true;
                e.show.go(0.0, now, ms * 2 / 3, anim::EXIT);
                changed = true;
            }
        }
        for i in items {
            match self.list.iter_mut().find(|e| e.key == i.key) {
                Some(e) => {
                    let d = e.rect.x - i.rect.x;
                    if d != 0 {
                        if d.abs() >= MIN || e.off.running(now) {
                            e.off = Anim::new(e.off.value(now) + d as f32, 0.0, e.off.velocity(now), now, ms, anim::PIXEL);
                        }
                        changed = true;
                    }
                    if std::mem::take(&mut e.gone) {
                        e.show.go(1.0, now, ms, anim::SPRING);
                        changed = true;
                    }
                    e.rect = i.rect;
                    e.ghost = i.ghost;
                }
                None => {
                    self.list.push(Entry { key: i.key, rect: i.rect, off: Anim::fixed(0.0), show: Anim::new(0.0, 1.0, 0.0, now, ms, anim::SPRING), gone: false, ghost: i.ghost });
                    changed = true;
                }
            }
        }
        changed
    }

    /// (Versatz, Größe 0..1) für ein Symbol
    pub fn get(&self, key: &str, now: u64) -> (i32, f32) {
        self.list.iter().find(|e| e.key == key && !e.gone).map_or((0, 1.0), |e| (e.off.value(now).round() as i32, e.show.value(now).max(0.0)))
    }

    /// Verschwindende Symbole: (Platz, Größe 0..1, was)
    pub fn ghosts(&self, now: u64) -> Vec<(Rect, f32, Ghost)> {
        self.list.iter().filter(|e| e.gone).map(|e| (e.rect.translate(e.off.value(now).round() as i32, 0), e.show.value(now).clamp(0.0, 1.0), e.ghost.clone())).filter(|e| e.1 > 0.01).collect()
    }

    pub fn running(&self, now: u64) -> bool {
        self.list.iter().any(|e| e.off.running(now) || e.show.running(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(v: &[(&str, i32)]) -> Vec<Item> {
        v.iter().map(|(k, x)| Item { key: k.to_string(), rect: Rect::new(*x, 0, 50, 50), ghost: Ghost::None }).collect()
    }

    #[test]
    fn gleitet_waechst_und_schrumpft() {
        let mut s = Slide::default();
        assert!(!s.sync(items(&[("a", 100), ("b", 150)]), (1, 1), 0, 400), "zu Beginn steht alles still");
        assert!(s.sync(items(&[("a", 75), ("b", 125), ("c", 175)]), (1, 1), 10, 400));
        assert_eq!(s.get("a", 10), (25, 1.0));
        assert_eq!(s.get("c", 10).1, 0.0);
        assert!(s.running(100) && !s.running(5000));
        assert_eq!((s.get("a", 5000), s.get("c", 5000)), ((0, 1.0), (0, 1.0)));
        s.sync(items(&[("a", 100), ("c", 150)]), (1, 1), 5000, 400);
        assert_eq!(s.ghosts(5010).len(), 1);
        s.sync(items(&[("a", 100), ("c", 150)]), (1, 1), 9000, 400);
        assert!(s.ghosts(9000).is_empty());
        // Andere Größe oder Animationen aus: sofort
        s.sync(items(&[("a", 300)]), (2, 1), 9100, 400);
        assert!(!s.running(9100));
    }
}
