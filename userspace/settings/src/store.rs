//! Store: Flathub als Schaufenster mit Empfehlungen, Kategorien und einer Seite je App.
//! Installiert wird mit Flatpak im Arch-Container (`lucent-box flathub …`).
//! Umgeschaltet auf „Arch“ zeigt dieselbe Oberfläche Pakete aus Arch Linux und dem AUR: IDs und
//! Listen beginnen dann mit `arch:`, die Auswahl steht in `arch.txt`, Bilder kommen von Flathub.

use super::*;
use lucent_ui::icons::{Icon, IconCache};
use lucent_ui::time::ticks;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};

#[derive(Clone, Default)]
pub struct StoreApp {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub icon: String,
    pub developer: String,
    /// Arch-Paket: dieselbe App bei Flathub (für Symbol, Beschreibung und Bilder)
    pub flat: String,
}

/// Eine Zeile aus `arch.txt`: (Kategorie, App)
fn catalog() -> impl Iterator<Item = (&'static str, StoreApp)> {
    include_str!("arch.txt").lines().filter_map(|l| {
        let mut p = l.split('|');
        let (cat, pkg, name, flat, text) = (p.next()?, p.next()?, p.next()?, p.next()?, p.next()?);
        Some((cat, StoreApp { id: format!("arch:{pkg}"), name: name.into(), summary: text.into(), icon: flat_icon(flat), developer: String::new(), flat: flat.into() }))
    })
}

fn flat_icon(id: &str) -> String {
    format!("https://dl.flathub.org/repo/appstream/x86_64/icons/128x128/{id}.png")
}

/// Fertige Arch-Listen ohne Netz: „arch:popular“, „arch:cat:Game“
fn arch_list(key: &str) -> Option<Vec<StoreApp>> {
    if key == "arch:popular" {
        return Some(ARCH_TOP.iter().filter_map(|n| catalog().map(|x| x.1).find(|a| a.id.strip_prefix("arch:") == Some(n))).collect());
    }
    let cat = key.strip_prefix("arch:cat:")?;
    Some(catalog().filter(|x| x.0 == cat).map(|x| x.1).collect())
}

/// Treffer der Paketsuche ordnen: genau dieser Name, dann bekannte Apps, dann der Rest
fn arch_hits(q: &str, found: Vec<Pkg>, flat: &[StoreApp]) -> Vec<StoreApp> {
    let low = q.to_lowercase();
    let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let mut seen = HashSet::new();
    let mut out: Vec<(u8, StoreApp)> = Vec::new();
    for (_, a) in catalog() {
        if [&a.name, &a.summary].iter().any(|t| t.to_lowercase().contains(&low)) || a.id[5..].contains(&low) {
            seen.insert(a.id.clone());
            out.push((if a.name.to_lowercase() == low || a.id[5..] == low { 0 } else { 1 }, a));
        }
    }
    for p in found {
        let id = format!("arch:{}", p.name);
        if !seen.insert(id.clone()) {
            continue;
        }
        let known = catalog().map(|x| x.1).find(|a| a.id == id);
        let rank = if p.name == low { 0 } else if known.is_some() { 1 } else { 2 };
        // Heißt eine Flathub-App genauso, passt ihr Symbol
        let twin = flat.iter().find(|a| plain(&a.name) == plain(&p.name) || a.id.rsplit('.').next().is_some_and(|l| plain(l) == plain(&p.name)));
        let aur = p.ver.starts_with("aur/");
        out.push((rank, known.unwrap_or_else(|| StoreApp {
            id,
            name: p.name.clone(),
            summary: format!("{}{}", if aur { "AUR · " } else { "" }, p.desc),
            icon: twin.map(|a| a.icon.clone()).unwrap_or_default(),
            developer: String::new(),
            flat: twin.map(|a| a.id.clone()).unwrap_or_default(),
        })));
    }
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).take(60).collect()
}

/// Installierte Arch-Apps mit Eintrag im Startmenü
#[derive(Clone)]
pub struct ArchApp {
    pkg: String,
    name: String,
    icon: String,
    exec: String,
}

fn arch_apps() -> Vec<ArchApp> {
    let mut v: Vec<ArchApp> = Vec::new();
    let Ok(rd) = std::fs::read_dir(BOX_APPS) else { return v };
    for e in rd.flatten() {
        let Ok(t) = std::fs::read_to_string(e.path()) else { continue };
        let get = |k: &str| t.lines().find_map(|l| l.split_once('=').filter(|(a, _)| a.trim() == k).map(|(_, b)| b.trim().to_string())).unwrap_or_default();
        let a = ArchApp { pkg: get("package"), name: get("name"), icon: get("icon"), exec: get("exec") };
        if a.pkg.is_empty() || a.name.is_empty() {
            continue;
        }
        // Mehrere Einträge je Paket (LibreOffice Calc, Writer …): der kürzeste Name ist die App selbst
        match v.iter_mut().find(|x| x.pkg == a.pkg) {
            Some(x) if a.name.len() < x.name.len() => *x = a,
            Some(_) => {}
            None => v.push(a),
        }
    }
    v.sort_by_key(|a| a.name.to_lowercase());
    v
}

/// Angaben für die Seite einer App
#[derive(Clone, Default)]
pub struct Detail {
    app: StoreApp,
    license: String,
    text: Vec<String>,
    /// (Adresse, Breite, Höhe)
    shots: Vec<(String, f32, f32)>,
    version: String,
    /// Byte zum Herunterladen, Installationen im letzten Monat
    size: Option<f64>,
    installs: Option<f64>,
    /// Arch: Angaben statt der von Flathub
    facts: Vec<(&'static str, String)>,
}

enum Msg {
    /// (Liste, Ergebnis)
    List(String, Result<Vec<StoreApp>, String>),
    /// Pakete, die laut Suche schon da sind
    Have(Vec<String>),
    Info(StoreApp),
    Detail(String, Result<Box<Detail>, String>),
    Image(String, Image),
    /// (Container bereit, Flatpak da, installierte IDs)
    Status(bool, bool, Vec<String>),
    Done,
}

enum Load<T> {
    Busy,
    Ready(T),
    Failed(String),
}

/// Kategorien der Seitenleiste: (Flathub-Name, Überschrift, Symbol)
pub const CATS: [(&str, &str, Icon); 6] = [
    ("Game", "Spiele", Icon::Play),
    ("AudioVideo", "Musik & Video", Icon::Music),
    ("Graphics", "Kreativ", Icon::Image),
    ("Office", "Arbeiten", Icon::Doc),
    ("Network", "Internet", Icon::Cloud),
    ("Development", "Entwickeln", Icon::Cpu),
];

/// Bereiche auf „Entdecken“: (Liste, Überschrift, Seite für „Alle“)
const SHELVES: [(&str, &str, Option<u8>); 4] = [("popular", "Beliebt", None), ("cat:Game", "Spiele", Some(0)), ("recently-added", "Neu dabei", None), ("cat:Graphics", "Kreativ", Some(2))];

const ARCH_SHELVES: [(&str, &str, Option<u8>); 4] = [("arch:popular", "Beliebt", None), ("arch:cat:Game", "Spiele", Some(0)), ("arch:cat:AudioVideo", "Musik & Video", Some(1)), ("arch:cat:Graphics", "Kreativ", Some(2))];

/// „Beliebt“ bei Arch, die ersten wechseln sich als App des Tages ab
const ARCH_TOP: [&str; 14] = ["firefox", "vlc", "discord", "gimp", "obs-studio", "blender", "spotify", "lutris", "prismlauncher", "krita", "libreoffice-fresh", "code", "kdenlive", "retroarch"];

pub struct Store {
    /// Zeigt Arch-Pakete statt Flathub
    pub arch: bool,
    arch_apps: Vec<ArchApp>,
    /// Installierte Pakete ohne eigenes Fenster (aus Suche und Aufträgen)
    have: HashSet<String>,
    /// Wartet auf das Passwort
    pub ask: Option<Action>,
    lists: HashMap<String, Load<Vec<StoreApp>>>,
    /// Aktive Suche ("" = keine)
    query: String,
    images: HashMap<String, Rc<Image>>,
    tints: HashMap<String, Color>,
    asked: HashSet<String>,
    names: HashMap<String, StoreApp>,
    details: HashMap<String, Load<Box<Detail>>>,
    /// Offene App und die Scrollstelle, zu der „Zurück“ führt
    open: Option<(String, f32)>,
    shot: (f32, Option<Anim>),
    shot_max: f32,
    installed: Vec<String>,
    /// None = Status wird noch gelesen
    pub(crate) state: Option<(bool, bool)>,
    pending: usize,
    /// Seite gleitet herein: (Versatz, waagerecht?)
    slide: Option<(Anim, bool)>,
    glow: HashMap<String, Anim>,
    icons: Option<IconCache>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl Store {
    pub fn new() -> Store {
        let (tx, rx) = channel();
        Store {
            arch: false,
            arch_apps: Vec::new(),
            have: HashSet::new(),
            ask: None,
            lists: HashMap::new(),
            query: String::new(),
            images: HashMap::new(),
            tints: HashMap::new(),
            asked: HashSet::new(),
            names: HashMap::new(),
            details: HashMap::new(),
            open: None,
            shot: (0.0, None),
            shot_max: 0.0,
            installed: Vec::new(),
            state: None,
            pending: 0,
            slide: None,
            glow: HashMap::new(),
            icons: None,
            tx,
            rx,
        }
    }

    pub fn name_of(&self, id: &str) -> String {
        self.names.get(id).map(|a| a.name.clone()).unwrap_or_else(|| id.strip_prefix("arch:").unwrap_or_else(|| id.rsplit('.').next().unwrap_or(id)).to_string())
    }

    fn has(&self, id: &str) -> bool {
        match id.strip_prefix("arch:") {
            Some(p) => self.have.contains(p) || self.arch_apps.iter().any(|a| a.pkg == p),
            None => self.installed.iter().any(|i| i == id),
        }
    }

    /// Nach einem Auftrag: Paket ist da oder weg
    pub fn mark(&mut self, pkg: &str, on: bool) {
        if on {
            self.have.insert(pkg.into());
        } else {
            self.have.remove(pkg);
        }
        self.read_arch();
    }

    fn read_arch(&mut self) {
        self.arch_apps = arch_apps();
        for a in &self.arch_apps {
            let id = format!("arch:{}", a.pkg);
            let app = catalog().map(|x| x.1).find(|x| x.id == id).unwrap_or_else(|| StoreApp { name: a.name.clone(), summary: format!("Paket {}", a.pkg), icon: a.icon.clone(), id: id.clone(), ..Default::default() });
            self.names.entry(id).or_insert(app);
        }
    }

    /// Startbefehl einer installierten Arch-App
    pub fn exec(&self, id: &str) -> Option<String> {
        let p = id.strip_prefix("arch:")?;
        self.arch_apps.iter().find(|a| a.pkg == p).map(|a| a.exec.clone())
    }

    fn spawn(&mut self, f: impl FnOnce(&Sender<Msg>) + Send + 'static) {
        let tx = self.tx.clone();
        self.pending += 1;
        std::thread::spawn(move || {
            f(&tx);
            let _ = tx.send(Msg::Done);
        });
    }

    /// Liste laden, falls sie noch fehlt oder zuletzt scheiterte (`again`)
    fn want_list(&mut self, key: &str, again: bool) {
        match self.lists.get(key) {
            Some(Load::Failed(_)) if again => {}
            Some(_) => return,
            None => {}
        }
        if let Some(v) = arch_list(key) {
            for a in &v {
                self.names.insert(a.id.clone(), a.clone());
            }
            self.lists.insert(key.into(), Load::Ready(v));
            return;
        }
        self.lists.insert(key.into(), Load::Busy);
        let key = key.to_string();
        if let Some(q) = key.strip_prefix("arch:suche:").map(String::from) {
            let ready = matches!(self.state, Some((true, _)));
            self.spawn(move |tx| {
                let flat = std::thread::spawn({
                    let k = format!("suche:{q}");
                    move || net::list(&k).unwrap_or_default()
                });
                let r = if ready { arch_search(&q) } else { Ok(Vec::new()) };
                let flat = flat.join().unwrap_or_default();
                if let Ok(v) = &r {
                    let _ = tx.send(Msg::Have(v.iter().filter(|p| p.inst).map(|p| p.name.clone()).collect()));
                }
                let _ = tx.send(Msg::List(key, r.map(|v| arch_hits(&q, v, &flat))));
            });
            return;
        }
        self.spawn(move |tx| {
            let r = net::list(&key);
            let _ = tx.send(Msg::List(key, r));
        });
    }

    fn want_image(&mut self, url: &str) {
        if url.is_empty() || !self.asked.insert(url.into()) {
            return;
        }
        let url = url.to_string();
        self.spawn(move |tx| {
            if let Some(img) = (if url.starts_with('/') { std::fs::read(&url).map_err(|e| e.to_string()) } else { net::fetch(&url) }).ok().and_then(|d| lucent_ui::png::decode(&d)) {
                let _ = tx.send(Msg::Image(url, img));
            }
        });
    }

    fn get(&self, id: &str) -> StoreApp {
        self.names.get(id).cloned().unwrap_or_else(|| StoreApp { id: id.into(), name: self.name_of(id), ..Default::default() })
    }
}

/// Datei aus dem Netz (Vorschaubilder der Designs)
pub fn fetch(url: &str) -> Result<Vec<u8>, String> {
    net::fetch(url)
}

/// Pakete suchen (`lucent-box suche`): offizielle Quellen und AUR
fn arch_search(q: &str) -> Result<Vec<Pkg>, String> {
    let terms: Vec<&str> = q.split_whitespace().filter(|t| !t.starts_with('-')).collect();
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let o = Command::new(box_bin()).arg("suche").args(terms).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if !o.status.success() && o.stdout.is_empty() {
        let e = String::from_utf8_lossy(&o.stderr);
        return Err(e.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("Suche fehlgeschlagen").trim_start_matches("lucent-box: ").to_string());
    }
    Ok(parse_search(&o.stdout))
}

/// Kräftige Grundfarbe eines App-Symbols (für die große Karte)
fn tint(img: &Image) -> Color {
    let (mut r, mut g, mut b, mut n) = (0.0f32, 0.0f32, 0.0f32, 0.001f32);
    for p in img.px.iter().step_by(7) {
        let c = [(p >> 16 & 255) as f32, (p >> 8 & 255) as f32, (p & 255) as f32];
        let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
        // Bunte, deckende Punkte zählen, Grau und Rand kaum
        let w = (hi - lo) / 255.0 * ((p >> 24) as f32 / 255.0);
        r += c[0] * w;
        g += c[1] * w;
        b += c[2] * w;
        n += w;
    }
    if n < 2.0 {
        return Color::rgb(0x3A, 0x5B, 0xA0);
    }
    let c = Color::rgb((r / n) as u8, (g / n) as u8, (b / n) as u8);
    // Weiße Schrift muss darauf lesbar sein
    if c.luminance() > 0.45 { c.mix(Color::BLACK, 0.35) } else { c }
}

/// Beschreibung (HTML) in Absätze
fn paragraphs(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in html.replace("<li>", "<p>• ").split("<p>") {
        let t = strip_tags(part).split_whitespace().collect::<Vec<_>>().join(" ");
        if !t.is_empty() && t != "•" {
            out.push(t);
        }
    }
    out
}

fn count(n: f64) -> String {
    match n {
        n if n >= 1e6 => format!("{:.1} Mio.", n / 1e6).replace('.', ",").replace("Mio,", "Mio."),
        n if n >= 1e4 => format!("{:.0} Tsd.", n / 1e3),
        n => format!("{n:.0}"),
    }
}

fn megabytes(n: f64) -> String {
    if n >= 1e9 { format!("{:.1} GB", n / 1e9).replace('.', ",") } else { format!("{:.0} MB", (n / 1e6).max(1.0)) }
}

pub fn valid_flat_id(id: &str) -> bool {
    id.split('.').count() >= 2 && id.len() < 256 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Im Browser (wasm) gibt es keinen Store
#[cfg(target_arch = "wasm32")]
mod net {
    use super::*;
    pub fn fetch(_: &str) -> Result<Vec<u8>, String> {
        Err("nicht verfügbar".into())
    }
    pub fn list(_: &str) -> Result<Vec<StoreApp>, String> {
        Err("nicht verfügbar".into())
    }
    pub fn detail(_: &str) -> Result<Detail, String> {
        Err("nicht verfügbar".into())
    }
    pub fn info(_: &str) -> Option<StoreApp> {
        None
    }
    pub fn arch(_: &StoreApp) -> Result<Detail, String> {
        Err("nicht verfügbar".into())
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod net {
    use super::*;
    use lucent_ui::json::Json;
    use std::io::Read;

    const BASE: &str = "https://flathub.org/api/v2";
    const AGENT: (&str, &str) = ("user-agent", "VitreOS (Store)");

    fn roots() -> lucent_crypto::x509::Roots {
        lucent_crypto::x509::Roots::load(&std::env::var("SSL_CERT_FILE").unwrap_or_else(|_| lucent_fetch::ROOTS.into()))
    }

    pub fn fetch(url: &str) -> Result<Vec<u8>, String> {
        let (_, b) = lucent_fetch::get_with(url, &roots(), &[AGENT])?;
        let mut d = Vec::new();
        b.take(24 << 20).read_to_end(&mut d).map_err(|e| e.to_string())?;
        Ok(d)
    }

    fn json(url: &str) -> Result<Json, String> {
        Json::parse(&String::from_utf8_lossy(&fetch(url)?))
    }

    fn https(j: &Json, k: &str) -> String {
        j.str(k).filter(|u| u.starts_with("https://")).unwrap_or("").to_string()
    }

    fn app(j: &Json) -> Option<StoreApp> {
        let id = j.str("app_id").or_else(|| j.str("id"))?.to_string();
        valid_flat_id(&id).then(|| StoreApp {
            name: j.str("name").unwrap_or(&id).to_string(),
            summary: j.str("summary").unwrap_or("").to_string(),
            icon: https(j, "icon"),
            developer: j.str("developer_name").unwrap_or("").to_string(),
            flat: String::new(),
            id,
        })
    }

    /// „popular“, „recently-added“, „cat:Game“ oder „suche:gimp“
    pub fn list(key: &str) -> Result<Vec<StoreApp>, String> {
        let j = if let Some(q) = key.strip_prefix("suche:") {
            let body = Json::obj(vec![("query", Json::s(q))]).dump();
            let b = lucent_fetch::post(&format!("{BASE}/search?locale=de"), &roots(), &[AGENT, ("content-type", "application/json")], body.as_bytes()).map_err(|(c, e)| if c > 0 { format!("Flathub antwortet mit {c}") } else { e })?;
            let mut d = Vec::new();
            b.take(24 << 20).read_to_end(&mut d).map_err(|e| e.to_string())?;
            Json::parse(&String::from_utf8_lossy(&d))?
        } else {
            let path = key.strip_prefix("cat:").map(|c| format!("category/{c}")).unwrap_or(key.into());
            json(&format!("{BASE}/collection/{path}?page=1&per_page=48&locale=de"))?
        };
        Ok(j.get("hits").map(|h| h.arr().iter().filter_map(app).collect()).unwrap_or_default())
    }

    /// Name und Symbol einer installierten App
    pub fn info(id: &str) -> Option<StoreApp> {
        app(&json(&format!("{BASE}/appstream/{id}?locale=de")).ok()?)
    }

    /// Angaben zu einem Arch-Paket: archlinux.org oder AUR, Text und Bilder von Flathub
    pub fn arch(a: &StoreApp) -> Result<Detail, String> {
        let pkg = a.id.strip_prefix("arch:").unwrap_or(&a.id);
        let esc: String = pkg.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        let flat = std::thread::spawn({
            let f = a.flat.clone();
            move || if f.is_empty() { None } else { detail(&f).ok() }
        });
        let first = |j: Result<Json, String>| j.map(|j| j.get("results").and_then(|r| r.arr().first().cloned()));
        let list = |j: &Json, k: &str| j.get(k).map(|l| l.arr()).unwrap_or_default().iter().filter_map(|x| if let Json::Str(s) = x { Some(s.clone()) } else { None }).collect::<Vec<_>>().join(", ");
        let num = |j: &Json, k: &str| if let Some(Json::Num(n)) = j.get(k) { Some(*n) } else { None };
        let repo = first(json(&format!("https://archlinux.org/packages/search/json/?name={esc}")));
        let aur = if matches!(repo, Ok(Some(_))) { Ok(None) } else { first(json(&format!("https://aur.archlinux.org/rpc/v5/info?arg[]={esc}"))) };
        let mut d = flat.join().ok().flatten().unwrap_or_default();
        d.app = a.clone();
        let (text, url);
        if let Ok(Some(j)) = &repo {
            d.license = list(j, "licenses");
            d.facts = vec![("QUELLE", format!("Arch · {}", j.str("repo").unwrap_or("extra"))), ("GRÖSSE", num(j, "compressed_size").map(megabytes).unwrap_or("–".into())), ("VERSION", j.str("pkgver").unwrap_or("–").into()), ("AKTUALISIERT", day(j.str("last_update").unwrap_or("")))];
            (text, url) = (j.str("pkgdesc").unwrap_or("").to_string(), j.str("url").unwrap_or("").to_string());
        } else if let Ok(Some(j)) = &aur {
            d.license = list(j, "License");
            let ver = j.str("Version").unwrap_or("–");
            let ver = ver.split_once(':').map_or(ver, |x| x.1).rsplit_once('-').map_or(ver, |x| x.0);
            d.facts = vec![("QUELLE", "AUR".into()), ("STIMMEN", num(j, "NumVotes").map(count).unwrap_or("–".into())), ("VERSION", ver.into()), ("BETREUT VON", j.str("Maintainer").unwrap_or("niemandem").into())];
            (text, url) = (j.str("Description").unwrap_or("").to_string(), j.str("URL").unwrap_or("").to_string());
            d.text.push("Dieses Paket kommt aus dem AUR: Nutzer von Arch pflegen es, nicht Arch selbst.".into());
        } else {
            return Err(repo.err().or(aur.err()).unwrap_or("Arch kennt dieses Paket nicht".into()));
        }
        if a.flat.is_empty() || d.text.len() < 2 {
            d.text.insert(0, text);
        }
        if !url.is_empty() {
            d.text.push(url);
        }
        Ok(d)
    }

    /// „2026-12-16T…“ → „16.12.2026“
    fn day(s: &str) -> String {
        let p: Vec<&str> = s.get(..10).unwrap_or("").split('-').collect();
        if let [y, m, d] = p[..] { format!("{d}.{m}.{y}") } else { "–".into() }
    }

    pub fn detail(id: &str) -> Result<Detail, String> {
        let num = |j: &Json, k: &str| match j.get(k) {
            Some(Json::Num(n)) => Some(*n),
            _ => None,
        };
        let j = json(&format!("{BASE}/appstream/{id}?locale=de"))?;
        let mut d = Detail { app: app(&j).ok_or("Flathub kennt diese App nicht")?, license: j.str("project_license").unwrap_or("").into(), text: paragraphs(j.str("description").unwrap_or("")), ..Default::default() };
        if let Some(r) = j.get("releases").and_then(|r| r.arr().first()) {
            d.version = r.str("version").unwrap_or("").into();
        }
        for s in j.get("screenshots").map(|s| s.arr()).unwrap_or_default().iter().take(8) {
            let dim = |x: &Json, k: &str| x.str(k).and_then(|v| v.parse::<f32>().ok()).filter(|v| *v >= 1.0);
            let sizes: Vec<_> = s.get("sizes").map(|s| s.arr()).unwrap_or_default().iter().filter_map(|x| Some((https(x, "src"), dim(x, "width")?, dim(x, "height")?))).filter(|x| !x.0.is_empty()).collect();
            // Kleinste Fassung, die in der Höhe noch scharf ist
            let best = sizes.iter().filter(|x| x.2 >= 300.0).min_by(|a, b| a.2.total_cmp(&b.2)).or(sizes.iter().max_by(|a, b| a.2.total_cmp(&b.2)));
            d.shots.extend(best.cloned());
        }
        if let Ok(s) = json(&format!("{BASE}/summary/{id}")) {
            d.size = num(&s, "download_size");
        }
        if let Ok(s) = json(&format!("{BASE}/stats/{id}")) {
            d.installs = num(&s, "installs_last_month");
        }
        Ok(d)
    }
}

impl App {
    pub fn store_busy(&self) -> bool {
        self.store.pending > 0
    }

    pub fn on_store(&self) -> bool {
        matches!(self.page, Page::Store | Page::StoreCat(_) | Page::StoreInstalled | Page::StoreIcons | Page::StoreDesigns)
    }

    pub fn store_key(&self) -> String {
        let k = match self.page {
            _ if !self.store.query.is_empty() => format!("suche:{}", self.store.query),
            Page::StoreCat(c) => format!("cat:{}", CATS[c as usize].0),
            _ => "popular".into(),
        };
        if self.store.arch { format!("arch:{k}") } else { k }
    }

    /// Umschalten zwischen Flathub und Arch, die Seite bleibt dieselbe
    pub fn store_source(&mut self, arch: bool) {
        if self.store.arch == arch {
            return;
        }
        self.store.arch = arch;
        self.store.open = None;
        self.store_cancel();
        self.glide.set(0.0);
        self.store_slide(if arch { 60.0 } else { -60.0 }, true);
        self.store_open();
    }

    /// Passwortfrage schließen
    pub fn store_cancel(&mut self) {
        if self.store.ask.take().is_some() {
            wipe(&mut self.fields[4]);
            self.focus_field = None;
        }
    }

    /// Auftrag starten; Arch-Pakete brauchen das Passwort, falls eins gesetzt ist
    pub fn store_start(&mut self, a: Action) {
        if self.on_store() && self.has_pw == Some(true) && self.fields[4].is_empty() && matches!(a, Action::Install(_) | Action::Remove(_) | Action::ArchUpdate) {
            self.store.ask = Some(a);
            self.status = None;
            self.focus_field = Some(4);
            // Die Frage steht oben
            self.glide.set(0.0);
            self.dirty = true;
            return;
        }
        self.store.ask = None;
        self.start(a);
    }

    /// Status (Container, Flatpak, installierte Apps) neu lesen und die Listen der Seite laden
    pub fn store_open(&mut self) {
        self.store.read_arch();
        self.store.spawn(|tx| {
            let out = Command::new(box_bin()).args(["flathub", "status"]).stdin(Stdio::null()).stderr(Stdio::null()).output();
            let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
            let (mut c, mut f, mut ids) = (false, false, Vec::new());
            for l in text.lines() {
                match l.split_once('=') {
                    Some(("container", v)) => c = v == "ja",
                    Some(("flatpak", v)) => f = v == "ja",
                    Some(("app", v)) if valid_flat_id(v) => ids.push(v.to_string()),
                    _ => {}
                }
            }
            let _ = tx.send(Msg::Status(c, f, ids));
        });
        self.store_lists(true);
    }

    fn store_lists(&mut self, again: bool) {
        match self.page {
            Page::StoreInstalled | Page::StoreIcons | Page::StoreDesigns => {}
            Page::Store if self.store.query.is_empty() => (if self.store.arch { ARCH_SHELVES } else { SHELVES }).iter().for_each(|s| self.store.want_list(s.0, again)),
            _ => {
                let k = self.store_key();
                self.store.want_list(&k, again);
            }
        }
    }

    /// Seitenwechsel: offene App und Suche schließen. true, wenn es etwas zu schließen gab
    pub fn store_leave(&mut self) -> bool {
        self.store_cancel();
        let had = self.store.open.take().is_some() | !std::mem::take(&mut self.store.query).is_empty();
        self.store_slide(14.0, false);
        had
    }

    fn store_slide(&mut self, from: f32, side: bool) {
        if self.settings.bool("anim.enabled") {
            self.store.slide = Some((Anim::new(from, 0.0, 0.0, ticks(), 380, anim::PIXEL), side));
        }
        self.dirty = true;
    }

    pub fn store_search(&mut self) {
        self.store.query = self.fields[9].trim().to_string();
        self.store.open = None;
        if self.page == Page::StoreInstalled {
            self.page = Page::Store;
        }
        self.glide.set(0.0);
        self.store_slide(14.0, false);
        self.store_lists(true);
    }

    pub fn store_action(&mut self, a: Action) {
        match a {
            Action::StoreShow(id) => {
                if !matches!(self.store.details.get(&id), Some(Load::Ready(_) | Load::Busy)) {
                    self.store.details.insert(id.clone(), Load::Busy);
                    let i = id.clone();
                    let app = self.store.get(&id);
                    self.store.spawn(move |tx| {
                        let r = if i.starts_with("arch:") { net::arch(&app) } else { net::detail(&i) }.map(Box::new);
                        let _ = tx.send(Msg::Detail(i, r));
                    });
                }
                self.store.open = Some((id, self.scroll));
                self.store.shot = (0.0, None);
                self.focus_field = None;
                self.glide.set(0.0);
                self.store_slide(60.0, true);
            }
            Action::StoreBack => {
                if let Some((_, at)) = self.store.open.take() {
                    self.glide.set(at);
                    self.store_slide(-60.0, true);
                }
            }
            Action::StoreShot(d) => {
                let to = (self.store.shot.0 + d as f32).clamp(0.0, self.store.shot_max);
                let now = ticks();
                let ms = if self.settings.bool("anim.enabled") { 420 } else { 0 };
                let mut a = self.store.shot.1.unwrap_or(Anim::fixed(self.store.shot.0));
                a.go(to, now, ms, anim::PIXEL);
                self.store.shot = (to, Some(a));
            }
            _ => {}
        }
        self.dirty = true;
    }

    /// „Zurück“ über Escape
    pub fn store_escape(&mut self) -> bool {
        if self.on_store() && self.store.open.is_some() {
            self.store_action(Action::StoreBack);
            return true;
        }
        false
    }

    pub fn poll_store(&mut self) {
        while let Ok(m) = self.store.rx.try_recv() {
            self.dirty = true;
            match m {
                Msg::List(key, r) => {
                    if let Ok(v) = &r {
                        for a in v {
                            self.store.names.insert(a.id.clone(), a.clone());
                        }
                    }
                    self.store.lists.insert(key, r.map_or_else(Load::Failed, Load::Ready));
                }
                Msg::Have(v) => self.store.have.extend(v),
                Msg::Info(a) => {
                    self.store.names.insert(a.id.clone(), a);
                }
                Msg::Detail(id, r) => {
                    if let Ok(d) = &r {
                        self.store.names.insert(id.clone(), d.app.clone());
                        for s in &d.shots {
                            self.store.want_image(&s.0);
                        }
                    }
                    self.store.details.insert(id, r.map_or_else(Load::Failed, Load::Ready));
                }
                Msg::Image(url, img) => {
                    self.store.tints.insert(url.clone(), tint(&img));
                    self.store.images.insert(url, Rc::new(img));
                }
                Msg::Status(c, f, ids) => {
                    // Eine Suche vor dem ersten Status kannte den Container noch nicht
                    if c && self.store.state.is_none_or(|s| !s.0) {
                        self.store.lists.retain(|k, _| !k.starts_with("arch:suche:"));
                    }
                    self.store.state = Some((c, f));
                    self.store_lists(false);
                    for id in &ids {
                        if !self.store.names.contains_key(id) && self.store.asked.insert(format!("info:{id}")) {
                            let id = id.clone();
                            self.store.spawn(move |tx| {
                                if let Some(a) = net::info(&id) {
                                    let _ = tx.send(Msg::Info(a));
                                }
                            });
                        }
                    }
                    self.store.installed = ids;
                }
                Msg::Done => self.store.pending = self.store.pending.saturating_sub(1),
            }
        }
    }

    // ------------------------------------------------------------ Zeichnen

    pub(crate) fn cut(&self, s: &str, px: f32, w: f32, bold: bool) -> String {
        let f = if bold { self.bold.as_ref().or(self.regular.as_ref()) } else { self.regular.as_ref() };
        f.map(|f| f.ellipsize(s, px, w)).unwrap_or_else(|| s.to_string())
    }

    pub(crate) fn wrap(&self, t: &str, px: f32, w: f32) -> Vec<String> {
        let mut out = vec![String::new()];
        for wd in t.split(' ') {
            let last = out.last_mut().unwrap();
            let cand = if last.is_empty() { wd.to_string() } else { format!("{last} {wd}") };
            if !last.is_empty() && self.measure(&cand, px, false) > w {
                out.push(wd.to_string());
            } else {
                *last = cand;
            }
        }
        out
    }

    pub fn store_icon(&mut self, cv: &mut Sc, icon: Icon, x: f32, y: f32, size: f32, c: Color) {
        let k = cv.k;
        let cache = self.store.icons.get_or_insert_with(IconCache::new);
        cache.draw(&mut cv.cv, icon, (x * k).round() as i32, (y * k).round() as i32, (size * k).round() as i32, c);
    }

    /// Symbol einer App; bis es da ist, der Anfangsbuchstabe auf einer Kachel
    fn app_icon(&mut self, cv: &mut Sc, a: &StoreApp, x: f32, y: f32, s: f32, pal: &Palette) {
        self.store.want_image(&a.icon);
        if let Some(img) = self.store.images.get(&a.icon).cloned() {
            cv.draw_image_scaled(&img, Rect::new(x.round() as i32, y.round() as i32, s as i32, s as i32), 1.0);
            return;
        }
        cv.fill_rrect_f(x, y, s, s, s * 0.23, &Paint::Solid(pal.hover), true);
        let l: String = a.name.chars().take(1).flat_map(char::to_uppercase).collect();
        let px = s * 0.42;
        let tw = self.measure(&l, px, true);
        self.text(cv, x + (s - tw) / 2.0, y + s / 2.0 + px * 0.36, &l, px, pal.text_dim, true);
    }

    pub(crate) fn glow(&mut self, key: &str, on: bool) -> f32 {
        let now = ticks();
        let ms = if self.settings.bool("anim.enabled") { 220 } else { 0 };
        let to = on as u8 as f32;
        if !on && !self.store.glow.contains_key(key) {
            return 0.0;
        }
        let a = self.store.glow.entry(key.into()).or_insert(Anim::fixed(0.0));
        if a.to != to {
            a.go(to, now, ms, anim::FLUID);
        }
        let (v, run) = (a.value(now), a.running(now));
        if !run && !on {
            self.store.glow.remove(key);
        }
        self.dirty |= run;
        v.clamp(0.0, 1.0)
    }

    /// Runder Knopf wie im App Store, rechtsbündig bis `right`; gibt die Breite zurück
    pub(crate) fn pill(&mut self, cv: &mut Sc, right: f32, cy: f32, label: &str, act: Option<Action>, strong: bool, pal: &Palette) -> f32 {
        let tw = self.measure(label, 12.5, true);
        let (bw, bh) = (tw + 28.0, 28.0);
        let x = right - bw;
        let i = act.map(|a| self.add_action(a));
        let hov = i.is_some() && self.hover == i.map(Hit::Act);
        let g = self.glow(&format!("k{}:{label}", i.map(|i| i as i32).unwrap_or(-1)), hov);
        let (bg, fg) = match (i.is_some(), strong) {
            (false, _) => (pal.hover.mul_alpha(0.6), pal.text_dim),
            (_, true) => (pal.accent.mix(Color::WHITE, 0.14 * g), Color::WHITE),
            _ => (pal.hover.mix(pal.accent, g), pal.accent.mix(pal.text, 0.45).mix(Color::WHITE, g)),
        };
        cv.fill_rrect_f(x, cy - bh / 2.0, bw, bh, bh / 2.0, &Paint::Solid(bg), false);
        self.text(cv, x + 14.0, cy + 4.5, label, 12.5, fg, true);
        if let Some(i) = i {
            self.hits.push((Rect::new(x as i32, (cy - bh / 2.0) as i32, bw as i32, bh as i32), Hit::Act(i)));
        }
        bw
    }

    /// Passender Knopf zu einer App: Laden, Lädt …, Öffnen
    fn app_pill(&mut self, cv: &mut Sc, right: f32, cy: f32, id: &str, strong: bool, pal: &Palette) -> f32 {
        let pkg = id.strip_prefix("arch:");
        let ready = matches!(self.store.state, Some((true, f)) if f || pkg.is_some());
        let mine = match self.job.as_ref().map(|j| &j.action) {
            Some(Action::FlatInstall(i) | Action::FlatRemove(i)) => i == id,
            Some(Action::Install(p) | Action::Remove(p)) => Some(p.as_str()) == pkg,
            _ => false,
        };
        let (label, act) = if mine {
            ("Läuft …", None)
        } else if self.store.has(id) {
            // Pakete ohne Fenster (Werkzeuge fürs Terminal) lassen sich nicht öffnen
            if pkg.is_some() && self.store.exec(id).is_none() { ("Installiert", None) } else { ("Öffnen", Some(Action::FlatRun(id.into()))) }
        } else {
            ("Laden", (ready && self.job.is_none()).then(|| pkg.map_or_else(|| Action::FlatInstall(id.into()), |p| Action::Install(p.into()))))
        };
        self.pill(cv, right, cy, label, act, strong, pal)
    }

    /// Beschriftung im Ruhezustand (für die Breite linksbündiger Knöpfe)
    fn pill_label(&self, id: &str) -> &'static str {
        match self.store.has(id) {
            true if id.starts_with("arch:") && self.store.exec(id).is_none() => "Installiert",
            true => "Öffnen",
            false => "Laden",
        }
    }

    /// Zeile mit Symbol, Name, Beschreibung und Knopf
    fn store_cell(&mut self, cv: &mut Sc, r: Rect, id: &str, pal: &Palette) {
        let a = self.store.get(id);
        let (x, y, w, h) = (r.x as f32, r.y as f32, r.w as f32, r.h as f32);
        let bw = self.app_pill(cv, x + w - 10.0, y + h / 2.0, id, false, pal);
        let i = self.add_action(Action::StoreShow(id.into()));
        let g = self.glow(&format!("z{i}"), self.hover == Some(Hit::Act(i)));
        if g > 0.0 {
            // Unter dem Knopf liegt schon seine Farbe: nur den Rand aufhellen
            cv.stroke_rrect(r, 14.0, 1.5, &Paint::Solid(pal.accent.with_alpha(0.55 * g)), true);
        }
        self.app_icon(cv, &a, x + 10.0, y + (h - 48.0) / 2.0, 48.0, pal);
        let tw = w - 48.0 - 34.0 - bw - 10.0;
        let (n, s) = (self.cut(&a.name, 13.5, tw, true), self.cut(if a.summary.is_empty() { a.id.trim_start_matches("arch:") } else { &a.summary }, 11.5, tw, false));
        self.text(cv, x + 70.0, y + h / 2.0 - 4.0, &n, 13.5, pal.text, true);
        self.text(cv, x + 70.0, y + h / 2.0 + 14.0, &s, 11.5, pal.text_dim, false);
        self.hits.push((r, Hit::Act(i)));
    }

    /// Raster aus Zeilen auf einer Karte; gibt die Höhe zurück
    fn store_grid(&mut self, cv: &mut Sc, x0: f32, cw: f32, y: f32, ids: &[String], pal: &Palette) -> f32 {
        let gap = 10.0;
        let cols = ((cw + gap) / (285.0 + gap)).floor().max(1.0);
        let (w, h) = ((cw - gap * (cols - 1.0)) / cols, 70.0);
        for (i, id) in ids.iter().enumerate() {
            let (cx, cy) = (x0 + (i % cols as usize) as f32 * (w + gap), y + (i / cols as usize) as f32 * (h + gap));
            // Unsichtbares weder zeichnen noch laden
            if cy + h < -200.0 || cy > self.store_h(cv) + 200.0 {
                continue;
            }
            let r = Rect::new(cx.round() as i32, cy.round() as i32, w as i32, h as i32);
            cv.fill_rrect(r, 14.0, &Paint::Solid(pal.card), true);
            self.store_cell(cv, r, id, pal);
        }
        ids.len().div_ceil(cols as usize) as f32 * (h + gap)
    }

    pub(crate) fn store_h(&self, cv: &Sc) -> f32 {
        cv.cv.bounds().h as f32 / cv.k
    }

    /// Große Karte in der Farbe des App-Symbols
    fn store_hero(&mut self, cv: &mut Sc, x0: f32, cw: f32, y: f32, id: &str, over: &str, pal: &Palette) -> f32 {
        let a = self.store.get(id);
        let h = 190.0;
        let base = self.store.tints.get(&a.icon).copied().unwrap_or(pal.accent);
        let grad = Paint::VGradient(vec![(0.0, base.mix(Color::WHITE, 0.10)), (1.0, base.mix(Color::BLACK, 0.38))]);
        cv.fill_rrect_f(x0, y, cw, h, 20.0, &grad, true);
        cv.stroke_rrect(Rect::new(x0 as i32, y as i32, cw as i32, h as i32), 20.0, 1.0, &Paint::Solid(Color::WHITE.with_alpha(0.18)), true);
        let white = Color::WHITE;
        let tw = cw - 24.0 - 190.0;
        self.text(cv, x0 + 24.0, y + 34.0, over, 11.5, white.with_alpha(0.75), true);
        let n = self.cut(&a.name, 27.0, tw, true);
        self.text(cv, x0 + 24.0, y + 68.0, &n, 27.0, white, true);
        let mut ty = y + 92.0;
        for l in self.wrap(&a.summary, 13.5, tw).iter().take(2) {
            self.text(cv, x0 + 24.0, ty, l, 13.5, white.with_alpha(0.85), false);
            ty += 19.0;
        }
        // Knopf linksbündig: Breite zuerst messen
        let label = self.pill_label(id);
        let right = x0 + 24.0 + self.measure(label, 12.5, true) + 28.0;
        self.app_pill(cv, right, y + h - 32.0, id, true, pal);
        cv.fill_rrect_f(x0 + cw - 166.0, y + 24.0, 142.0, 142.0, 32.0, &Paint::Solid(white.with_alpha(0.14)), true);
        self.app_icon(cv, &a, x0 + cw - 151.0, y + 39.0, 112.0, pal);
        let i = self.add_action(Action::StoreShow(id.into()));
        self.hits.push((Rect::new(x0 as i32, y as i32, cw as i32, h as i32), Hit::Act(i)));
        h
    }

    /// Laufender Auftrag, Einrichtung; gibt die neue y-Stelle zurück
    pub(crate) fn store_notes(&mut self, cv: &mut Sc, x0: f32, cw: f32, mut y: f32, pal: &Palette) -> f32 {
        let mut rows = self.job_rows();
        match self.store.state {
            Some((false, _)) => {
                let i = self.add_action(Action::Setup);
                rows.push(row2("Einmal einrichten", "Apps laufen in einem Arch-Container, lädt etwa 1 GB", Ctl::Act("Einrichten".into(), i)));
            }
            Some((true, false)) if !self.store.arch => {
                let i = self.add_action(Action::FlatSetup);
                rows.push(row2("Flathub einrichten", "Einmalig, danach geht alles ohne Passwort", Ctl::Act("Einrichten".into(), i)));
                if self.has_pw == Some(true) {
                    rows.push(row("Dein Passwort", Ctl::Field(4)));
                }
            }
            _ => {}
        }
        if let Some(a) = &self.store.ask {
            let what = match a {
                Action::Install(p) => format!("Zum Installieren von {}", self.store.name_of(&format!("arch:{p}"))),
                Action::Remove(p) => format!("Zum Entfernen von {}", self.store.name_of(&format!("arch:{p}"))),
                _ => "Zum Aktualisieren".into(),
            };
            rows.push(row2("Dein Passwort", format!("{what}, dann Eingabe"), Ctl::Field(4)));
        }
        for r in rows {
            cv.fill_rrect_f(x0, y, cw, 50.0, 14.0, &Paint::Solid(pal.card), true);
            if r.sub.is_empty() {
                self.text(cv, x0 + 16.0, y + 30.0, &r.label, 13.5, pal.text, true);
            } else {
                let s = self.cut(&r.sub, 11.5, cw - 190.0, false);
                self.text(cv, x0 + 16.0, y + 22.0, &r.label, 13.5, pal.text, true);
                self.text(cv, x0 + 16.0, y + 39.0, &s, 11.5, pal.text_dim, false);
            }
            self.control(cv, &r.ctl, x0 + cw - 14.0, y + 25.0, pal);
            y += 58.0;
        }
        if self.job.is_some() {
            // Läuft etwas, wandert ein Licht am unteren Rand hin und her
            let t = (ticks() % 2400) as f32 / 2400.0;
            let p = 0.5 - 0.5 * (t * std::f32::consts::TAU).cos();
            cv.fill_rrect_f(x0 + 14.0 + (cw - 28.0 - 90.0) * p, y - 12.0, 90.0, 2.5, 1.2, &Paint::Solid(pal.accent), false);
            self.dirty = true;
        }
        y
    }

    pub fn draw_store(&mut self, cv: &mut Sc, x0: f32, cw: f32, mut y: f32, pal: &Palette) -> f32 {
        let now = ticks();
        let (mut dx, mut dy) = (0.0, 0.0);
        if let Some((a, side)) = self.store.slide {
            *(if side { &mut dx } else { &mut dy }) = a.value(now);
            if a.running(now) {
                self.dirty = true;
            } else {
                self.store.slide = None;
            }
        }
        let x0 = x0 + dx;
        y += dy;
        if let Some((id, _)) = self.store.open.clone() {
            return self.draw_app(cv, x0, cw, y, &id, pal);
        }
        if matches!(self.page, Page::StoreIcons | Page::StoreDesigns) {
            return self.draw_design_store(cv, x0, cw, y, self.page == Page::StoreIcons, pal);
        }
        let title = match self.page {
            _ if !self.store.query.is_empty() => format!("„{}“", self.store.query),
            Page::StoreCat(c) => CATS[c as usize].1.into(),
            Page::StoreInstalled => "Installiert".into(),
            _ => "Entdecken".to_string(),
        };
        let t = self.cut(&title, 25.0, cw - 260.0, true);
        self.text(cv, x0 + 2.0, y + 32.0, &t, 25.0, pal.text, true);
        self.control(cv, &Ctl::Input(9, if self.store.arch { "Arch-Pakete und AUR suchen" } else { "Apps und Spiele suchen" }), x0 + cw, y + 23.0, pal);
        y += 56.0;
        y = self.store_notes(cv, x0, cw, y, pal);

        if self.page == Page::StoreInstalled && self.store.query.is_empty() {
            let ids: Vec<String> = if self.store.arch { self.store.arch_apps.iter().map(|a| format!("arch:{}", a.pkg)).collect() } else { self.store.installed.clone() };
            if ids.is_empty() {
                let t = if self.store.state.is_none() { "Wird geprüft …" } else { "Noch keine Apps installiert" };
                self.text(cv, x0 + 4.0, y + 26.0, t, 13.5, pal.text_dim, false);
                return y + 40.0;
            }
            self.text(cv, x0 + 4.0, y + 19.0, &format!("{} Apps", ids.len()), 13.0, pal.text_dim, false);
            let act = self.job.is_none().then_some(if self.store.arch { Action::ArchUpdate } else { Action::FlatUpdate });
            self.pill(cv, x0 + cw, y + 14.0, "Alle aktualisieren", act, false, pal);
            y += 40.0;
            return y + self.store_grid(cv, x0, cw, y, &ids, pal);
        }

        if self.page == Page::Store && self.store.query.is_empty() {
            let mut shown = HashSet::new();
            for (n, (key, title, all)) in (if self.store.arch { ARCH_SHELVES } else { SHELVES }).into_iter().enumerate() {
                let Some(ids) = self.store_ids(key) else {
                    if n == 0 {
                        return self.store_wait(cv, x0, cw, y, key, pal);
                    }
                    continue;
                };
                let mut ids: Vec<String> = ids.into_iter().filter(|i| shown.insert(i.clone())).collect();
                if n == 0 && !ids.is_empty() {
                    // Jeden Tag steht etwas anderes oben
                    let day = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 86400).unwrap_or(0) as usize;
                    let id = ids.remove(day % ids.len().min(12));
                    y += self.store_hero(cv, x0, cw, y, &id, "APP DES TAGES", pal) + 14.0;
                }
                self.text(cv, x0 + 2.0, y + 24.0, title, 18.0, pal.text, true);
                if let Some(c) = all {
                    let tw = self.measure("Alle", 13.0, true);
                    let r = Rect::new((x0 + cw - tw - 16.0) as i32, (y + 6.0) as i32, tw as i32 + 16, 26);
                    let hov = self.hover == Some(Hit::Nav(Page::StoreCat(c)));
                    self.text(cv, x0 + cw - tw - 4.0, y + 23.0, "Alle", 13.0, if hov { pal.accent.mix(Color::WHITE, 0.3) } else { pal.accent }, true);
                    self.hits.push((r, Hit::Nav(Page::StoreCat(c))));
                }
                y += 38.0;
                ids.truncate(6);
                y += self.store_grid(cv, x0, cw, y, &ids, pal) + 8.0;
            }
            return y;
        }

        let key = self.store_key();
        let Some(mut ids) = self.store_ids(&key) else { return self.store_wait(cv, x0, cw, y, &key, pal) };
        if ids.is_empty() {
            self.text(cv, x0 + 4.0, y + 26.0, "Nichts gefunden", 13.5, pal.text_dim, false);
            return y + 40.0;
        }
        if self.store.query.is_empty() {
            let id = ids.remove(0);
            y += self.store_hero(cv, x0, cw, y, &id, if self.store.arch { "EMPFOHLEN" } else { "AM BELIEBTESTEN" }, pal) + 14.0;
        }
        y + self.store_grid(cv, x0, cw, y, &ids, pal)
    }

    fn store_ids(&self, key: &str) -> Option<Vec<String>> {
        match self.store.lists.get(key) {
            Some(Load::Ready(v)) => Some(v.iter().map(|a| a.id.clone()).collect()),
            _ => None,
        }
    }

    /// Platzhalter beim Laden oder die Fehlermeldung
    fn store_wait(&mut self, cv: &mut Sc, x0: f32, cw: f32, y: f32, key: &str, pal: &Palette) -> f32 {
        if let Some(Load::Failed(e)) = self.store.lists.get(key) {
            let e = self.cut(&e.clone(), 12.5, cw - 10.0, false);
            self.text(cv, x0 + 4.0, y + 26.0, if self.store.arch { "Suche nicht möglich" } else { "Flathub ist gerade nicht erreichbar" }, 15.0, pal.text, true);
            self.text(cv, x0 + 4.0, y + 48.0, &e, 12.5, pal.text_dim, false);
            return y + 70.0;
        }
        // Sanft atmende Flächen, wo gleich Apps stehen
        let a = 0.55 + 0.25 * (ticks() as f32 / 420.0).sin();
        cv.fill_rrect_f(x0, y, cw, 190.0, 20.0, &Paint::Solid(pal.card.mul_alpha(a)), true);
        for i in 0..6 {
            let w = (cw - 10.0) / 2.0;
            cv.fill_rrect_f(x0 + (i % 2) as f32 * (w + 10.0), y + 242.0 + (i / 2) as f32 * 80.0, w, 70.0, 14.0, &Paint::Solid(pal.card.mul_alpha(a)), true);
        }
        self.dirty = true;
        y + 482.0
    }

    /// Seite einer App
    fn draw_app(&mut self, cv: &mut Sc, x0: f32, cw: f32, mut y: f32, id: &str, pal: &Palette) -> f32 {
        let i = self.add_action(Action::StoreBack);
        let hov = self.hover == Some(Hit::Act(i));
        let c = if hov { pal.accent.mix(Color::WHITE, 0.3) } else { pal.accent };
        self.store_icon(cv, Icon::Back, x0 - 4.0, y + 10.0, 20.0, c);
        self.text(cv, x0 + 18.0, y + 25.0, "Zurück", 13.5, c, true);
        self.hits.push((Rect::new(x0 as i32 - 6, y as i32 + 4, 90, 32), Hit::Act(i)));
        y += 48.0;
        y = self.store_notes(cv, x0, cw, y, pal);
        let a = self.store.get(id);
        let d = match self.store.details.get(id) {
            Some(Load::Ready(d)) => Some((**d).clone()),
            _ => None,
        };
        self.app_icon(cv, &a, x0 + 2.0, y, 104.0, pal);
        let tw = cw - 130.0;
        let n = self.cut(&a.name, 25.0, tw, true);
        self.text(cv, x0 + 124.0, y + 26.0, &n, 25.0, pal.text, true);
        let s = self.cut(&a.summary, 13.5, tw, false);
        self.text(cv, x0 + 124.0, y + 48.0, &s, 13.5, pal.text_dim, false);
        let inst = self.store.has(id);
        let busy = self.job.is_some();
        let label = self.pill_label(id);
        let right = x0 + 124.0 + self.measure(label, 12.5, true) + 28.0;
        self.app_pill(cv, right, y + 82.0, id, true, pal);
        if inst {
            let r = right + 10.0 + self.measure("Entfernen", 12.5, true) + 28.0;
            self.pill(cv, r, y + 82.0, "Entfernen", (!busy).then(|| id.strip_prefix("arch:").map_or_else(|| Action::FlatRemove(id.into()), |p| Action::Remove(p.into()))), false, pal);
        }
        y += 124.0;

        let Some(d) = d else {
            let t = match self.store.details.get(id) {
                Some(Load::Failed(e)) => format!("{} ist gerade nicht erreichbar: {e}", if self.store.arch { "Arch Linux" } else { "Flathub" }),
                _ => "Lädt …".into(),
            };
            let t = self.cut(&t, 13.0, cw, false);
            self.text(cv, x0 + 4.0, y + 20.0, &t, 13.0, pal.text_dim, false);
            return y + 40.0;
        };
        // Angaben nebeneinander
        let facts = if !d.facts.is_empty() { d.facts.clone() } else { vec![("DOWNLOADS IM MONAT", d.installs.map(count).unwrap_or("–".into())), ("GRÖSSE", d.size.map(megabytes).unwrap_or("–".into())), ("VERSION", if d.version.is_empty() { "–".into() } else { d.version.clone() }), ("ANBIETER", if d.app.developer.is_empty() { "–".into() } else { d.app.developer.clone() })] };
        cv.fill_rect(Rect::new(x0 as i32, y as i32, cw as i32, 1), pal.line);
        let fw = cw / facts.len() as f32;
        for (i, (k, v)) in facts.iter().enumerate() {
            let cx = x0 + (i as f32 + 0.5) * fw;
            if i > 0 {
                cv.fill_rect(Rect::new((x0 + i as f32 * fw) as i32, y as i32 + 16, 1, 34), pal.line);
            }
            let v = self.cut(v, 15.0, fw - 16.0, true);
            let (kw, vw) = (self.measure(k, 10.0, true), self.measure(&v, 15.0, true));
            self.text(cv, cx - kw / 2.0, y + 25.0, k, 10.0, pal.text_dim, true);
            self.text(cv, cx - vw / 2.0, y + 47.0, &v, 15.0, pal.text, true);
        }
        y += 66.0;
        cv.fill_rect(Rect::new(x0 as i32, y as i32, cw as i32, 1), pal.line);
        y += 18.0;

        if !d.shots.is_empty() {
            let h = 270.0;
            let widths: Vec<f32> = d.shots.iter().map(|s| (h * s.1 / s.2).clamp(120.0, 620.0)).collect();
            let total = widths.iter().sum::<f32>() + 12.0 * (widths.len() - 1) as f32;
            self.store.shot_max = (total - cw).max(0.0);
            let now = ticks();
            let off = self.store.shot.1.map(|a| a.value(now)).unwrap_or(self.store.shot.0);
            self.dirty |= self.store.shot.1.is_some_and(|a| a.running(now));
            let mut x = x0 - off;
            cv.set_clip(Rect::new(x0.max(NAV_W + 1.0) as i32, y as i32, (cw + x0 - x0.max(NAV_W + 1.0)) as i32, h as i32));
            for (s, w) in d.shots.iter().zip(widths) {
                if x + w > x0 && x < x0 + cw {
                    cv.fill_rrect_f(x, y, w, h, 12.0, &Paint::Solid(pal.card), true);
                    if let Some(img) = self.store.images.get(&s.0).cloned() {
                        // In die Kachel einpassen, ohne zu verzerren
                        let f = (w / s.1).min(h / s.2);
                        let (iw, ih) = (s.1 * f, s.2 * f);
                        cv.draw_image_scaled(&img, Rect::new((x + (w - iw) / 2.0).round() as i32, (y + (h - ih) / 2.0).round() as i32, iw as i32, ih as i32), 1.0);
                    }
                }
                x += w + 12.0;
            }
            cv.set_clip(Rect::new(NAV_W as i32 + 1, 0, 100_000, 100_000));
            for (on, icon, bx, step) in [(self.store.shot.0 > 1.0, Icon::Back, x0 + 10.0, -(cw * 0.7) as i32), (self.store.shot.0 < self.store.shot_max - 1.0, Icon::Chevron, x0 + cw - 46.0, (cw * 0.7) as i32)] {
                if on {
                    let i = self.add_action(Action::StoreShot(step));
                    let g = self.glow(&format!("s{step}"), self.hover == Some(Hit::Act(i)));
                    cv.fill_circle(bx + 18.0, y + h / 2.0, 18.0 + g, Color::BLACK.with_alpha(0.55 + 0.2 * g));
                    self.store_icon(cv, icon, bx + 8.0, y + h / 2.0 - 10.0, 20.0, Color::WHITE);
                    self.hits.push((Rect::new(bx as i32, (y + h / 2.0) as i32 - 18, 36, 36), Hit::Act(i)));
                }
            }
            y += h + 14.0;
        }
        for p in &d.text {
            let (ind, t) = p.strip_prefix("• ").map(|t| (16.0, t)).unwrap_or((0.0, p));
            if ind > 0.0 {
                self.text(cv, x0 + 4.0, y + 16.0, "•", 13.5, pal.text_dim, false);
            }
            for l in self.wrap(t, 13.5, cw - 8.0 - ind) {
                self.text(cv, x0 + 4.0 + ind, y + 16.0, &l, 13.5, pal.text, false);
                y += 20.0;
            }
            y += if ind > 0.0 { 3.0 } else { 9.0 };
        }
        if !d.license.is_empty() {
            let t = self.cut(&format!("Lizenz: {}  ·  {}", d.license, d.app.id.replace("arch:", "Paket ")), 11.5, cw, false);
            self.text(cv, x0 + 4.0, y + 16.0, &t, 11.5, pal.text_dim, false);
            y += 24.0;
        }
        y
    }

    /// Vorschau: auf echte Flathub-Daten und Symbole warten (braucht Netz)
    pub fn store_preview(&mut self, show: Option<&str>) {
        self.store_mode = true;
        self.store.arch = std::env::var("LUCENT_ARCH").is_ok();
        self.store_open();
        // LUCENT_SUCHE=begriff: Suchergebnisse zeigen (erst der Status, dann die Suche)
        if let Ok(q) = std::env::var("LUCENT_SUCHE") {
            while self.store.state.is_none() && self.store_busy() {
                std::thread::sleep(std::time::Duration::from_millis(50));
                self.poll_store();
            }
            self.fields[9] = q;
            self.store_search();
        }
        if let Some(id) = show {
            self.store_action(Action::StoreShow(id.into()));
        }
        if matches!(self.page, Page::StoreIcons | Page::StoreDesigns) {
            self.designs_open();
        }
        let t = std::time::Instant::now();
        let mut scrap = Image::new(STORE_W, 2400);
        loop {
            self.poll_store();
            self.poll_designs();
            self.draw(&mut scrap.px, STORE_W, 2400); // fordert die Bilder an
            if !(self.store_busy() || self.designs.busy()) || t.elapsed().as_secs() > 60 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        self.store.slide = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beschreibung_und_zahlen() {
        assert_eq!(paragraphs("<p>Ein\n   Programm &amp; mehr.</p><ul><li>Eins</li><li>Zwei</li></ul>"), ["Ein Programm & mehr.", "• Eins", "• Zwei"]);
        assert_eq!([count(950.0), count(206065.0), count(6.38e6)], ["950", "206 Tsd.", "6,4 Mio."]);
        assert_eq!([megabytes(58e6), megabytes(1.24e9), megabytes(10.0)], ["58 MB", "1,2 GB", "1 MB"]);
        assert!(valid_flat_id("org.videolan.VLC") && !valid_flat_id("vlc") && !valid_flat_id("a.b;rm"));
    }

    #[test]
    fn app_oeffnen_und_zurueck() {
        let mut a = App::new("");
        a.store_mode = true;
        a.page = Page::StoreCat(0);
        a.store.state = Some((true, true));
        let app = |id: &str| StoreApp { id: id.into(), name: id.into(), ..Default::default() };
        a.store.lists.insert("cat:Game".into(), Load::Ready((0..20).map(|i| app(&format!("org.x.Spiel{i}"))).collect()));
        let mut img = Image::new(STORE_W, H);
        a.draw(&mut img.px, STORE_W, H);
        assert!(a.content_h > H as f32, "lange Liste lässt sich scrollen");
        // Knopf „Laden“ liegt über der Karte: Klick darauf installiert, daneben öffnet die Seite
        let at = |a: &App, x: i32, y: i32| match a.hit_at(x as f32, y as f32) {
            Some(Hit::Act(i)) => a.actions[i].clone(),
            h => panic!("{h:?}"),
        };
        let cards: Vec<Rect> = a.hits.iter().filter(|(_, h)| matches!(h, Hit::Act(i) if matches!(a.actions[*i], Action::StoreShow(_)))).map(|h| h.0).collect();
        let c = cards[1];
        assert!(matches!(at(&a, c.right() - 20, c.y + c.h / 2), Action::FlatInstall(_)));
        assert!(matches!(at(&a, c.x + 20, c.y + 20), Action::StoreShow(_)));
        a.store.details.insert("org.x.Spiel1".into(), Load::Ready(Box::new(Detail { shots: vec![(String::new(), 800.0, 500.0); 4], text: vec!["Text".into()], ..Default::default() })));
        a.store_action(Action::StoreShow("org.x.Spiel1".into()));
        a.draw(&mut img.px, STORE_W, H);
        a.store_action(Action::StoreShot(100_000));
        assert_eq!(a.store.shot.0, a.store.shot_max);
        assert!(a.store.shot_max > 0.0);
        assert!(a.store_escape() && a.store.open.is_none() && !a.store_escape());
        // Ohne eingerichtetes Flathub gibt es nichts zu laden
        a.store.state = Some((true, false));
        a.draw(&mut img.px, STORE_W, H);
        assert!(!a.actions.iter().any(|x| matches!(x, Action::FlatInstall(_))));
    }

    #[test]
    fn arch_sieht_aus_wie_flathub() {
        // Auswahl vollständig und eindeutig
        let all: Vec<_> = catalog().collect();
        assert_eq!(all.len(), include_str!("arch.txt").lines().count());
        assert_eq!(all.iter().map(|x| &x.1.id).collect::<HashSet<_>>().len(), all.len());
        assert!(all.iter().all(|x| CATS.iter().any(|c| c.0 == x.0) && valid_flat_id(&x.1.flat)));
        assert_eq!(arch_list("arch:popular").unwrap().len(), ARCH_TOP.len());

        let mut a = App::new("");
        a.store_mode = true;
        a.page = Page::StoreCat(0);
        a.store.state = Some((true, false));
        a.has_pw = Some(true);
        let mut img = Image::new(STORE_W, H);
        a.draw(&mut img.px, STORE_W, H);
        // Umschalter in der Seitenleiste
        let (r, h) = *a.hits.iter().find(|h| h.1 == Hit::Source(true)).unwrap();
        assert_eq!(a.hit_at(r.x as f32 + 5.0, r.y as f32 + 5.0), Some(h));
        a.click(h);
        assert_eq!((a.store.arch, a.store_key()), (true, "arch:cat:Game".to_string()));
        a.store.state = Some((true, false));
        a.draw(&mut img.px, STORE_W, H);
        // Ohne Flathub-Einrichtung ladbar, vorher wird nach dem Passwort gefragt
        let i = a.actions.iter().position(|x| matches!(x, Action::Install(_))).expect("Laden");
        a.click(Hit::Act(i));
        assert!(a.job.is_none() && matches!(a.store.ask, Some(Action::Install(_))) && a.focus_field == Some(4));
        a.draw(&mut img.px, STORE_W, H);
        assert!(a.hits.iter().any(|h| h.1 == Hit::Field(4)));
        a.fields[4] = "geheim".into();
        a.click(Hit::Nav(Page::Store));
        assert!(a.store.ask.is_none() && a.fields[4].is_empty(), "Passwort bleibt nicht liegen");
        // Installiert, aber ohne Fenster: nichts zu öffnen
        a.store.mark("htop", true);
        assert_eq!(a.pill_label("arch:htop"), "Installiert");
        a.store.mark("htop", false);
        assert_eq!(a.pill_label("arch:htop"), "Laden");
    }

    #[test]
    fn arch_treffer_ordnen() {
        let p = |n: &str, v: &str| Pkg { name: n.into(), ver: v.into(), inst: false, desc: "x".into() };
        let twin = StoreApp { id: "org.x.Vlcplus".into(), name: "VLC Plus".into(), icon: "https://x/i.png".into(), ..Default::default() };
        let v = arch_hits("vlc", vec![p("libvlc", "1"), p("vlc", "3"), p("vlc-plus", "aur/1")], &[twin]);
        assert_eq!(v.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["arch:vlc", "arch:libvlc", "arch:vlc-plus"]);
        assert_eq!((v[0].name.as_str(), v[2].icon.as_str()), ("VLC", "https://x/i.png"));
        assert!(v[2].summary.starts_with("AUR · ") && v[1].icon.is_empty());
    }
}
