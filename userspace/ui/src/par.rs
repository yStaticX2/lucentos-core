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
}
