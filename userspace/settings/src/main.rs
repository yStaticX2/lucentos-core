//! lucent-settings – die Einstellungen von LucentOS Core.
//!
//! Jede Änderung wird sofort in `~/.config/lucent/settings.conf` gespeichert; der
//! Compositor beobachtet die Datei und übernimmt sie ohne Neustart.
//!
//! `lucent-settings --preview bild.png [seite] [schriftordner]` zeichnet eine Seite als PNG.

use lucent_ui::canvas::{Canvas, Color, Image, Paint, Rect};
use lucent_ui::font::{Font, Fonts};
use lucent_ui::settings::Settings;
use lucent_ui::theme::Palette;
use lucent_ui::keymap::{self, Key, Layout, Mods};
use lucent_wayland::client::{Event, Window};

const W: i32 = 720;
const H: i32 = 600;
const NAV_W: f32 = 176.0;
const ACCENTS: [&str; 10] = ["#0A84FF", "#5E5CE6", "#BF5AF2", "#FF375F", "#FF453A", "#FF9F0A", "#FFD60A", "#32D74B", "#64D2FF", "#8E8E93"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Look,
    Bar,
    Windows,
    Input,
    Network,
    Account,
    Power,
    About,
}

const PAGES: [(Page, &str); 8] = [
    (Page::Look, "Darstellung"),
    (Page::Bar, "Leiste"),
    (Page::Windows, "Fenster"),
    (Page::Input, "Eingabe"),
    (Page::Network, "Netzwerk"),
    (Page::Account, "Konto"),
    (Page::Power, "Energie"),
    (Page::About, "Über LucentOS"),
];

enum Ctl {
    Seg(&'static str, &'static [(&'static str, &'static str)]),
    Switch(&'static str),
    /// Schlüssel, min, max, Nachkommastellen, Einheit
    Range(&'static str, f32, f32, u8, &'static str),
    Swatches(&'static str),
    Text(String),
    /// Passwortfeld (Index in App::fields)
    Field(usize),
    Button(&'static str),
}

struct Row {
    label: &'static str,
    ctl: Ctl,
}

struct Group {
    title: &'static str,
    rows: Vec<Row>,
}

fn row(label: &'static str, ctl: Ctl) -> Row {
    Row { label, ctl }
}

fn page(p: Page, has_pw: Option<bool>) -> Vec<Group> {
    use Ctl::*;
    match p {
        Page::Look => vec![
            Group {
                title: "Glas",
                rows: vec![
                    row("Glas-Stil", Seg("glass.mode", &[("liquid", "Liquid"), ("frosted", "Milchglas"), ("tinted", "Getönt"), ("solid", "Massiv")])),
                    row("Intensität", Range("glass.intensity", 0.0, 100.0, 0, "")),
                    row("Unschärfe", Range("glass.blur", 4.0, 60.0, 0, " px")),
                    row("Tönung", Swatches("glass.tint")),
                    row("Transparente Fenster", Switch("glass.windows")),
                ],
            },
            Group {
                title: "Bildschirm",
                rows: vec![row("Skalierung", Seg("display.scale", &[("auto", "Auto"), ("1", "100 %"), ("1.25", "125 %"), ("1.5", "150 %"), ("2", "200 %")]))],
            },
            Group {
                title: "Farben",
                rows: vec![
                    row("Erscheinungsbild", Seg("appearance.scheme", &[("dark", "Dunkel"), ("light", "Hell")])),
                    row("Akzentfarbe", Swatches("appearance.accent")),
                ],
            },
        ],
        Page::Bar => vec![Group {
            title: "Pill-Leiste",
            rows: vec![
                row("Position", Seg("bar.position", &[("top", "Oben"), ("bottom", "Unten")])),
                row("Höhe", Range("bar.height", 30.0, 48.0, 0, " px")),
                row("Abstand zum Rand", Range("bar.margin", 0.0, 24.0, 0, " px")),
                row("Datum anzeigen", Switch("bar.clock_date")),
                row("Sekunden anzeigen", Switch("bar.seconds")),
            ],
        }],
        Page::Windows => vec![
            Group {
                title: "Form",
                rows: vec![
                    row("Eckenradius", Range("windows.radius", 0.0, 28.0, 0, " px")),
                    row("Schatten", Switch("windows.shadows")),
                ],
            },
            Group {
                title: "Abstände",
                rows: vec![
                    row("Zwischen Fenstern", Range("windows.gaps_in", 0.0, 24.0, 0, " px")),
                    row("Zum Bildschirmrand", Range("windows.gaps_out", 0.0, 48.0, 0, " px")),
                ],
            },
            Group {
                title: "Animationen",
                rows: vec![
                    row("Animationen", Switch("anim.enabled")),
                    row("Geschwindigkeit", Range("anim.speed", 0.5, 2.0, 1, "×")),
                ],
            },
        ],
        Page::Input => vec![
            Group {
                title: "Tastatur",
                rows: vec![
                    row("Belegung", Seg("input.keyboard", &[("de", "Deutsch"), ("us", "US-Englisch")])),
                    row("Verzögerung", Range("input.repeat_delay", 150.0, 800.0, 0, " ms")),
                    row("Wiederholrate", Range("input.repeat_rate", 10.0, 60.0, 0, " /s")),
                ],
            },
            Group {
                title: "Maus und Touchpad",
                rows: vec![
                    row("Zeigergeschwindigkeit", Range("input.pointer_speed", -0.9, 2.0, 1, "")),
                    row("Natürliches Scrollen", Switch("input.natural_scroll")),
                    row("Für Linkshänder", Switch("input.left_handed")),
                ],
            },
        ],
        Page::Network => {
            let t = std::fs::read_to_string("/run/lucent/net").unwrap_or_default();
            let get = |k: &str| t.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('='))).unwrap_or("").to_string();
            let or_dash = |s: String| if s.is_empty() { "–".to_string() } else { s };
            let state = match get("state").as_str() {
                "up" => "Verbunden",
                "connecting" => "Verbinde …",
                _ if t.is_empty() => "Netzwerkdienst läuft nicht",
                _ => "Kein Kabel",
            };
            vec![
                Group {
                    title: "Kabelgebunden",
                    rows: vec![
                        row("Status", Text(state.into())),
                        row("Schnittstelle", Text(or_dash(get("iface")))),
                        row("Adresse", Text(or_dash(get("ip")))),
                        row("Router", Text(or_dash(get("router")))),
                        row("DNS", Text(or_dash(get("dns")))),
                    ],
                },
                Group { title: "WLAN", rows: vec![row("Status", Text("folgt in einer späteren Version".into()))] },
            ]
        }
        Page::Account => {
            let status = match has_pw {
                Some(true) => "Passwort ist gesetzt",
                Some(false) => "Kein Passwort – Sperren ohne Abfrage",
                None => "Passwortdienst nicht erreichbar",
            };
            let rows = vec![row("Benutzer", Text(std::env::var("USER").unwrap_or_else(|_| "lucent".into()))), row("Status", Text(status.into()))];
            let mut pw = Vec::new();
            if has_pw == Some(true) {
                pw.push(row("Aktuelles Passwort", Field(0)));
            }
            pw.push(row("Neues Passwort", Field(1)));
            pw.push(row("Wiederholen", Field(2)));
            pw.push(row("", Button("Passwort speichern")));
            vec![
                Group { title: "Benutzer", rows },
                Group { title: "Passwort", rows: pw },
            ]
        }
        Page::Power => vec![
            Group {
                title: "Bildschirm",
                rows: vec![
                    row("Abdunkeln nach", Range("power.dim_after", 0.0, 30.0, 0, " min")),
                    row("Ausschalten nach", Range("power.screen_off_after", 0.0, 60.0, 0, " min")),
                ],
            },
            Group { title: "Mitteilungen", rows: vec![row("Nicht stören", Switch("notifications.dnd"))] },
        ],
        Page::About => {
            let (total, avail) = meminfo();
            vec![
                Group {
                    title: "System",
                    rows: vec![
                        row("Name", Text("LucentOS Core".into())),
                        row("Version", Text(os_version())),
                        row("Kernel", Text(format!("Linux {}", read_trim("/proc/sys/kernel/osrelease")))),
                        row("Rechnername", Text(read_trim("/etc/hostname"))),
                    ],
                },
                Group {
                    title: "Hardware",
                    rows: vec![
                        row("Prozessor", Text(cpu_name())),
                        row("Arbeitsspeicher", Text(format!("{} GB ({} GB frei)", fmt1(total), fmt1(avail)))),
                    ],
                },
            ]
        }
    }
}

/// Passwort im Speicher überschreiben
fn wipe(s: &mut String) {
    unsafe {
        for b in s.as_bytes_mut() {
            std::ptr::write_volatile(b, 0);
        }
    }
    s.clear();
}

fn read_trim(p: &str) -> String {
    std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_else(|_| "–".into())
}

fn os_version() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|t| t.lines().find(|l| l.starts_with("VERSION=")).map(|l| l[8..].trim_matches('"').to_string()))
        .unwrap_or_else(|| "–".into())
}

fn cpu_name() -> String {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|t| t.lines().find(|l| l.starts_with("model name")).and_then(|l| l.split_once(':')).map(|(_, v)| v.trim().to_string()))
        .unwrap_or_else(|| "–".into())
}

/// (gesamt, verfügbar) in GB
fn meminfo() -> (f32, f32) {
    let t = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let get = |k: &str| t.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0) / 1048576.0;
    (get("MemTotal:"), get("MemAvailable:"))
}

fn fmt1(v: f32) -> String {
    format!("{v:.1}").replace('.', ",")
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Nav(Page),
    Seg(&'static str, &'static str),
    Switch(&'static str),
    Range(&'static str, f32, f32, u8, f32, f32), // Schlüssel, min, max, Stellen, x0, x1
    Swatch(&'static str, &'static str),
    Field(usize),
    Button,
}

struct App {
    settings: Settings,
    pal: Palette,
    regular: Option<Font>,
    bold: Option<Font>,
    page: Page,
    scroll: f32,
    content_h: f32,
    hits: Vec<(Rect, Hit)>,
    hover: Option<Hit>,
    drag: Option<Hit>,
    pointer: (f32, f32),
    dirty: bool,
    has_pw: Option<bool>,
    fields: [String; 3],
    focus_field: Option<usize>,
    msg: Option<(String, bool)>,
    mods: Mods,
    layout: Layout,
}

impl App {
    fn new(fontdir: &str) -> App {
        let settings = Settings::load();
        let layout = Layout::parse(settings.get("input.keyboard"));
        let Fonts { regular, semibold, .. } = Fonts::load(fontdir);
        App {
            pal: Palette::from_settings(&settings),
            settings,
            regular,
            bold: semibold,
            page: Page::Look,
            scroll: 0.0,
            content_h: 0.0,
            hits: Vec::new(),
            hover: None,
            drag: None,
            pointer: (0.0, 0.0),
            dirty: true,
            has_pw: None,
            fields: Default::default(),
            focus_field: None,
            msg: None,
            mods: Mods::default(),
            layout,
        }
    }

    fn set(&mut self, key: &str, value: &str) {
        if self.settings.get(key) == value {
            return;
        }
        self.settings.set(key, value);
        if let Err(e) = self.settings.save() {
            eprintln!("lucent-settings: speichern fehlgeschlagen: {e}");
        }
        self.pal = Palette::from_settings(&self.settings);
        self.dirty = true;
    }

    fn text(&self, cv: &mut Canvas, x: f32, y: f32, s: &str, px: f32, c: Color, bold: bool) -> f32 {
        let f = if bold { self.bold.as_ref().or(self.regular.as_ref()) } else { self.regular.as_ref() };
        match f {
            Some(f) => f.draw(cv, x, y, s, px, c),
            None => 0.0,
        }
    }

    fn measure(&self, s: &str, px: f32, bold: bool) -> f32 {
        let f = if bold { self.bold.as_ref().or(self.regular.as_ref()) } else { self.regular.as_ref() };
        f.map(|f| f.measure(s, px)).unwrap_or(s.len() as f32 * px * 0.55)
    }

    fn draw(&mut self, px: &mut [u32], w: i32, h: i32) {
        let mut cv = Canvas::new(px, w, h, w);
        let pal = self.pal.clone();
        cv.clear(if self.settings.bool("glass.windows") { pal.window } else { pal.window_solid });
        self.hits.clear();

        // Seitenleiste
        cv.fill_rect(Rect::new(NAV_W as i32, 0, 1, h), pal.line);
        let mut y = 12.0;
        for (p, label) in PAGES {
            let r = Rect::new(8, y as i32, NAV_W as i32 - 16, 34);
            let on = p == self.page;
            let hov = self.hover == Some(Hit::Nav(p));
            if on || hov {
                cv.fill_rrect(r, 8.0, &Paint::Solid(if on { pal.hover } else { pal.hover.mul_alpha(0.6) }), true);
            }
            self.text(&mut cv, 20.0, y + 22.0, label, 13.5, pal.text, on);
            self.hits.push((r, Hit::Nav(p)));
            y += 36.0;
        }

        // Inhalt
        let x0 = NAV_W + 18.0;
        let cw = w as f32 - x0 - 18.0;
        cv.set_clip(Rect::new(NAV_W as i32 + 1, 0, w - NAV_W as i32 - 1, h));
        let mut y = 8.0 - self.scroll;
        let title = PAGES.iter().find(|(p, _)| *p == self.page).map(|(_, l)| *l).unwrap_or("");
        self.text(&mut cv, x0 + 2.0, y + 30.0, title, 22.0, pal.text, true);
        y += 44.0;
        for g in page(self.page, self.has_pw) {
            self.text(&mut cv, x0 + 4.0, y + 24.0, g.title, 13.0, pal.text_dim, true);
            y += 32.0;
            let gh = g.rows.len() as f32 * 48.0;
            cv.fill_rrect_f(x0, y, cw, gh, 12.0, &Paint::Solid(pal.card), true);
            for (i, r) in g.rows.iter().enumerate() {
                let ry = y + i as f32 * 48.0;
                if i > 0 {
                    cv.fill_rect(Rect::new((x0 + 14.0) as i32, ry as i32, (cw - 28.0) as i32, 1), pal.line);
                }
                self.text(&mut cv, x0 + 14.0, ry + 29.0, r.label, 13.5, pal.text, false);
                self.control(&mut cv, &r.ctl, x0 + cw - 14.0, ry + 24.0, &pal);
            }
            y += gh + 6.0;
        }
        self.content_h = y + self.scroll + 16.0;
        cv.reset_clip();
    }

    /// Zeichnet ein Bedienelement rechtsbündig bis `right`, vertikal mittig um `cy`.
    fn control(&mut self, cv: &mut Canvas, ctl: &Ctl, right: f32, cy: f32, pal: &Palette) {
        match ctl {
            Ctl::Switch(key) => {
                let on = self.settings.bool(key);
                let (sw, sh) = (42.0, 26.0);
                let x = right - sw;
                let bg = if on { pal.accent } else { pal.hover };
                cv.fill_rrect_f(x, cy - sh / 2.0, sw, sh, sh / 2.0, &Paint::Solid(bg), false);
                let kx = if on { x + sw - 13.0 } else { x + 13.0 };
                cv.fill_circle(kx, cy + 0.8, 10.5, Color::BLACK.with_alpha(0.18));
                cv.fill_circle(kx, cy, 10.0, Color::WHITE);
                self.hits.push((Rect::new(x as i32, (cy - sh / 2.0) as i32, sw as i32, sh as i32), Hit::Switch(key)));
            }
            Ctl::Seg(key, opts) => {
                let cur = self.settings.get(key).to_string();
                let widths: Vec<f32> = opts.iter().map(|(_, l)| self.measure(l, 12.5, false) + 22.0).collect();
                let total: f32 = widths.iter().sum::<f32>() + 4.0;
                let mut x = right - total;
                cv.fill_rrect_f(x, cy - 15.0, total, 30.0, 9.0, &Paint::Solid(pal.hover), true);
                x += 2.0;
                for ((v, l), bw) in opts.iter().zip(widths) {
                    let on = cur == *v;
                    let hov = self.hover == Some(Hit::Seg(key, v));
                    if on {
                        cv.fill_rrect_f(x, cy - 13.0, bw, 26.0, 7.0, &Paint::Solid(pal.accent), true);
                    } else if hov {
                        cv.fill_rrect_f(x, cy - 13.0, bw, 26.0, 7.0, &Paint::Solid(pal.hover), true);
                    }
                    let c = if on { Color::WHITE } else { pal.text };
                    self.text(cv, x + 11.0, cy + 4.5, l, 12.5, c, on);
                    self.hits.push((Rect::new(x as i32, (cy - 13.0) as i32, bw as i32, 26), Hit::Seg(key, v)));
                    x += bw;
                }
            }
            Ctl::Range(key, lo, hi, dec, unit) => {
                let v = self.settings.num(key, *lo).clamp(*lo, *hi);
                let label = if v == 0.0 && *unit == " min" { "Nie".to_string() } else { format!("{}{}", format!("{:.*}", *dec as usize, v).replace('.', ","), unit) };
                let lw = 64.0;
                self.text(cv, right - lw + (lw - self.measure(&label, 12.5, false)), cy + 4.5, &label, 12.5, pal.text_dim, false);
                let (x1, x0) = (right - lw - 10.0, right - lw - 10.0 - 180.0);
                let t = (v - lo) / (hi - lo);
                cv.fill_rrect_f(x0, cy - 2.0, x1 - x0, 4.0, 2.0, &Paint::Solid(pal.hover), false);
                cv.fill_rrect_f(x0, cy - 2.0, (x1 - x0) * t, 4.0, 2.0, &Paint::Solid(pal.accent), false);
                let kx = x0 + (x1 - x0) * t;
                cv.fill_circle(kx, cy + 0.8, 9.5, Color::BLACK.with_alpha(0.2));
                cv.fill_circle(kx, cy, 9.0, Color::WHITE);
                self.hits.push((Rect::new(x0 as i32 - 10, (cy - 14.0) as i32, (x1 - x0) as i32 + 20, 28), Hit::Range(key, *lo, *hi, *dec, x0, x1)));
            }
            Ctl::Swatches(key) => {
                let cur = self.settings.get(key).to_ascii_uppercase();
                let n = ACCENTS.len() as f32;
                let mut x = right - n * 24.0 + 12.0;
                for c in ACCENTS {
                    let col = Color::hex(c).unwrap_or(pal.accent);
                    let on = cur == c;
                    let hov = self.hover == Some(Hit::Swatch(key, c));
                    let r = if hov { 10.5 } else { 9.0 };
                    if on {
                        cv.fill_circle(x, cy, 12.5, pal.text);
                        cv.fill_circle(x, cy, 11.0, pal.card.with_alpha(1.0));
                    }
                    cv.fill_circle(x, cy, r, col);
                    self.hits.push((Rect::new(x as i32 - 11, cy as i32 - 11, 22, 22), Hit::Swatch(key, c)));
                    x += 24.0;
                }
            }
            Ctl::Field(i) => {
                let (fw, fh) = (240.0, 30.0);
                let x = right - fw;
                let focused = self.focus_field == Some(*i);
                cv.fill_rrect_f(x, cy - fh / 2.0, fw, fh, 8.0, &Paint::Solid(pal.hover), true);
                if focused {
                    cv.stroke_rrect(Rect::new(x as i32, (cy - fh / 2.0) as i32, fw as i32, fh as i32), 8.0, 2.0, &Paint::Solid(pal.accent), true);
                }
                let n = self.fields[*i].chars().count().min(26);
                for k in 0..n {
                    cv.fill_circle(x + 14.0 + k as f32 * 8.5, cy, 3.0, pal.text);
                }
                if focused {
                    let cx = x + 10.0 + n as f32 * 8.5;
                    cv.fill_rect(Rect::new(cx as i32, (cy - 8.0) as i32, 2, 16), pal.accent);
                }
                self.hits.push((Rect::new(x as i32, (cy - fh / 2.0) as i32, fw as i32, fh as i32), Hit::Field(*i)));
            }
            Ctl::Button(label) => {
                let tw = self.measure(label, 13.0, true);
                let (bw, bh) = (tw + 28.0, 30.0);
                let x = right - bw;
                let hov = self.hover == Some(Hit::Button);
                cv.fill_rrect_f(x, cy - bh / 2.0, bw, bh, 8.0, &Paint::Solid(if hov { pal.accent.mix(Color::WHITE, 0.12) } else { pal.accent }), true);
                self.text(cv, x + 14.0, cy + 4.5, label, 13.0, Color::WHITE, true);
                self.hits.push((Rect::new(x as i32, (cy - bh / 2.0) as i32, bw as i32, bh as i32), Hit::Button));
                if let Some((m, ok)) = &self.msg {
                    let c = if *ok { Color::rgb(0x32, 0xD7, 0x4B) } else { Color::rgb(0xFF, 0x6B, 0x61) };
                    let m = m.clone();
                    self.text(cv, NAV_W + 32.0, cy + 4.5, &m, 13.0, c, false);
                }
            }
            Ctl::Text(t) => {
                let maxw = 330.0;
                let s = match &self.regular {
                    Some(f) => f.ellipsize(t, 13.0, maxw),
                    None => t.clone(),
                };
                let tw = self.measure(&s, 13.0, false);
                self.text(cv, right - tw, cy + 4.5, &s, 13.0, pal.text_dim, false);
            }
        }
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits.iter().find(|(r, _)| r.contains(x as i32, y as i32)).map(|(_, h)| *h)
    }

    fn click(&mut self, h: Hit) {
        match h {
            Hit::Nav(p) => {
                if self.page != p {
                    self.page = p;
                    self.scroll = 0.0;
                    self.dirty = true;
                    for f in &mut self.fields {
                        wipe(f);
                    }
                    self.msg = None;
                    self.focus_field = None;
                    if p == Page::Account {
                        self.refresh_account();
                        self.focus_field = Some(if self.has_pw == Some(true) { 0 } else { 1 });
                    }
                }
            }
            Hit::Seg(k, v) | Hit::Swatch(k, v) => self.set(k, v),
            Hit::Switch(k) => {
                let v = if self.settings.bool(k) { "false" } else { "true" };
                self.set(k, v);
            }
            Hit::Range(..) => {
                self.drag = Some(h);
                self.drag_to(self.pointer.0);
            }
            Hit::Field(i) => {
                self.focus_field = Some(i);
                self.dirty = true;
            }
            Hit::Button => self.save_password(),
        }
    }

    /// Passwortdienst von lucent-init fragen
    fn refresh_account(&mut self) {
        self.has_pw = lsys::request("/run/lucent/init.sock", b"haspass", 2000).ok().map(|b| b == b"yes");
    }

    fn save_password(&mut self) {
        if self.fields[1] != self.fields[2] {
            self.msg = Some(("Die neuen Passwörter stimmen nicht überein".into(), false));
        } else {
            let req = format!("passwd\n{}\n{}", self.fields[0], self.fields[1]);
            let answer = lsys::request("/run/lucent/init.sock", req.as_bytes(), 5000).ok();
            let removed = self.fields[1].is_empty();
            self.msg = Some(match answer.as_deref() {
                Some(b"ok") if removed => ("Passwort entfernt".into(), true),
                Some(b"ok") => ("Passwort gespeichert".into(), true),
                Some(b"fail") => ("Das aktuelle Passwort ist falsch".into(), false),
                _ => ("Speichern fehlgeschlagen".into(), false),
            });
            if matches!(answer.as_deref(), Some(b"ok")) {
                for f in &mut self.fields {
                    wipe(f);
                }
                self.focus_field = None;
                self.refresh_account();
            }
        }
        self.dirty = true;
    }

    fn key(&mut self, code: u16, pressed: bool) {
        if self.mods.update(code, pressed) || !pressed {
            return;
        }
        let Some(i) = self.focus_field else { return };
        let order: Vec<usize> = if self.has_pw == Some(true) { vec![0, 1, 2] } else { vec![1, 2] };
        match keymap::translate(self.layout, code, &self.mods) {
            Key::Char(c) if !self.mods.ctrl && self.fields[i].len() < 200 => self.fields[i].push(c),
            Key::Backspace => {
                self.fields[i].pop();
            }
            Key::Tab | Key::Down => {
                let p = order.iter().position(|&x| x == i).unwrap_or(0);
                self.focus_field = Some(order[(p + 1) % order.len()]);
            }
            Key::Up => {
                let p = order.iter().position(|&x| x == i).unwrap_or(0);
                self.focus_field = Some(order[(p + order.len() - 1) % order.len()]);
            }
            Key::Enter => {
                if i == 2 {
                    self.save_password();
                } else {
                    let p = order.iter().position(|&x| x == i).unwrap_or(0);
                    self.focus_field = Some(order[(p + 1).min(order.len() - 1)]);
                }
            }
            Key::Escape => self.focus_field = None,
            _ => return,
        }
        self.msg = None;
        self.dirty = true;
    }

    fn drag_to(&mut self, x: f32) {
        if let Some(Hit::Range(k, lo, hi, dec, x0, x1)) = self.drag {
            let t = ((x - x0) / (x1 - x0)).clamp(0.0, 1.0);
            let v = lo + (hi - lo) * t;
            let s = format!("{:.*}", dec as usize, v);
            self.set(k, &s);
        }
    }

    fn motion(&mut self, x: f32, y: f32) {
        self.pointer = (x, y);
        if self.drag.is_some() {
            self.drag_to(x);
            return;
        }
        let h = self.hit_at(x, y);
        if h != self.hover {
            self.hover = h;
            self.dirty = true;
        }
    }

    fn scroll_by(&mut self, dy: f32, view_h: f32) {
        let max = (self.content_h - view_h).max(0.0);
        let s = (self.scroll + dy * 40.0).clamp(0.0, max);
        if s != self.scroll {
            self.scroll = s;
            self.dirty = true;
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 2 && args[1] == "--preview" {
        let page = match args.get(3).map(|s| s.as_str()) {
            Some("bar") => Page::Bar,
            Some("windows") => Page::Windows,
            Some("input") => Page::Input,
            Some("network") => Page::Network,
            Some("power") => Page::Power,
            Some("account") => Page::Account,
            Some("about") => Page::About,
            _ => Page::Look,
        };
        let mut app = App::new(args.get(4).map(|s| s.as_str()).unwrap_or("/usr/share/fonts/lucent"));
        app.page = page;
        let mut img = Image::new(W, H);
        // Für die Vorschau ohne Compositor: dunkler Hintergrund statt Glas
        img.canvas().clear(Color::rgb(0x18, 0x18, 0x1C));
        let mut layer = Image::new(W, H);
        app.draw(&mut layer.px, W, H);
        img.canvas().draw_image(&layer, 0, 0, 1.0);
        if let Err(e) = std::fs::write(&args[2], lucent_ui::png::encode(&img)) {
            eprintln!("{}: {e}", args[2]);
            std::process::exit(1);
        }
        return;
    }
    if let Err(e) = run() {
        eprintln!("lucent-settings: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut app = App::new("/usr/share/fonts/lucent");
    let mut win = Window::open("Einstellungen", "settings", W, H)?;
    let (mut vw, mut vh) = (W, H);
    // Änderungen von außen (z. B. Datei von Hand bearbeitet) übernehmen
    let notify = lsys::inotify_init().map_err(|e| e.to_string())?;
    let path = Settings::path();
    let dir = path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
    let _ = std::fs::create_dir_all(&dir);
    let _ = lsys::inotify_add_watch(notify, &dir, lsys::IN_CLOSE_WRITE | lsys::IN_MOVED_TO);
    let _ = lsys::inotify_add_watch(notify, "/run/lucent", lsys::IN_CLOSE_WRITE | lsys::IN_MOVED_TO);

    loop {
        let mut extra = [lsys::PollFd::new(notify)];
        let events = win.wait(-1, &mut extra)?;
        if extra[0].readable() {
            let names = lsys::inotify_drain(notify);
            if app.page == Page::Network && names.iter().any(|n| n == "net") {
                app.dirty = true;
            }
            let s = Settings::load();
            if s != app.settings {
                app.settings = s;
                app.pal = Palette::from_settings(&app.settings);
                app.dirty = true;
            }
        }
        for ev in events {
            match ev {
                Event::Close => return Ok(()),
                Event::Configure { w, h, .. } => {
                    vw = w;
                    vh = h;
                    app.dirty = true;
                }
                Event::Motion(x, y) => app.motion(x, y),
                Event::Button(0x110, true) => {
                    if let Some(h) = app.hit_at(app.pointer.0, app.pointer.1) {
                        app.click(h);
                    }
                }
                Event::Button(0x110, false) => app.drag = None,
                Event::Scroll(_, dy) => app.scroll_by(dy, vh as f32),
                Event::PointerLeave => {
                    app.drag = None;
                    if app.hover.take().is_some() {
                        app.dirty = true;
                    }
                }
                Event::Key(code, pressed) => app.key(code as u16, pressed),
                Event::Focus(false) => app.mods = Mods::default(),
                _ => {}
            }
        }
        if app.dirty && win.can_draw() {
            app.dirty = false;
            let _ = vw;
            win.draw(|px, w, h| app.draw(px, w, h));
        }
    }
}
