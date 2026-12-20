//! Aufgabenmanager: laufende Programme beenden, dazu Verlauf von Prozessor, Grafik, Speicher,
//! Netz und Laufwerken. Alles aus /proc und /sys.

use crate::kit::*;
use lucent_ui::canvas::{Canvas, Color, Rect};
use lucent_ui::icons::Icon;
use lucent_ui::keymap::Key;
use lucent_ui::time::ticks;
use std::collections::{HashMap, VecDeque};

const TABS: u32 = 1; // 1..2
const SEARCH: u32 = 4;
const END: u32 = 5;
const FORCE: u32 = 6;
const LIST: u32 = 7;
const SORT: u32 = 10; // 10..13
const STEP: u32 = 900;
const PAGE: u32 = 901;
const CORE: u32 = 910;
const ROW: u32 = 10_000;
const EVERY: u64 = 1500;
const KEEP: usize = 60;
const ROW_H: f32 = 30.0;

#[derive(Clone, Default, Debug)]
struct Proc {
    pid: i32,
    name: String,
    /// Startzeit: erkennt, ob die Nummer inzwischen einem anderen Programm gehört
    start: u64,
    ticks: u64,
    cpu: f32,
    mem: u64,
    mine: bool,
}

#[derive(Default)]
struct Graph {
    v: VecDeque<f32>,
}

impl Graph {
    fn push(&mut self, x: f32) {
        self.v.push_back(x);
        if self.v.len() > KEEP {
            self.v.pop_front();
        }
    }
    fn last(&self) -> f32 {
        self.v.back().copied().unwrap_or(0.0)
    }
}

#[derive(Default)]
pub struct Monitor {
    tab: usize,
    /// Zuletzt gezeichneter Reiter
    shown: usize,
    at: u64,
    /// (beschäftigt, gesamt) je Kern, zuerst alle zusammen
    cpu_old: Vec<(u64, u64)>,
    cores: Vec<f32>,
    cpu: Graph,
    gpu: Graph,
    mem: Graph,
    down: Graph,
    up: Graph,
    read: Graph,
    write: Graph,
    io_old: [u64; 4],
    mem_used: u64,
    mem_total: u64,
    vram: Option<(u64, u64)>,
    gpu_dir: Option<String>,
    cpu_temp: Option<f32>,
    gpu_temp: Option<f32>,
    cpu_name: String,
    procs: Vec<Proc>,
    sort: usize,
    selected: Option<(i32, u64)>,
    search: Field,
    typing: bool,
    status: Option<(String, bool)>,
    frozen: bool,
}

fn read(p: &str) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

fn num(p: &str) -> Option<u64> {
    read(p).trim().parse().ok()
}

fn size(b: u64) -> String {
    let (mut v, mut u) = (b as f64, 0);
    while v >= 1000.0 && u < 4 {
        v /= 1024.0;
        u += 1;
    }
    format!("{v:.*} {}", if u < 2 || v >= 100.0 { 0 } else { 1 }, ["B", "KB", "MB", "GB", "TB"][u]).replace('.', ",")
}

/// (Name, Startzeit, Rechenzeit, Seiten im Speicher, Elternprozess) aus /proc/<pid>/stat
fn parse_stat(t: &str) -> Option<(String, u64, u64, u64, i32)> {
    let (a, b) = (t.find('(')?, t.rfind(')')?);
    let f: Vec<&str> = t.get(b + 2..)?.split_whitespace().collect();
    let n = |i: usize| f.get(i).and_then(|s| s.parse::<u64>().ok());
    Some((t[a + 1..b].to_string(), n(19)?, n(11)? + n(12)?, n(21)?, f.get(1)?.parse().ok()?))
}

/// Lesbarer Name: der Programmname aus der Befehlszeile, wenn der kurze abgeschnitten ist
fn full_name(comm: &str, cmdline: &[u8]) -> String {
    let first = String::from_utf8_lossy(cmdline.split(|b| *b == 0).next().unwrap_or(b"")).into_owned();
    let base = first.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    if base.to_lowercase().ends_with(".exe") || base.starts_with(comm) && !base.is_empty() { base } else { comm.to_string() }
}

/// Temperatur eines Sensors mit einem dieser Namen
fn temp(dir: &str, names: &[&str]) -> Option<f32> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path().display().to_string();
        if names.contains(&read(&format!("{p}/name")).trim()) {
            return num(&format!("{p}/temp1_input")).map(|t| t as f32 / 1000.0);
        }
    }
    None
}

impl Monitor {
    pub fn new() -> Monitor {
        let mut m = Monitor { sort: 1, ..Default::default() };
        m.cpu_name = read("/proc/cpuinfo").lines().find_map(|l| l.strip_prefix("model name")?.split_once(": ").map(|x| x.1.trim().to_string())).unwrap_or("Prozessor".into());
        // Grafikkarte mit dem meisten Speicher (nicht die im Prozessor)
        m.gpu_dir = (0..8).map(|i| format!("/sys/class/drm/card{i}/device")).filter(|d| num(&format!("{d}/gpu_busy_percent")).is_some()).max_by_key(|d| num(&format!("{d}/mem_info_vram_total")).unwrap_or(0));
        m.sample();
        m
    }

    pub fn demo(list: bool) -> Monitor {
        let mut m = Monitor { sort: 1, frozen: true, tab: list as usize, shown: list as usize, ..Default::default() };
        let wave = |g: &mut Graph, a: f32, b: f32, f: f32| (0..KEEP).for_each(|i| g.push((a + b * ((i as f32 * f).sin() + (i as f32 * f * 2.7).sin() * 0.4)).max(0.0)));
        wave(&mut m.cpu, 0.32, 0.12, 0.3);
        wave(&mut m.gpu, 0.68, 0.16, 0.21);
        wave(&mut m.mem, 0.41, 0.03, 0.1);
        wave(&mut m.down, 3.1e6, 2.0e6, 0.4);
        wave(&mut m.up, 2.0e5, 1.0e5, 0.5);
        wave(&mut m.read, 8.0e6, 7.0e6, 0.6);
        wave(&mut m.write, 2.0e6, 1.0e6, 0.35);
        m.cores = (0..16).map(|i| 0.2 + 0.6 * ((i * 7 % 16) as f32 / 16.0)).collect();
        (m.mem_used, m.mem_total, m.vram, m.cpu_temp, m.gpu_temp) = (13 << 30, 32 << 30, Some((7 << 30, 16 << 30)), Some(61.0), Some(58.0));
        m.cpu_name = "AMD Ryzen 7 7800X3D 8-Core Processor".into();
        for (i, (n, c, me, mine)) in [("RocketLeague.exe", 0.184, 3400, true), ("steamwebhelper", 0.021, 610, true), ("Discord", 0.034, 780, true), ("lucent-shell", 0.012, 140, true), ("firefox", 0.046, 1250, true), ("lucent-init", 0.0, 9, false), ("lucent-apps", 0.004, 31, true), ("wineserver", 0.016, 22, true)].into_iter().enumerate() {
            m.procs.push(Proc { pid: 800 + i as i32 * 37, name: n.into(), start: 1, ticks: 0, cpu: c, mem: me << 20, mine });
        }
        m.selected = Some((874, 1));
        m.order();
        m
    }

    fn sample(&mut self) {
        let now = ticks();
        let secs = ((now - self.at) as f32 / 1000.0).max(0.1);
        let first = self.cpu_old.is_empty();
        self.at = now;
        // Prozessor
        let stat = read("/proc/stat");
        let cpu: Vec<(u64, u64)> = stat
            .lines()
            .filter(|l| l.starts_with("cpu"))
            .map(|l| {
                let f: Vec<u64> = l.split_whitespace().skip(1).take(8).filter_map(|x| x.parse().ok()).collect();
                let all: u64 = f.iter().sum();
                (all - f.get(3).unwrap_or(&0) - f.get(4).unwrap_or(&0), all)
            })
            .collect();
        let use_of = |i: usize| match (cpu.get(i), self.cpu_old.get(i)) {
            (Some(a), Some(b)) if a.1 > b.1 => a.0.saturating_sub(b.0) as f32 / (a.1 - b.1) as f32,
            _ => 0.0,
        };
        let total = use_of(0);
        self.cores = (1..cpu.len()).map(use_of).collect();
        let span = cpu.first().zip(self.cpu_old.first()).map(|(a, b)| a.1.saturating_sub(b.1)).unwrap_or(0).max(1);
        self.cpu_old = cpu;
        // Speicher
        let mi = read("/proc/meminfo");
        let kb = |k: &str| mi.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(':')?.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0) << 10;
        self.mem_total = kb("MemTotal");
        self.mem_used = self.mem_total.saturating_sub(kb("MemAvailable"));
        // Grafik
        if let Some(d) = self.gpu_dir.clone() {
            self.gpu.push(num(&format!("{d}/gpu_busy_percent")).unwrap_or(0) as f32 / 100.0);
            self.vram = num(&format!("{d}/mem_info_vram_used")).zip(num(&format!("{d}/mem_info_vram_total")));
            self.gpu_temp = temp(&format!("{d}/hwmon"), &["amdgpu", "nouveau", "i915", "xe"]);
        }
        self.cpu_temp = temp("/sys/class/hwmon", &["k10temp", "coretemp", "zenpower"]);
        // Netz und Laufwerke: Zähler seit dem Start
        let mut io = [0u64; 4];
        for l in read("/proc/net/dev").lines() {
            if let Some((n, v)) = l.split_once(':') {
                let f: Vec<u64> = v.split_whitespace().filter_map(|x| x.parse().ok()).collect();
                if n.trim() != "lo" && f.len() > 8 {
                    io[0] += f[0];
                    io[1] += f[8];
                }
            }
        }
        for l in read("/proc/diskstats").lines() {
            let f: Vec<&str> = l.split_whitespace().collect();
            // Nur ganze Laufwerke, sonst zählten Partitionen doppelt
            if f.len() > 9 && (f[2].starts_with("sd") && f[2].len() == 3 || f[2].starts_with("nvme") && !f[2].contains('p') || f[2].starts_with("vd") && f[2].len() == 3) {
                io[2] += f[5].parse::<u64>().unwrap_or(0) * 512;
                io[3] += f[9].parse::<u64>().unwrap_or(0) * 512;
            }
        }
        if !first {
            self.cpu.push(total);
            self.mem.push(self.mem_used as f32 / self.mem_total.max(1) as f32);
            for (g, i) in [(&mut self.down, 0), (&mut self.up, 1), (&mut self.read, 2), (&mut self.write, 3)] {
                g.push(io[i].saturating_sub(self.io_old[i]) as f32 / secs);
            }
        }
        self.io_old = io;
        // Programme
        let uid = lsys::getuid();
        let old: HashMap<(i32, u64), u64> = self.procs.iter().map(|p| ((p.pid, p.start), p.ticks)).collect();
        self.procs = std::fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let pid: i32 = e.file_name().to_str()?.parse().ok()?;
                let (comm, start, t, pages, ppid) = parse_stat(&read(&format!("/proc/{pid}/stat")))?;
                if pid == 2 || ppid == 2 {
                    return None; // Teile des Kernels
                }
                let name = full_name(&comm, &std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default());
                let cpu = old.get(&(pid, start)).map(|o| t.saturating_sub(*o) as f32 / span as f32).unwrap_or(0.0);
                let mine = std::os::unix::fs::MetadataExt::uid(&e.metadata().ok()?) == uid;
                Some(Proc { pid, name, start, ticks: t, cpu, mem: pages * 4096, mine })
            })
            .collect();
        self.order();
    }

    fn order(&mut self) {
        let s = self.sort;
        self.procs.sort_by(|a, b| {
            match s {
                0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                1 => b.cpu.total_cmp(&a.cpu),
                2 => b.mem.cmp(&a.mem),
                _ => a.pid.cmp(&b.pid),
            }
            .then(b.mem.cmp(&a.mem))
            .then(a.pid.cmp(&b.pid))
        });
        if self.selected.is_some_and(|k| !self.procs.iter().any(|p| (p.pid, p.start) == k)) {
            self.selected = None;
        }
    }

    fn visible(&self) -> Vec<usize> {
        let q = self.search.text.to_lowercase();
        (0..self.procs.len()).filter(|&i| q.is_empty() || self.procs[i].name.to_lowercase().contains(&q)).collect()
    }

    fn end(&mut self, force: bool) {
        let Some(p) = self.selected.and_then(|k| self.procs.iter().find(|p| (p.pid, p.start) == k)) else { return };
        let same = parse_stat(&read(&format!("/proc/{}/stat", p.pid))).is_some_and(|s| s.1 == p.start);
        self.status = Some(if !same {
            (format!("{} läuft nicht mehr", p.name), true)
        } else if !p.mine || p.pid < 2 {
            (format!("{} gehört zum System und bleibt an", p.name), false)
        } else {
            match lsys::kill(p.pid, if force { 9 } else { 15 }) {
                Ok(_) if force => (format!("{} sofort beendet", p.name), true),
                Ok(_) => (format!("{} wird beendet. Reagiert es nicht, hilft „Sofort beenden“.", p.name), true),
                Err(_) => (format!("{} lässt sich nicht beenden", p.name), false),
            }
        });
    }

    /// Verlauf als Fläche mit heller Oberkante; `max` ist der obere Rand
    fn graph(&self, ui: &Ui, cv: &mut Canvas, r: Rect, g: &Graph, max: f32, c: Color, shift: f32) {
        let p = ui.px(r);
        let old = cv.clip();
        cv.set_clip(old.intersect(&p));
        let n = g.v.len();
        let per = p.w as f32 / (KEEP - 2) as f32;
        let line = (1.6 * ui.k).max(1.0);
        for x in 0..p.w {
            // Stelle im Verlauf, rechts das Neueste; `shift` schiebt neue Werte sanft herein
            let at = (n as f32 - 1.0) - ((p.w - x) as f32 / per) + (1.0 - shift);
            if n < 2 || at < 0.0 || at > (n - 1) as f32 {
                continue;
            }
            let (i, f) = (at as usize, at.fract());
            let v = g.v[i] + (g.v[(i + 1).min(n - 1)] - g.v[i]) * f;
            let h = (v / max.max(1e-6)).clamp(0.0, 1.0) * (p.h as f32 - 2.0 * line) + line;
            let top = p.bottom() as f32 - h;
            let y = top.floor() as i32;
            cv.fill_rect(Rect::new(p.x + x, y + 1, 1, p.bottom() - y - 1), c.with_alpha(0.20));
            let lh = line.ceil() as i32;
            cv.fill_rect(Rect::new(p.x + x, y, 1, 1), c.with_alpha(1.0 - top.fract()));
            cv.fill_rect(Rect::new(p.x + x, y + 1, 1, lh), c);
        }
        cv.set_clip(old);
    }

    #[allow(clippy::too_many_arguments)]
    fn card(&self, ui: &Ui, cv: &mut Canvas, r: Rect, name: &str, value: &str, sub: &str, graphs: &[(&Graph, Color)], max: f32, shift: f32) {
        ui.round(cv, r, 14.0, ui.pal.card);
        let (x, y, w) = (r.x as f32 + 14.0, r.y as f32 + 10.0, r.w as f32 - 28.0);
        ui.label(cv, F::Ui, rect(x, y, w * 0.5, 20.0), name, 12.5, ui.pal.text_dim, 0);
        ui.label(cv, F::Bold, rect(x, y + 18.0, w, 28.0), value, 20.0, ui.pal.text, 0);
        ui.label(cv, F::Ui, rect(x + w * 0.35, y, w * 0.65, 20.0), sub, 12.0, ui.pal.text_dim, 2);
        for (g, c) in graphs {
            self.graph(ui, cv, rect(x, y + 52.0, w, r.h as f32 - 74.0), g, max, *c, shift);
        }
    }
}

impl App for Monitor {
    fn title(&self) -> String {
        "Aufgabenmanager".into()
    }

    fn timeout(&self) -> i32 {
        (EVERY as i64 - (ticks() - self.at) as i64).clamp(10, EVERY as i64) as i32
    }

    fn tick(&mut self, ui: &mut Ui) {
        if !self.frozen && ticks() >= self.at + EVERY {
            self.sample();
            ui.kick(STEP, 1.0);
        }
    }

    fn draw(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        let (w, h) = (ui.w, ui.h);
        let pal = ui.pal.clone();
        ui.segments(cv, rect(14.0, 11.0, 240.0, 30.0), &["Übersicht", "Programme"], self.tab, TABS);
        let shift = ui.glide(STEP, 0.0).clamp(0.0, 1.0);
        if self.shown != self.tab {
            self.shown = self.tab;
            ui.kick(PAGE, 1.0);
        }
        let (dy, arrival) = ui.arrive(cv, PAGE, rect(0.0, 46.0, w, h - 46.0), 22.0);
        if self.tab == 0 {
            let gap = 12.0;
            let (top, cw) = (54.0 + dy, (w - 28.0 - gap) / 2.0);
            let ch = ((h - 54.0 - 14.0 - 2.0 * gap) / 3.0).max(100.0);
            let at = |c: usize, r: usize| rect(14.0 + c as f32 * (cw + gap), top + r as f32 * (ch + gap), cw, ch);
            let pc = |v: f32| format!("{:.0} %", v * 100.0);
            let deg = |t: Option<f32>| t.map(|t| format!("{t:.0} °C")).unwrap_or_default();
            let join = |a: String, b: String| if a.is_empty() || b.is_empty() { a + &b } else { format!("{a} · {b}") };
            let name = self.cpu_name.replace(" 8-Core Processor", "").replace(" Processor", "").replace("(R)", "").replace("(TM)", "");
            self.card(ui, cv, at(0, 0), "Prozessor", &pc(self.cpu.last()), &join(name, deg(self.cpu_temp)), &[(&self.cpu, pal.accent)], 1.0, shift);
            let vram = self.vram.map(|(a, b)| format!("{} von {}", size(a), size(b))).unwrap_or_default();
            let (gv, gs) = if self.gpu_dir.is_some() || self.frozen { (pc(self.gpu.last()), join(vram, deg(self.gpu_temp))) } else { ("–".into(), "keine Messwerte".into()) };
            self.card(ui, cv, at(1, 0), "Grafik", &gv, &gs, &[(&self.gpu, Color::rgb(0xBF, 0x5A, 0xF2))], 1.0, shift);
            self.card(ui, cv, at(0, 1), "Arbeitsspeicher", &pc(self.mem.last()), &format!("{} von {}", size(self.mem_used), size(self.mem_total)), &[(&self.mem, GREEN)], 1.0, shift);
            let peak = |g: &Graph| g.v.iter().copied().fold(0.0, f32::max);
            let rate = |a: &Graph, b: &Graph, x: &str, y: &str| format!("{x} {}/s  {y} {}/s", size(a.last() as u64), size(b.last() as u64));
            let m = peak(&self.down).max(peak(&self.up)).max(100_000.0) * 1.15;
            self.card(ui, cv, at(1, 1), "Netzwerk", &rate(&self.down, &self.up, "↓", "↑"), "", &[(&self.down, Color::rgb(0x64, 0xD2, 0xFF)), (&self.up, ORANGE)], m, shift);
            let m = peak(&self.read).max(peak(&self.write)).max(1_000_000.0) * 1.15;
            self.card(ui, cv, at(0, 2), "Laufwerke", &rate(&self.read, &self.write, "Lesen", "Schreiben"), "", &[(&self.read, Color::rgb(0xFF, 0xD6, 0x0A)), (&self.write, RED)], m, shift);
            // Kerne als Säulen
            let r = at(1, 2);
            ui.round(cv, r, 14.0, pal.card);
            ui.label(cv, F::Ui, rect(r.x as f32 + 14.0, r.y as f32 + 10.0, 200.0, 20.0), &format!("{} Kerne", self.cores.len()), 12.5, pal.text_dim, 0);
            let n = self.cores.len().max(1) as f32;
            let (bx, bh) = (r.x as f32 + 14.0, r.h as f32 - 52.0);
            let bw = (r.w as f32 - 28.0) / n;
            for i in 0..self.cores.len() {
                let v = ui.glide(CORE + i as u32, self.cores[i]).clamp(0.0, 1.0);
                let x = bx + i as f32 * bw;
                let g = (bw * 0.2).min(5.0);
                let base = r.y as f32 + 38.0;
                ui.round(cv, rect(x + g, base, bw - 2.0 * g, bh), 4.0, pal.fg.with_alpha(0.07));
                let vh = (bh * v).max(3.0);
                ui.round(cv, rect(x + g, base + bh - vh, bw - 2.0 * g, vh), 4.0, if v > 0.85 { ORANGE } else { pal.accent });
            }
            arrival.settle(cv);
            return;
        }

        self.search.draw(ui, cv, rect(w - 234.0, 11.0, 220.0, 30.0), "Suchen", Some(Icon::Search), SEARCH, self.typing);
        let cols = [(24.0, w - 420.0), (w - 380.0, 100.0), (w - 260.0, 110.0), (w - 130.0, 104.0)];
        for (i, n) in ["Name", "Prozessor", "Speicher", "Nummer"].iter().enumerate() {
            let r = rect(cols[i].0 - 8.0, 52.0, cols[i].1 + 16.0, 26.0);
            let g = ui.glow(SORT + i as u32);
            ui.round(cv, r, 6.0, pal.fg.with_alpha(0.08 * g));
            ui.label(cv, F::Bold, rect(cols[i].0, 52.0, cols[i].1, 26.0), &format!("{n}{}", if self.sort == i { if i == 1 || i == 2 { "  ↓" } else { "  ↑" } } else { "" }), 12.0, if self.sort == i { pal.accent } else { pal.text_dim }, if i == 0 { 0 } else { 2 });
            ui.hit(r, SORT + i as u32);
        }
        let foot = 52.0;
        let list = rect(0.0, 82.0, w, h - 82.0 - foot);
        let show = self.visible();
        let content = show.len() as f32 * ROW_H + 6.0;
        let pos = ui.scroller(LIST, list, content);
        ui.clip(cv, list);
        for (n, &i) in show.iter().enumerate() {
            let y = 82.0 - pos + dy + n as f32 * ROW_H;
            let r = rect(10.0, y, w - 20.0, ROW_H - 2.0);
            if !r.overlaps(&list) {
                continue;
            }
            let p = self.procs[i].clone();
            let sel = self.selected == Some((p.pid, p.start));
            let g = ui.glow(ROW + i as u32);
            if sel || g > 0.01 {
                ui.round(cv, r, 8.0, if sel { pal.accent.with_alpha(0.85) } else { pal.hover.mul_alpha(0.7 * g) });
            }
            let c = if sel { Color::WHITE } else if p.mine { pal.text } else { pal.text_dim };
            let cell = |k: usize| rect(cols[k].0, y, cols[k].1, ROW_H - 2.0);
            ui.label(cv, F::Ui, cell(0), &p.name, 13.0, c, 0);
            let hot = if sel { c } else if p.cpu > 0.25 { ORANGE } else { c };
            ui.label(cv, F::Ui, cell(1), &format!("{:.1} %", p.cpu * 100.0).replace('.', ","), 13.0, hot, 2);
            ui.label(cv, F::Ui, cell(2), &size(p.mem), 13.0, c, 2);
            ui.label(cv, F::Ui, cell(3), &p.pid.to_string(), 13.0, c, 2);
            ui.hit(r.intersect(&list), ROW + i as u32);
        }
        cv.reset_clip();
        ui.scrollbar(cv, list, pos, content);
        ui.fill(cv, rect(0.0, h - foot, w, 1.0), pal.line);
        let (t, ok) = self.status.clone().unwrap_or((format!("{} Programme", show.len()), true));
        ui.label(cv, F::Ui, rect(18.0, h - foot, w - 320.0, foot), &t, 12.5, if ok { pal.text_dim } else { RED }, 0);
        if self.selected.is_some() {
            ui.button(cv, rect(w - 280.0, h - 42.0, 130.0, 32.0), "Sofort beenden", FORCE, false);
            ui.button(cv, rect(w - 142.0, h - 42.0, 128.0, 32.0), "Beenden", END, true);
        }
        arrival.settle(cv);
    }

    fn press(&mut self, ui: &mut Ui, id: u32) {
        self.typing = id == SEARCH;
        match id {
            SEARCH => self.search.press(ui),
            END | FORCE => self.end(id == FORCE),
            _ if id >= ROW => {
                self.selected = self.procs.get((id - ROW) as usize).map(|p| (p.pid, p.start));
                self.status = None;
            }
            _ if (SORT..SORT + 4).contains(&id) => {
                self.sort = (id - SORT) as usize;
                self.order();
            }
            _ if (TABS..TABS + 2).contains(&id) => self.tab = (id - TABS) as usize,
            _ => {}
        }
    }

    fn drag(&mut self, ui: &mut Ui) {
        if self.typing {
            self.search.drag(ui);
        }
    }

    fn release(&mut self, _: &mut Ui) {
        self.search.mouse.release();
    }

    fn key(&mut self, ui: &mut Ui, key: Key) {
        match key {
            Key::Char('f') if ui.mods.ctrl => (self.tab, self.typing) = (1, true),
            Key::Escape if self.typing => {
                self.search.set("");
                self.typing = false;
            }
            _ if self.typing && !matches!(key, Key::Up | Key::Down | Key::Enter) => _ = self.search.key(ui, key),
            Key::Tab => self.tab = 1 - self.tab,
            Key::Delete if self.tab == 1 => self.end(false),
            Key::Up | Key::Down if self.tab == 1 => {
                let show = self.visible();
                let at = show.iter().position(|&i| self.selected == Some((self.procs[i].pid, self.procs[i].start)));
                let n = match (at, key) {
                    (None, _) => 0,
                    (Some(i), Key::Up) => i.saturating_sub(1),
                    (Some(i), _) => (i + 1).min(show.len().saturating_sub(1)),
                };
                self.selected = show.get(n).map(|&i| (self.procs[i].pid, self.procs[i].start));
            }
            _ => {}
        }
    }

    fn paste(&mut self, _: &mut Ui, t: &str) {
        if self.typing {
            self.search.paste(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prozesse_lesen() {
        let t = "812 (Web (Con) x) S 2 812 812 0 -1 4194560 100 0 0 0 250 50 0 0 20 0 9 0 7777 1000000 2048 184467";
        assert_eq!(parse_stat(t), Some(("Web (Con) x".into(), 7777, 300, 2048, 2)));
        assert_eq!(parse_stat("kaputt"), None);
        assert_eq!(full_name("steamwebhelper", b"/usr/lib/steam/steamwebhelper\0--x\0"), "steamwebhelper");
        assert_eq!(full_name("xdg-desktop-por", b"/usr/lib/xdg-desktop-portal\0"), "xdg-desktop-portal");
        assert_eq!(full_name("Main", b"Z:\\Spiele\\RocketLeague.exe\0"), "RocketLeague.exe");
        assert_eq!(full_name("kthread", b""), "kthread");
        assert_eq!([size(900), size(13 << 30), size(5 << 20), size(0)], ["900 B", "13,0 GB", "5,0 MB", "0 B"]);
    }

    #[test]
    fn auswaehlen_und_fremdes_verschonen() {
        let mut ui = Ui::new("");
        let mut m = Monitor::demo(true);
        m.press(&mut ui, SORT + 2);
        assert_eq!(m.procs[0].name, "RocketLeague.exe");
        m.search.set("steam");
        assert_eq!(m.visible().len(), 1);
        // Gibt es nicht (mehr): nichts beenden
        m.selected = Some((m.procs[0].pid, 1));
        m.end(true);
        assert!(m.status.as_ref().unwrap().0.contains("läuft nicht mehr"));
        // Echte Werte lesen, ohne abzustürzen
        let mut m = Monitor::new();
        m.sample();
        assert_eq!(m.cpu.v.len(), std::path::Path::new("/proc/stat").exists() as usize);
    }
}
