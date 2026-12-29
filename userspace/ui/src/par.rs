//! Zeilenarbeit auf mehrere Kerne verteilen. Nur die Oberfläche schaltet das ein (`enable`);
//! überall sonst läuft alles wie gewohnt im selben Faden.

use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering::*};
use std::sync::{Condvar, Mutex, OnceLock};

/// Darunter lohnt das Wecken der Helfer nicht (Bildpunkte)
const SMALL: usize = 60_000;

/// Eine laufende Aufgabe; liegt auf dem Stapel von `run`
struct Task {
    work: *const (dyn Fn(usize) + Sync),
    parts: usize,
    next: AtomicUsize,
    /// Helfer, die gerade auf diese Aufgabe schauen
    inside: AtomicUsize,
}

impl Task {
    fn help(&self) {
        loop {
            let i = self.next.fetch_add(1, Relaxed);
            if i >= self.parts {
                return;
            }
            // Sicher: `run` kehrt erst zurück, wenn niemand mehr `inside` ist
            unsafe { (*self.work)(i) };
        }
    }
}

#[derive(Clone, Copy)]
struct Ptr(*const Task);
unsafe impl Send for Ptr {}

struct Pool {
    helpers: usize,
    /// Nummer der Aufgabe und die Aufgabe selbst
    now: Mutex<(u64, Option<Ptr>)>,
    wake: Condvar,
}

static POOL: OnceLock<Pool> = OnceLock::new();

thread_local!(static ALONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// Dieser Faden rechnet nebenbei und lässt die Helfer dem Bild
pub fn stay_alone() {
    ALONE.set(true);
}

/// Helferfäden starten (einmal je Programm). Auf PCs mit wenigen Kernen entsprechend weniger.
pub fn enable(helpers: usize) {
    let free = std::thread::available_parallelism().map_or(1, |n| n.get()) / 2;
    let helpers = helpers.min(free.saturating_sub(1));
    if helpers == 0 || POOL.set(Pool { helpers, now: Mutex::new((0, None)), wake: Condvar::new() }).is_err() {
        return;
    }
    for _ in 0..helpers {
        std::thread::spawn(|| {
            let p = POOL.get().unwrap();
            let mut seen = 0;
            loop {
                let task = {
                    let mut g = p.wake.wait_while(p.now.lock().unwrap(), |n| n.0 == seen || n.1.is_none()).unwrap();
                    seen = g.0;
                    let t = g.1.as_mut().unwrap().0;
                    // Noch unter der Sperre: Ab hier wartet `run` auf uns
                    unsafe { (*t).inside.fetch_add(1, AcqRel) };
                    t
                };
                let task = unsafe { &*task };
                let _out = Leave(&task.inside);
                task.help();
            }
        });
    }
}

/// Meldet einen Helfer auch dann ab, wenn die Arbeit abbricht
struct Leave<'a>(&'a AtomicUsize);
impl Drop for Leave<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Release);
    }
}

/// Nimmt die Aufgabe wieder vom Brett und wartet auf die Helfer, die noch daran sitzen
struct Finish<'a>(&'a Pool, &'a Task);
impl Drop for Finish<'_> {
    fn drop(&mut self) {
        self.1.next.store(self.1.parts, Relaxed);
        self.0.now.lock().unwrap().1 = None;
        let mut n = 0;
        while self.1.inside.load(Acquire) > 0 {
            n += 1;
            // Ein Helfer wurde mitten in der Arbeit unterbrochen: Kern abgeben
            if n > 2000 { std::thread::yield_now() } else { std::hint::spin_loop() }
        }
    }
}

/// `work(0..parts)` verteilt ausführen; kehrt zurück, wenn alles fertig ist
fn run(p: &Pool, parts: usize, work: &(dyn Fn(usize) + Sync)) {
    // Nur die Lebensdauer wird verlängert; `Finish` sorgt dafür, dass sie reicht
    let work = unsafe { std::mem::transmute::<*const (dyn Fn(usize) + Sync + '_), *const (dyn Fn(usize) + Sync + 'static)>(work) };
    let task = Task { work, parts, next: AtomicUsize::new(0), inside: AtomicUsize::new(0) };
    {
        let mut g = p.now.lock().unwrap();
        // Zeichnet schon ein anderer Faden mit den Helfern? Dann allein weiter
        if g.1.is_some() {
            drop(g);
            return task.help();
        }
        *g = (g.0 + 1, Some(Ptr(&task)));
    }
    let _end = Finish(p, &task);
    p.wake.notify_all();
    task.help();
}

/// Die Zeilen `ys` eines Bildes (`stride` Punkte je Zeile) in Streifen bearbeiten.
/// `work` bekommt die Zeilennummern und die Punkte ab der ersten davon. `cost`: Punkte je Zeile.
pub fn bands<T: Send>(px: &mut [T], stride: usize, ys: Range<i32>, cost: usize, work: impl Fn(Range<i32>, &mut [T]) + Sync) {
    if ys.is_empty() {
        return;
    }
    let n = (ys.end - ys.start) as usize;
    let first = ys.start as usize * stride;
    let last = (ys.end as usize * stride).min(px.len());
    let px = &mut px[first..last];
    let Some(p) = POOL.get().filter(|_| n * cost >= SMALL && n >= 8 && !ALONE.get()) else { return work(ys, px) };
    // Mehr Streifen als Fäden: Wird einer aufgehalten, übernehmen die anderen
    let rows = n.div_ceil((p.helpers + 1) * 3);
    let jobs: Vec<Mutex<Option<(Range<i32>, &mut [T])>>> = px
        .chunks_mut(rows * stride)
        .enumerate()
        .map(|(i, c)| {
            let a = ys.start + (i * rows) as i32;
            Mutex::new(Some((a..(a + rows as i32).min(ys.end), c)))
        })
        .collect();
    run(p, jobs.len(), &|i| {
        let job = jobs[i].lock().unwrap().take();
        if let Some((ys, px)) = job {
            work(ys, px);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jede_zeile_genau_einmal() {
        enable(3);
        for round in 0..300 {
            let (w, h) = (500 + round, 400);
            let mut px = vec![0u32; w * h];
            bands(&mut px, w, 3..h as i32 - 5, w, |ys, px| {
                for (y, row) in ys.zip(px.chunks_mut(w)) {
                    row.iter_mut().for_each(|p| *p += y as u32);
                }
            });
            for (y, row) in px.chunks(w).enumerate() {
                let want = if (3..h - 5).contains(&y) { y as u32 } else { 0 };
                assert!(row.iter().all(|p| *p == want), "Zeile {y}");
            }
        }
        // Von mehreren Fäden gleichzeitig
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    for _ in 0..200 {
                        let mut px = vec![1u32; 300 * 300];
                        bands(&mut px, 300, 0..300, 300, |_, px| px.iter_mut().for_each(|p| *p += 1));
                        assert!(px.iter().all(|p| *p == 2));
                    }
                });
            }
        });
    }

    /// Mit Helfern muss auf den Punkt genau dasselbe Bild entstehen wie ohne
    #[test]
    fn gleiches_bild_mit_und_ohne_helfer() {
        use crate::canvas::{Color, Image, Paint, Rect};
        let draw = || {
            let mut photo = Image::new(900, 700);
            for (i, p) in photo.px.iter_mut().enumerate() {
                let x = (i as u32).wrapping_mul(2654435761);
                let a = x >> 24;
                *p = a << 24 | (x >> 16 & 255) * a / 255 << 16 | (x >> 8 & 255) * a / 255 << 8 | (x & 255) * a / 255;
            }
            let mut out = Image::new(1280, 800);
            let mut cv = out.canvas();
            cv.fill_rrect(Rect::new(0, 0, 1280, 800), 0.0, &Paint::VGradient(vec![(0.0, Color::rgb(200, 40, 90)), (1.0, Color::rgb(20, 90, 240))]), false);
            cv.draw_image_scaled(&photo, Rect::new(-40, 30, 1100, 730), 0.7);
            cv.draw_image_stretch_fast(&photo, Rect::new(300, 100, 960, 600), false);
            cv.draw_image_stretch_fast(&photo, Rect::new(20, 500, 700, 280), true);
            cv.draw_image(&photo, 350, 60, 0.5);
            for dark in ["true", "false"] {
                let mut set = crate::settings::Settings::default();
                set.set("appearance.dark", dark);
                let pal = crate::theme::Palette::from_settings(&set);
                crate::glass::blur_behind(&mut cv, Rect::new(33, 41, 1000, 620), 20.0, &pal);
                crate::glass::panel(&mut cv, Rect::new(200, 90, 900, 640), 24.0, &pal, true);
            }
            cv.fill_rrect(Rect::new(100, 100, 1000, 600), 30.0, &Paint::Solid(Color::rgb(9, 9, 9).with_alpha(0.4)), true);
            cv.copy_image(&crate::wallpaper::cover(&photo, 640, 410), 610, 380);
            out
        };
        enable(3);
        let alone = std::thread::spawn(move || {
            stay_alone();
            draw()
        });
        let many = draw();
        assert!(alone.join().unwrap().px == many.px);
    }
}
