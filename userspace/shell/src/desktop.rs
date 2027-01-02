//! Der Desktop: Hintergrund, Fenster, Pill-Leiste, Suche („Spotlight“) und Systemmenü.
//!
//! Plattformunabhängig: Diese Datei kennt weder DRM noch evdev. Sie bekommt Eingaben,
//! meldet geänderte Bereiche (Damage) und zeichnet auf eine beliebige Zeichenfläche.

use std::rc::Rc;
use crate::apps::{self, App};
use crate::calc;
use crate::lock::{self, Lock};
use crate::notify::{Geo, Notes};
use lucent_ui::anim::{self, Anim};
use lucent_ui::canvas::{Canvas, Color, Image, Paint, RRect, Rect};
use lucent_ui::font::Fonts;
use lucent_ui::glass;
use lucent_ui::icons::{Icon, IconCache};
use lucent_ui::keymap::{self, Key, Layout, Mods};
use lucent_ui::settings::Settings;
use lucent_ui::shortcuts::{self, Combo};
use lucent_ui::theme::Palette;
use lucent_ui::time::{DateTime, Zone};
use dock::MenuEntry;

#[path = "quick.rs"]
mod quick;
#[path = "control.rs"]
mod control;
pub use control::Media;
#[path = "clip.rs"]
mod clip;
#[path = "shot.rs"]
mod shot;
/// Bildschirmaufnahme
#[path = "record.rs"]
mod record;
pub use record::{Outcome, Recorder};
#[path = "splash.rs"]
mod splash;
#[path = "dock.rs"]
mod dock;
#[path = "genie.rs"]
mod genie;
#[path = "live.rs"]
mod live;
#[path = "player.rs"]
mod player;
pub use player::Levels;
#[path = "enter.rs"]
mod enter;
#[path = "slide.rs"]
mod slide;
use slide::{Ghost, Slide};
pub use dock::TrayApp;
#[path = "overview.rs"]
mod overview;
#[path = "under.rs"]
mod under;
#[path = "center.rs"]
mod center;
#[path = "power.rs"]
mod power;
pub use power::Power;
#[path = "register.rs"]
mod register;
pub use quick::{News, QuickKind};

pub const FONT_DIR: &str = "/usr/share/fonts/lucent";

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Launch(String),
    PowerOff,
    Reboot,
    /// Neu starten und dabei ins BIOS
    Bios,
    /// Nach der Bedenkzeit wirklich ausschalten / neu starten
    PowerNow(Power),
    /// Ruhemodus: sperren, dann schlafen
    Sleep,
    Lock,
    /// Passwort vom Sperrbildschirm prüfen lassen
    Unlock(String),
    Close(u32),
    /// Taste an das fokussierte Fenster weiterreichen
    KeyToClient(u32, u16, bool),
    /// Umschalt/Strg/Alt/Super gedrückt oder losgelassen, ohne dass es an eine App geht
    /// (Suche, Menü, Sperre offen): nur den Zustand der Modifikatoren nachführen
    ModKey(u16, bool),
    /// Befehl an lucent-net (scan, connect, disconnect)
    NetCommand(String),
    /// Neuen Bildschirmmodus behalten / zurückstellen
    ModeKeep,
    /// Antwort auf „Bildschirm übertragen?“
    Share(bool),
    ModeRevert,
    /// Neuigkeiten gelesen: Build merken
    NewsSeen(String),
    /// App beenden: alle Fenster schließen, nach kurzer Frist den Prozess beenden
    QuitApp(Vec<u32>),
    /// Zeiger über einem Fenster (Fenster, x, y relativ zum Inhalt)
    PointerToClient(u32, f32, f32),
    ButtonToClient(u32, u16, bool),
    ScrollToClient(u32, f32, f32),
    Focus(Option<u32>),
    /// Neue Größe des Fensterinhalts an die App melden (Fenster, Breite, Höhe, Andockzustand)
    Configure(u32, i32, i32, Tile),
    /// Klick neben ein Popup-Menü: alle Menüs schließen
    DismissPopups,
    /// `lucent-box bt …`
    Bt(String),
    /// App aus dem Infobereich bitten, sich zu zeigen
    Tray(String),
    /// App im Infobereich beenden
    TrayQuit(String),
    /// Ausgabegerät für den Ton wählen
    Output(u32),
    /// Befehl an das Programm, das gerade spielt
    Media(&'static str),
    /// Helligkeit in Prozent; true = fertig eingestellt, merken
    Brightness(u8, bool),
    /// Inhalt für die Zwischenablage, ist ein Bild, sofort gelten (sonst nur, wenn die App endet)
    Clip(std::sync::Arc<Vec<u8>>, bool, bool),
    /// Alle Fenster zeigen
    Overview,
    /// Bildschirmfoto: auswählen lassen / fertiges Bild speichern
    Shot,
    ShotSave,
    /// Bildschirmaufnahme starten oder beenden
    Record,
    /// Kontrollzentrum geöffnet: Stand der Geräte holen
    ControlOpened,
}

/// Andock-Zustand eines Fensters
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile {
    Free,
    Left,
    Right,
    Max,
    /// Echtes Vollbild: ganzer Bildschirm, ohne Leiste und Titelzeile (Spiele, Videos)
    Full,
}

pub const WORKSPACES: u8 = 5;
const MIN_W: i32 = 320;
const MIN_H: i32 = 200;

/// Umschalt, Strg, Alt, AltGr, Super, Feststelltaste
fn is_modifier(code: u16) -> bool {
    matches!(code, 29 | 42 | 54 | 56 | 58 | 97 | 100 | 125 | 126)
}

/// Ziehen mit der Maus: verschieben oder Größe ändern
#[derive(Clone, Copy)]
enum Drag {
    Move { id: u32, ox: f32, oy: f32, sx: f32, sy: f32 },
    /// Kanten: 1 links, 2 rechts, 4 oben, 8 unten
    Resize { id: u32, edges: u8, sx: f32, sy: f32, start: Rect },
}

/// Wunderlampe: Dauer beim Öffnen und beim Schließen
const OPEN_MS: u64 = 560;
const CLOSE_MS: u64 = 480;

pub struct Window {
    pub id: u32,
    pub title: String,
    pub app_id: String,
    /// Gesamtes Fenster inkl. Titelzeile
    pub frame: Rect,
    pub content: Option<Rc<Image>>,
    /// Neuestes Bild liegt nur im Grafikspeicher (Vollbild, direkt gezeigt); `content` ist älter
    scan: Option<Rc<crate::gpu::Use>>,
    /// Inhalt ganz undurchsichtig (dann braucht nur die Titelzeile Glas)
    pub opaque: bool,
    pub open: Anim,
    pub closing: bool,
    pub ws: u8,
    pub tile: Tile,
    /// Zustand vor dem Vollbild
    before_full: Tile,
    /// Größe vor dem Andocken/Maximieren
    restore: Rect,
    /// Titelzeile und Rahmen vom Compositor (sonst zeichnet die App sie selbst)
    pub decorated: bool,
    /// Popup-Menü: gehört zu diesem Fenster
    pub popup: Option<u32>,
    /// Angefragte Inhaltsgröße, bis die App sie liefert
    pending: Option<(i32, i32)>,
    /// In die Leiste verkleinert; Ziel der Animation (Mitte des Leisten-Symbols)
    pub minimized: bool,
    /// Verkleinert, weil der Desktop gezeigt wird: steht neben dem Bildschirm
    aside: bool,
    min_target: (i32, i32),
    /// Fliegt zum Leisten-Symbol oder von dort zurück
    fly: bool,
    /// Abstand des sichtbaren Rahmens vom echten (x, y, Breite, Höhe); federt auf 0
    off: [Anim; 4],
    /// Zuletzt gezeigter Rahmen, solange er unterwegs ist
    shown: Option<Rect>,
    /// `open` lief im letzten Bild noch
    moving: bool,
    /// Symbol, das die App selbst mitbringt (X11: _NET_WM_ICON)
    icon: Option<Rc<Image>>,
    /// Bild des Fensters, solange es aus dem Dock wächst oder hineingesaugt wird
    genie: Option<Box<genie::Genie>>,
}

impl Window {
    /// Zeichnet der Compositor Titelzeile und Rahmen? (nie im Vollbild)
    fn framed(&self) -> bool {
        self.decorated && self.tile != Tile::Full
    }

    /// Rahmen unterwegs?
    fn gliding(&self, now: u64) -> bool {
        self.off.iter().any(|a| a.running(now))
    }

    /// Ändert sich gerade die gezeigte Größe?
    fn resizing(&self, now: u64) -> bool {
        self.off[2].running(now) || self.off[3].running(now)
    }

    /// Zu zeichnen? Verkleinerte nur, solange sie noch unterwegs sind
    fn drawn(&self, now: u64) -> bool {
        !self.minimized || self.open.running(now) || (self.aside && self.gliding(now))
    }

    /// Unterwegs zum Leisten-Symbol oder zurück?
    fn flying(&self, now: u64) -> bool {
        self.fly && (self.minimized || self.open.running(now))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum BarKind {
    Logo,
    Sep,
    /// Abstandhalter: nimmt nur Platz ein
    Space,
    App(usize),
    Workspaces,
    Tray,
    Clipboard,
    Control,
    Clock,
    Search,
    Power,
    /// Menü in der Menüleiste (1 = Name der App)
    Menu(u8),
    /// App mit Symbol im Infobereich
    TrayApp(usize),
    Battery,
    Downloads,
    Trash,
    /// Was gerade abgespielt wird
    Media,
    /// Laufende Bildschirmaufnahme
    Record,
    /// Knopf für das App-Register (links im Dock)
    Register,
}

struct BarItem {
    kind: BarKind,
    rect: Rect,
}

#[derive(Clone)]
struct Hit {
    title: String,
    sub: &'static str,
    icon: HitIcon,
    action: Option<Action>,
}

#[derive(Clone)]
enum HitIcon {
    /// Symbolname, Name der App, Bild
    App(String, String, Option<std::rc::Rc<Image>>),
    Sym(Icon),
    Calc,
}

/// Fensterwechsler (Alt+Tab / ⌘Tab): Fenster als Kreise auf einem Ring
struct Switcher {
    /// zuletzt benutztes zuerst
    ids: Vec<u32>,
    sel: usize,
    anim: Anim,
    /// Drehung des Rings zur Auswahl hin (Bruchteil eines Schritts)
    turn: Anim,
    closing: bool,
    /// Vorbereitete Bilder (beim ersten Zeichnen), damit jedes weitere Bild nur noch kopiert
    stage: Option<Stage>,
}

/// Alles am Wechsler, was sich nicht ändert, solange er offen ist
struct Stage {
    /// Desktop dahinter, hell und abgedunkelt
    scene: Image,
    dark: Image,
    /// Glasscheibe mit Schatten und Kreisbahn, ringsum durchsichtig; Rand um die Scheibe
    disc: Image,
    margin: i32,
    /// Je Fenster: Knopf mit Symbol in Ruhe und gewählt, dazu die große Vorschau
    chips: Vec<(Image, Image)>,
    thumbs: Vec<Option<Image>>,
}

enum Overlay {
    None,
    Search { query: String, sel: usize, hits: Vec<Hit>, all: bool },
    /// 0 = Logo, sonst das Menü der Menüleiste
    Menu { which: u8, hover: Option<usize> },
    Quick { kind: QuickKind, hover: Option<usize> },
}

pub struct Desktop {
    pub w: i32,
    pub h: i32,
    pub s: f32,
    pub settings: Settings,
    pub pal: Palette,
    fonts: Fonts,
    icons: IconCache,
    wallpaper: Image,
    /// Weichgezeichnetes Hintergrundbild für Glas (mit den Werten, für die es gilt)
    wall_blur: Option<(Image, [u32; 4])>,
    /// Was sich im Hintergrund bewegt
    live: live::Live,
    player: player::Player,
    /// Einstellung, aus der `wallpaper` stammt
    wall_spec: String,
    cursor_hot: (i32, i32),
    /// Vorberechnete Schattenmasken (Breite, Höhe, Radius, Unschärfe) → (Maske, Rand)
    shadows: Vec<([u32; 4], std::rc::Rc<(Vec<u8>, i32)>)>,
    zone: Zone,
    pub apps: Vec<App>,
    /// Letzte Änderung von Flatpak, die schon eingelesen wurde
    /// Zuletzt gesehene Änderung an Flatpak-Apps und an Spielen
    pub(super) apps_seen: [Option<std::time::SystemTime>; 2],
    pub windows: Vec<Window>,
    pub pointer: (f32, f32),
    pub sw_cursor: bool,
    /// Bild wird im Arbeitsspeicher gebraucht (Übertragung): nichts direkt zeigen
    pub no_scan: bool,
    /// Bildschirmfoto wartet auf das Bild aus dem Grafikspeicher
    shot_wait: bool,
    /// Laufende Bildschirmaufnahme: Beginn (ms) und die Sekunden, die in der Leiste stehen
    pub recording: Option<(u64, u64)>,
    cursor_img: Option<Image>,
    bar_hover: Option<usize>,
    /// Symbole in Leiste und Dock auf dem Weg an ihren Platz
    slide_bar: Slide,
    slide_dock: Slide,
    slide_moving: bool,
    /// Knopf der Titelzeile unter dem Zeiger: (Fenster, 0 schließen / 1 maximieren / 2 minimieren)
    close_hover: Option<(u32, u8)>,
    overlay: Overlay,
    /// App-Register und Bedenkzeit vor dem Ausschalten
    register: Option<Box<register::Register>>,
    /// Windows-Taste gedrückt und seitdem nichts anderes: Loslassen öffnet das App-Register
    super_tap: bool,
    countdown: Option<power::Countdown>,
    /// Suche: Federn für Höhe, Zeilen und Auswahl, Zeitpunkt jedes getippten Zeichens, Lupe
    sfx: anim::Springs,
    typed: Vec<u64>,
    lens: Anim,
    /// Letzte Eingabe in der Suche (danach hört die Einfügemarke auf zu atmen)
    s_active: u64,
    ov_anim: Anim,
    ov_closing: bool,
    ov_last: Rect,
    ov_moving: bool,
    drag: Option<Drag>,
    press_target: Option<u32>,
    /// Menüs, die Klicks daneben nicht abfangen (X11)
    free_popups: std::collections::HashSet<u32>,
    /// Reihenfolge der Fenster beim Tiling
    tile_order: Vec<u32>,
    /// Tiling: Anteil, den ein Fenster von seinem Platz nimmt (ohne Eintrag: die Hälfte)
    tile_ratio: std::collections::HashMap<u32, f32>,
    /// Vollbild-Fenster beim letzten Zeichnen
    last_full: Option<u32>,
    /// Aktuelle Arbeitsfläche (0–3)
    pub ws: u8,
    snap: Option<(Tile, Rect)>,
    title_click: (u32, u64),
    pub mods: Mods,
    layout: Layout,
    /// Mac-Bedienung (input.mac): ⌘ und ⌥ gehören dem Compositor, er übersetzt sie
    mac_cmd: bool,
    /// Verbrauchte Tasten: ihr Loslassen geht auch nicht an die App
    short_held: Vec<u16>,
    /// Wartet auf eine neue Kombination für dieses Kürzel
    capture: Option<&'static str>,
    mac_opt: bool,
    /// Taste → beim Loslassen zu sendende Ereignisse
    mac_held: Vec<(u16, Vec<(u16, bool)>)>,
    switcher: Option<Switcher>,
    damage: Rect,
    pub actions: Vec<Action>,
    clock_text: String,
    /// Build-Nummer, zu der schon „Update verfügbar“ gemeldet wurde
    update_seen: String,
    mixer: Option<lsys::mixer::Mixer>,
    /// Lautstärke 0–100 und stumm
    vol: (u8, bool),
    vol_drag: bool,
    vol_card: Option<String>,
    control: control::Control,
    clips: clip::Clips,
    shot: Option<shot::Shot>,
    shot_held: Option<u16>,
    shot_done: Option<(Image, String)>,
    /// Rückfrage nach Moduswechsel: (Modus, Frist in ms)
    mode_confirm: Option<(String, u64)>,
    /// Frage „Bildschirm übertragen?“ offen
    share_ask: bool,
    /// Fenster „VitreOS wurde aktualisiert“
    news: Option<quick::News>,
    news_scroll: anim::Scroller,
    /// Fenster „Neuigkeiten“: 0 = weg, 1 = da; beim Schließen läuft es zurück
    news_anim: Anim,
    news_leaving: bool,
    splash: Option<splash::Splash>,
    /// Weg in den Desktop nach dem Anmelden; `entered`: die große Fassung lief schon
    enter: Option<enter::Enter>,
    entered: bool,
    /// Apps mit Symbol im Infobereich
    tray: Vec<TrayApp>,
    /// Rechtsklick-Menü einer Hintergrund-App: welche und an welcher Stelle
    ctx: Option<(dock::Ctx, i32, i32)>,
    battery: Option<(u8, bool)>,
    trash_full: bool,
    /// Wann Downloads und Papierkorb zuletzt aus dem Dock gestartet wurden
    folder_start: [Option<u64>; 2],
    overview: Option<overview::Overview>,
    overview_moving: bool,
    peek: Option<overview::Peek>,
    peek_wish: Option<overview::PeekWish>,
    peek_last: Rect,
    thumbs: std::collections::HashMap<u32, overview::Thumb>,
    strip_wall: Option<Image>,
    center_scroll: anim::Scroller,
    /// Spiel, das gerade von selbst ins Vollbild ging: (Fenster, Frist zum Mitmachen)
    auto_full: Option<(u32, u64)>,
    net: NetInfo,
    next_id: u32,
    pub lock: Option<Lock>,
    pub notes: Notes,
    last_input: u64,
    /// 0 aktiv, 1 abgedunkelt, 2 Bildschirm aus
    idle: u8,
    /// Dann geht der PC in den Ruhemodus (kurz nach dem Wunsch, damit die Sperre schon zu sehen ist)
    sleep_at: Option<u64>,
    dim: Anim,
    /// Arbeitsfläche wechseln: Fenster gleiten seitlich (vorherige Fläche, Fortschritt)
    ws_from: u8,
    ws_anim: Anim,
    /// Rechnet scharfe Vorschaubilder nebenher
    shrinker: Option<overview::Shrinker>,
    /// Fertiges Bild von allem unter dem vordersten Fenster
    under: Option<under::Under>,
    /// Fenster, das beim letzten Wechsel mitgenommen wurde
    ws_carry: Option<u32>,
    /// Seitlicher Versatz beim Zeichnen (Übergang zwischen Arbeitsflächen)
    draw_dx: i32,
    /// Leiste: Symbol unter dem Zeiger hebt sich (Index, Fortschritt)
    bar_lift: (Option<usize>, Anim),
    /// Das vorige Symbol sinkt zurück
    bar_drop: (Option<usize>, Anim),
    /// Letzte Zeigerstellen (Zeit, x, y) für den Schwung beim Loslassen
    trail: std::collections::VecDeque<(u64, f32, f32)>,
    /// Jetzt, auch ohne Eingabe (Bewegungen beginnen damit)
    clock: u64,
    /// Automatisch ausblendende Leiste: 1 = sichtbar, 0 = versteckt
    bar_vis: Anim,
    /// Zeit des aktuellen Bildes (für Animationen in der Leiste)
    frame_now: u64,
}

/// Höhe der Titelzeile (logische Pixel)
pub const TITLE_H: f32 = 34.0;

fn now_unix() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        #[link(wasm_import_module = "env")]
        extern "C" {
            fn lucent_now_ms() -> f64;
        }
        (unsafe { lucent_now_ms() } / 1000.0) as i64
    }
    #[cfg(not(target_arch = "wasm32"))]
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Skalierung: Einstellung „display.scale“ (z. B. 1.5) oder automatisch nach der
/// Bildschirmhöhe (1080p = 1,0; 1440p = 1,25; 4K = 2,0).
pub fn scale_for(settings: &Settings, h: i32) -> f32 {
    match settings.get("display.scale").trim().replace(',', ".").parse::<f32>() {
        Ok(v) if v >= 1.0 => v.clamp(1.0, 3.0),
        _ => (((h as f32 / 1080.0) * 4.0).round() / 4.0).clamp(1.0, 2.0),
    }
}

impl Desktop {
    pub fn new(w: i32, h: i32, font_dir: &str) -> Desktop {
        let settings = Settings::load();
        let s = scale_for(&settings, h);
        let wall_spec = settings.get("appearance.wallpaper").to_string();
        let mut d = Desktop {
            w,
            h,
            s,
            pal: Palette::from_settings(&settings),
            layout: Layout::parse(settings.get("input.keyboard")),
            settings,
            fonts: Fonts::load(font_dir),
            icons: IconCache::new(),
            wallpaper: Image::new(0, 0),
            wall_spec: String::new(),
            live: Default::default(),
            player: Default::default(),
            wall_blur: None,
            cursor_hot: (1, 1),
            shadows: Vec::new(),
            zone: Zone::load(),
            apps: apps::load(),
            apps_seen: [None; 2],
            windows: Vec::new(),
            pointer: (w as f32 / 2.0, h as f32 / 2.0),
            sw_cursor: false,
            no_scan: false,
            shot_wait: false,
            recording: None,
            cursor_img: None,
            bar_hover: None,
            slide_bar: Slide::default(),
            slide_dock: Slide::default(),
            slide_moving: false,
            close_hover: None,
            overlay: Overlay::None,
            register: None,
            super_tap: false,
            countdown: None,
            sfx: Default::default(),
            typed: Vec::new(),
            lens: Anim::fixed(0.0),
            s_active: 0,
            ov_anim: Anim::fixed(0.0),
            ov_closing: false,
            ov_last: Rect::default(),
            ov_moving: false,
            drag: None,
            press_target: None,
            free_popups: Default::default(),
            tile_order: Vec::new(),
            tile_ratio: Default::default(),
            last_full: None,
            ws: 0,
            snap: None,
            title_click: (0, 0),
            mods: Mods::default(),
            mac_cmd: false,
            short_held: Vec::new(),
            capture: None,
            mac_opt: false,
            mac_held: Vec::new(),
            switcher: None,
            damage: Rect::new(0, 0, w, h),
            actions: Vec::new(),
            clock_text: String::new(),
            update_seen: String::new(),
            mixer: None,
            vol: (0, false),
            vol_drag: false,
            vol_card: None,
            control: Default::default(),
            clips: Default::default(),
            shot: None,
            shot_held: None,
            shot_done: None,
            mode_confirm: None,
            share_ask: false,
            news: None,
            news_scroll: Default::default(),
            news_anim: Anim::fixed(1.0),
            news_leaving: false,
            splash: None,
            enter: None,
            entered: false,
            tray: Vec::new(),
            ctx: None,
            battery: None,
            trash_full: false,
            folder_start: [None; 2],
            overview: None,
            overview_moving: false,
            peek: None,
            peek_wish: None,
            peek_last: Rect::default(),
            thumbs: Default::default(),
            strip_wall: None,
            center_scroll: Default::default(),
            auto_full: None,
            net: NetInfo::default(),
            next_id: 1,
            lock: None,
            notes: Notes::default(),
            last_input: 0,
            idle: 0,
            sleep_at: None,
            dim: Anim::fixed(0.0),
            ws_from: 0,
            ws_anim: Anim::fixed(1.0),
            shrinker: None,
            under: None,
            ws_carry: None,
            draw_dx: 0,
            bar_lift: (None, Anim::fixed(0.0)),
            bar_drop: (None, Anim::fixed(0.0)),
            trail: Default::default(),
            clock: 0,
            bar_vis: Anim::fixed(1.0),
            frame_now: 0,
        };
        d.load_wall(wall_spec);
        d.refresh_status();
        d
    }

    pub fn use_software_cursor(&mut self, img: Vec<u32>) {
        self.sw_cursor = true;
        self.cursor_img = Some(Image { w: 64, h: 64, px: img });
    }

    /// Zeigerbild mit Hotspot (ohne Hardware-Zeiger)
    pub fn use_software_cursor_hot(&mut self, img: Vec<u32>, hx: i32, hy: i32) {
        self.use_software_cursor(img);
        self.cursor_hot = (hx, hy);
        let (x, y) = (self.pointer.0 as i32, self.pointer.1 as i32);
        self.add_damage(Rect::new(x - 66, y - 66, 132, 132));
    }

    fn px(&self, v: f32) -> i32 {
        (v * self.s).round() as i32
    }

    pub fn damage_all(&mut self) {
        self.add_damage(Rect::new(0, 0, self.w, self.h));
    }
    fn add_damage(&mut self, r: Rect) {
        self.damage_over(r);
        if let Some(u) = &mut self.under {
            u.stale(r);
        }
    }
    /// Nur etwas über den Fenstern (Leiste, Menü, Mitteilung) oder das vorderste selbst: Was
    /// darunter liegt, bleibt gültig.
    fn damage_over(&mut self, r: Rect) {
        self.damage = self.damage.union(&r.intersect(&Rect::new(0, 0, self.w, self.h)));
    }
    pub fn take_damage(&mut self) -> Rect {
        // Im Vollbild wird nur dieses Fenster gezeichnet: beim Wechsel alles erneuern
        let full = self.fullscreen().map(|w| w.id);
        if full != self.last_full {
            self.last_full = full;
            self.damage_all();
        }
        // Das Glas der Leiste holt sich Farben aus der Umgebung: ganz oder gar nicht neu zeichnen
        if full.is_none() && !self.damage.is_empty() {
            let bar = self.bar_rect().inset(-2);
            if bar.overlaps(&self.damage) {
                self.damage_over(bar);
            }
            let dock = self.dock_rect().inset(-2);
            if !self.classic() && dock.overlaps(&self.damage) {
                self.damage_over(dock);
            }
        }
        std::mem::take(&mut self.damage)
    }
    pub fn has_damage(&self) -> bool {
        !self.damage.is_empty()
    }

    /// Einstellungen neu laden (Datei wurde geändert).
    pub fn reload_settings(&mut self) {
        self.settings = Settings::load();
        self.pal = Palette::from_settings(&self.settings);
        self.layout = Layout::parse(self.settings.get("input.keyboard"));
        // Neues Hintergrundbild
        let spec = self.settings.get("appearance.wallpaper").to_string();
        if spec != self.wall_spec {
            self.load_wall(spec);
        }
        self.s = scale_for(&self.settings, self.h);
        self.player_stale();
        self.relayout();
        self.damage_all();
    }

    pub fn set_scale(&mut self, s: f32) {
        self.s = s;
        self.player_stale();
        self.relayout();
        self.damage_all();
    }

    /// Leiste oder Skalierung geändert: angedockte Fenster an die neue Fläche anpassen,
    /// freie Fenster wieder unter/über die Leiste schieben.
    fn relayout(&mut self) {
        let wa = self.work_area();
        let ids: Vec<(u32, Tile, Rect)> = self.windows.iter().filter(|w| w.popup.is_none() && !w.closing).map(|w| (w.id, w.tile, w.frame)).collect();
        for (id, tile, f) in ids {
            if tile != Tile::Free {
                if self.tile_rect(tile) != Some(f) {
                    self.set_tile(id, tile);
                }
            } else {
                let mut r = f;
                r.h = r.h.min(wa.h);
                r.y = r.y.clamp(wa.y, (wa.bottom() - r.h).max(wa.y));
                if r != f {
                    self.set_frame(id, r);
                }
            }
        }
        self.retile();
    }

    /// Uhrzeit und Netzwerkstatus aktualisieren. Gibt die Sekunden bis zur nächsten Minute zurück.
    pub fn refresh_status(&mut self) -> u64 {
        let t = now_unix();
        let local = DateTime::from_unix(t + self.zone.offset_at(t) as i64);
        let text = if self.settings.bool("bar.clock_date") {
            format!("{}  {}", local.date_de(), local.time_hm())
        } else {
            local.time_hm()
        };
        let net = net_info();
        self.live_minute();
        // Neues Update (lucent-init lässt regelmäßig prüfen): einmal je Fassung Bescheid geben
        if let Ok(u) = std::fs::read_to_string("/run/lucent/update") {
            let get = |k: &str| u.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('='))).unwrap_or("").to_string();
            let build = get("build");
            if get("stand") == "neu" && build != self.update_seen {
                self.update_seen = build;
                self.notify("update", "Update verfügbar", "Einstellungen → Über VitreOS → Aktualisieren", self.clock);
            }
        }
        // Verbindung hergestellt oder verloren: kurz Bescheid geben (nicht beim Start).
        if !self.clock_text.is_empty() && net.up != self.net.up {
            if net.up {
                let t = std::fs::read_to_string("/run/lucent/net").unwrap_or_default();
                let get = |k: &str| t.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('='))).unwrap_or("").to_string();
                let ip = get("ip").split('/').next().unwrap_or("").to_string();
                let how = if get("kind") == "wifi" { format!("WLAN „{}“", get("ssid")) } else { "Kabel".to_string() };
                self.notify("network", "Netzwerk verbunden", &format!("{how} · {ip}"), self.clock);
            } else {
                self.notify("network", "Netzwerk getrennt", "Keine Verbindung zum Internet", self.clock);
            }
        }
        if text != self.clock_text || net != self.net {
            self.clock_text = text;
            self.net = net;
            if self.lock.is_some() {
                self.damage_all();
            }
            let b = self.bar_rect();
            self.add_damage(b.inset(-self.px(30.0)));
        }
        self.refresh_dock();
        if self.mode_confirm_tick() {
            return 1;
        }
        // Offenes WLAN-Menü: Suchergebnisse und Verbindungsstand laufend zeigen
        if matches!(self.overlay, Overlay::Quick { kind: QuickKind::Wifi | QuickKind::Control, .. }) {
            self.overlay_damage();
            return 1;
        }
        60 - local.second as u64
    }

    // ------------------------------------------------------------------ Leiste

    /// Stil „Durchgehend“: über die ganze Breite am Rand, transparent (wie macOS)
    fn bar_full(&self) -> bool {
        !self.classic() || self.settings.get("bar.style") == "full"
    }

    /// Abstand der Leiste zum Rand (durchgehend: keiner)
    fn bar_margin(&self) -> i32 {
        if self.bar_full() {
            0
        } else {
            self.px(self.settings.num("bar.margin", 8.0))
        }
    }

    fn bar_rect(&self) -> Rect {
        if self.bar_full() {
            let h = self.bar_h();
            return Rect::new(0, self.bar_y(), self.w, h);
        }
        let pad = self.bpx(6.0, self.bar_scale());
        let items = self.bar_items();
        let l = items.first().map(|i| i.rect.x).unwrap_or(0) - pad;
        let r = items.last().map(|i| i.rect.right()).unwrap_or(0) + pad;
        let h = self.bar_h();
        Rect::new(l, self.bar_y(), r - l, h)
    }

    fn autohide(&self) -> bool {
        self.classic() && self.settings.bool("bar.autohide")
    }

    /// Oberkante der Leiste – beim automatischen Ausblenden aus dem Bild geschoben
    fn bar_y(&self) -> i32 {
        let h = self.bar_h();
        let m = self.bar_margin();
        let bottom = self.bar_bottom();
        let y = if bottom { self.h - m - h } else { m };
        if !self.autohide() {
            return y;
        }
        let t = self.bar_vis.value(self.frame_now.max(self.last_input)).clamp(0.0, 1.0);
        let away = ((h + m + self.px(14.0)) as f32 * (1.0 - t)).round() as i32;
        if bottom {
            y + away
        } else {
            y - away
        }
    }

    /// Leiste zeigen oder verstecken (nur bei „automatisch ausblenden“)
    fn update_bar_reveal(&mut self, now: u64) {
        let want = if self.dock_hides() {
            let (_, y) = self.pointer;
            let edge = y >= (self.h - 1 - self.px(2.0)) as f32;
            let near = self.bar_vis.to > 0.5 && y >= (self.h - self.px(96.0) - self.px(self.settings.num("bar.height", 38.0))) as f32;
            let empty = !self.windows.iter().any(|w| w.ws == self.ws && w.popup.is_none() && !w.closing && !w.minimized);
            edge || near || empty || self.peek.is_some() || self.overview.is_some() || self.lock.is_some()
        } else if !self.autohide() {
            true
        } else {
            let (_, y) = self.pointer;
            let bottom = self.bar_bottom();
            let edge = if bottom { y >= (self.h - 1 - self.px(2.0)) as f32 } else { y <= self.px(2.0) as f32 };
            let shown = self.bar_vis.to > 0.5;
            let full = {
                let h = self.bar_h();
                let m = self.bar_margin();
                if bottom {
                    y >= (self.h - h - 2 * m - self.px(12.0)) as f32
                } else {
                    y <= (h + 2 * m + self.px(12.0)) as f32
                }
            };
            let no_windows = !self.windows.iter().any(|w| w.ws == self.ws && w.popup.is_none() && !w.closing && !w.minimized);
            edge || (shown && full) || !matches!(self.overlay, Overlay::None) || no_windows || self.lock.is_some()
        };
        let to = if want { 1.0 } else { 0.0 };
        if (self.bar_vis.to - to).abs() > 0.01 {
            let d = if want { self.anim_ms(260) } else { self.anim_ms(320) };
            self.bar_vis.retarget(to, now, d, if want { anim::SOFT } else { anim::FLUID });
            self.bar_strip_damage();
            self.dock_strip_damage();
        }
    }

    fn dock_strip_damage(&mut self) {
        if self.dock_hides() {
            let h = self.px(self.settings.num("bar.height", 38.0) * 1.7 + 70.0);
            self.damage_over(Rect::new(0, self.h - h, self.w, h));
        }
    }

    /// Streifen, in dem sich die Leiste bewegt
    fn bar_strip_damage(&mut self) {
        let h = self.bar_h();
        let m = self.bar_margin();
        let span = h + 2 * m + self.px(40.0);
        let r = if self.bar_bottom() { Rect::new(0, self.h - span, self.w, span) } else { Rect::new(0, 0, self.w, span) };
        self.damage_over(r);
    }

    /// Apps in der Leiste: angeheftete (Reihenfolge aus `bar.pinned`) und geöffnete.
    fn bar_apps(&self) -> Vec<usize> {
        let list = self.settings.get("bar.pinned").to_string();
        let mut v: Vec<usize> = if list.is_empty() {
            // Noch nichts eingestellt: wie bisher die Vorgaben der Apps
            (0..self.apps.len()).filter(|&i| self.apps[i].pinned).collect()
        } else {
            list.split(',').filter_map(|id| self.apps.iter().position(|a| a.id == id.trim())).collect()
        };
        if !self.settings.bool("bar.running") {
            return v;
        }
        for w in self.windows.iter().filter(|w| w.popup.is_none()) {
            if let Some(i) = self.apps.iter().position(|a| a.matches(&w.app_id)) {
                if !v.contains(&i) {
                    v.push(i);
                }
            }
        }
        v
    }

    /// Alles in der Leiste wächst mit ihrer Höhe; passt es nicht mehr auf den Bildschirm, nur so weit es geht
    fn bar_scale(&self) -> f32 {
        let k = (self.settings.num("bar.height", 38.0) / 38.0).clamp(0.6, 2.2);
        let kinds = self.bar_kinds(k);
        let total = kinds.iter().map(|x| x.1).sum::<i32>() + self.bpx(2.0, k) * kinds.len() as i32 + self.bpx(12.0, k);
        let room = self.w - 2 * self.px(8.0);
        if total > room { k * room as f32 / total as f32 } else { k }
    }

    /// Maß in der Leiste beim Maßstab `k`
    fn bpx(&self, v: f32, k: f32) -> i32 {
        self.px(v * k)
    }

    /// Module der Leiste mit ihrer Breite
    fn bar_kinds(&self, k: f32) -> Vec<(BarKind, i32)> {
        let clock_w = self.fonts.bold().map(|f| f.measure(&self.clock_text, 13.0 * self.s * k)).unwrap_or(80.0 * k) as i32 + self.bpx(20.0, k);

        // Module in der eingestellten Reihenfolge (Einstellungen → Leiste)
        let mut kinds: Vec<(BarKind, i32)> = Vec::new();
        for m in lucent_ui::settings::bar_modules(&self.settings) {
            match m.as_str() {
                "logo" => kinds.push((BarKind::Logo, self.bpx(40.0, k))),
                "workspaces" => kinds.push((BarKind::Workspaces, self.bpx(78.0, k))),
                "apps" => {
                    for i in self.bar_apps() {
                        kinds.push((BarKind::App(i), self.bpx(34.0, k)));
                    }
                }
                "sep" => kinds.push((BarKind::Sep, self.bpx(13.0, k))),
                "media" => kinds.extend(self.media_width(k).map(|w| (BarKind::Media, w))),
                "tray" => kinds.push((BarKind::Tray, self.bpx(30.0, k))),
                "clipboard" => kinds.push((BarKind::Clipboard, self.bpx(34.0, k))),
                "control" => kinds.push((BarKind::Control, self.bpx(37.0, k))),
                "clock" => kinds.push((BarKind::Clock, clock_w)),
                "search" => kinds.push((BarKind::Search, self.bpx(34.0, k))),
                "power" => kinds.push((BarKind::Power, self.bpx(34.0, k))),
                m => {
                    if let Some(w) = lucent_ui::settings::spacer(m) {
                        kinds.push((BarKind::Space, self.bpx(w as f32, k)));
                    }
                }
            }
        }
        // Eine laufende Aufnahme steht immer da, am liebsten vor der Uhr
        if let Some(w) = self.record_width(k) {
            let i = kinds.iter().position(|k| k.0 == BarKind::Clock).unwrap_or(kinds.len());
            kinds.insert(i, (BarKind::Record, w));
        }
        // Trennstriche nicht doppelt und nicht am Rand
        let mut cleaned: Vec<(BarKind, i32)> = Vec::new();
        for k in kinds {
            if k.0 == BarKind::Sep && cleaned.last().is_none_or(|l| l.0 == BarKind::Sep) {
                continue;
            }
            cleaned.push(k);
        }
        while cleaned.last().is_some_and(|l| l.0 == BarKind::Sep) {
            cleaned.pop();
        }
        let mut kinds = cleaned;
        if kinds.is_empty() {
            // Ganz leer geht nicht: das Logo bleibt, sonst kommt man nicht mehr ins Menü
            kinds.push((BarKind::Logo, self.bpx(40.0, k)));
        }
        kinds
    }

    fn bar_items(&self) -> Vec<BarItem> {
        if self.fullscreen().is_some() {
            return Vec::new(); // im Vollbild ist keine Leiste da
        }
        if !self.classic() {
            let mut v = self.menu_items();
            v.extend(self.dock_items());
            return v;
        }
        let bh = self.bar_h();
        let k = self.bar_scale();
        let ih = self.bpx(30.0, k);
        let top = self.bar_y();
        let iy = top + (bh - ih) / 2;
        let kinds = self.bar_kinds(k);
        let gap = self.bpx(2.0, k);
        if self.bar_full() {
            // Links Logo, Arbeitsflächen und Apps; rechts Status und Uhr
            let right = |k: &BarKind| matches!(k, BarKind::Media | BarKind::Record | BarKind::Tray | BarKind::Clipboard | BarKind::Control | BarKind::Clock | BarKind::Search | BarKind::Power);
            let trim = |mut v: Vec<(BarKind, i32)>| {
                while v.first().is_some_and(|l| l.0 == BarKind::Sep) {
                    v.remove(0);
                }
                while v.last().is_some_and(|l| l.0 == BarKind::Sep) {
                    v.pop();
                }
                v
            };
            // Trennstriche gehören zur Gruppe des vorigen Moduls
            let mut left = Vec::new();
            let mut rgt = Vec::new();
            let mut last_right = false;
            for k in kinds {
                let is_r = if matches!(k.0, BarKind::Sep | BarKind::Space) { last_right } else { right(&k.0) };
                last_right = is_r;
                if is_r {
                    rgt.push(k);
                } else {
                    left.push(k);
                }
            }
            let (left, rgt) = (trim(left), trim(rgt));
            let edge = self.px(8.0);
            let mut out = Vec::new();
            let mut x = edge;
            for (kind, w) in left {
                out.push(BarItem { kind, rect: Rect::new(x, iy, w, ih) });
                x += w + gap;
            }
            let total: i32 = rgt.iter().map(|k| k.1).sum::<i32>() + gap * (rgt.len() as i32 - 1).max(0);
            let mut x = self.w - edge - total;
            for (kind, w) in rgt {
                out.push(BarItem { kind, rect: Rect::new(x, iy, w, ih) });
                x += w + gap;
            }
            return out;
        }
        let total: i32 = kinds.iter().map(|k| k.1).sum::<i32>() + gap * (kinds.len() as i32 - 1);
        let mut x = (self.w - total) / 2;
        kinds
            .into_iter()
            .map(|(kind, w)| {
                let r = Rect::new(x, iy, w, ih);
                x += w + gap;
                BarItem { kind, rect: r }
            })
            .collect()
    }

    fn draw_bar(&mut self, cv: &mut Canvas) {
        if !self.classic() {
            self.draw_menubar(cv);
            return self.draw_dock(cv);
        }
        self.sync_bars(self.frame_now);
        let rise = self.enter_rise(self.bar_bottom());
        let mut bar = self.bar_rect().translate(0, rise);
        if !self.bar_full() {
            // Die Insel wird weich breiter und schmaler
            let (a, b) = (self.slide_bar.get("<", self.frame_now).0, self.slide_bar.get(">", self.frame_now).0);
            bar = Rect::new(bar.x + a, bar.y, (bar.w + b - a).max(bar.h), bar.h);
        }
        if !bar.overlaps(&cv.clip()) {
            return;
        }
        let k = self.bar_scale();
        let s = self.s * k;
        if self.bar_full() {
            // Durchgehend: durchscheinender Streifen mit feiner Linie zum Bild
            glass::panel(cv, bar, 0.0, &self.pal, false);
            let line = if self.bar_bottom() { Rect::new(0, bar.y, bar.w, 1) } else { Rect::new(0, bar.bottom() - 1, bar.w, 1) };
            cv.fill_rect(line, self.pal.fg.with_alpha(0.08));
        } else {
            glass::panel(cv, bar, bar.h as f32 / 2.0, &self.pal, false);
        }
        let items = self.bar_items();
        let focused_app = self.focused().and_then(|id| self.windows.iter().find(|w| w.id == id)).map(|w| w.app_id.clone());
        for (r, t, g) in self.slide_bar.ghosts(self.frame_now) {
            self.draw_ghost(cv, r.translate(0, rise), t, &g, self.bpx(20.0, k), self.pal.text);
        }
        for (i, it) in items.iter().enumerate() {
            let (dx, grow) = self.slide_bar.get(&self.bar_key(it.kind, i), self.frame_now);
            let r = it.rect.translate(dx, rise);
            let hovered = self.bar_hover == Some(i) && it.kind != BarKind::Sep;
            let active = matches!(it.kind, BarKind::App(a) if focused_app.as_ref().is_some_and(|f| self.apps[a].matches(f)));
            if active {
                cv.fill_rrect(r, r.h as f32 / 2.0, &Paint::Solid(self.pal.active_bg), false);
            } else if hovered {
                cv.fill_rrect(r, r.h as f32 / 2.0, &Paint::Solid(self.pal.hover), false);
            }
            let cy = r.y + r.h / 2;
            match it.kind {
                BarKind::Logo => {
                    let sz = self.bpx(19.0, k);
                    self.icons.draw(cv, Icon::Logo, r.x + self.bpx(9.0, k), cy - sz / 2, sz, self.pal.accent);
                }
                BarKind::Search | BarKind::Power => {
                    let sz = self.bpx(17.0, k);
                    let icon = if it.kind == BarKind::Search { Icon::Search } else { Icon::Power };
                    self.icons.draw(cv, icon, r.x + (r.w - sz) / 2, cy - sz / 2, sz, self.pal.text);
                }
                BarKind::Sep => {
                    let lh = self.bpx(16.0, k);
                    cv.fill_rect(Rect::new(r.x + r.w / 2, cy - lh / 2, 1.max(self.bpx(1.0, k)), lh), self.pal.fg.with_alpha(0.16));
                }
                BarKind::App(a) => {
                    // Symbol unter dem Zeiger wird etwas größer (federnd)
                    let lift = [&self.bar_lift, &self.bar_drop].iter().filter(|l| l.0 == Some(i)).map(|l| l.1.value(self.frame_now)).fold(0.0, f32::max);
                    let sz = self.bpx((20.0 + 4.0 * lift) * grow, k).max(1);
                    apps::draw_icon(cv, self.fonts.bold(), &self.apps[a].icon, &self.apps[a].name, self.apps[a].image.as_deref(), r.x + (r.w - sz) / 2, cy - sz / 2, sz);
                    // Punkt unter geöffneten Apps
                    if self.windows.iter().any(|w| self.apps[a].matches(&w.app_id)) && !active {
                        cv.fill_circle((r.x + r.w / 2) as f32, (r.bottom() - self.bpx(2.0, k)) as f32, 1.5 * s, self.pal.fg.with_alpha(0.7));
                    }
                }
                BarKind::Workspaces => {
                    for i in 0..WORKSPACES {
                        let cx = self.ws_dot_x(r, i) as f32;
                        let used = self.windows.iter().any(|w| w.ws == i && !w.closing);
                        if i == self.ws {
                            // Die Markierung gleitet von der vorherigen Arbeitsfläche herüber
                            let t = self.ws_anim.value(self.frame_now).clamp(0.0, 1.05);
                            let from = self.ws_dot_x(r, self.ws_from) as f32;
                            let cx = from + (cx - from) * t;
                            let pw = 14.0 * s;
                            let pr = Rect::new((cx - pw / 2.0) as i32, cy - self.bpx(3.0, k), pw as i32, self.bpx(6.0, k));
                            cv.fill_rrect(pr, pr.h as f32 / 2.0, &Paint::Solid(self.pal.accent), false);
                        } else {
                            let c = self.pal.fg.with_alpha(if used { 0.75 } else { 0.28 });
                            cv.fill_circle(cx, cy as f32, 3.0 * s, c);
                        }
                    }
                }
                BarKind::Clipboard => {
                    let sz = self.bpx(16.0, k);
                    self.icons.draw(cv, Icon::Clipboard, r.x + (r.w - sz) / 2, cy - sz / 2, sz, self.pal.text);
                }
                BarKind::Media => self.draw_media_module(cv, r, self.pal.text, k),
                BarKind::Record => self.draw_record(cv, r, self.pal.text, k),
                BarKind::Tray => {
                    let sz = self.bpx(15.0, k);
                    let open = matches!(self.overlay, Overlay::Quick { kind: QuickKind::Apps, .. });
                    self.icons.draw(cv, if open { Icon::ChevronDown } else { Icon::ChevronUp }, r.x + (r.w - sz) / 2, cy - sz / 2, sz, self.pal.text);
                }
                BarKind::Control => {
                    let sz = self.bpx(18.0, k);
                    self.icons.draw(cv, Icon::Control, r.x + (r.w - sz) / 2, cy - sz / 2, sz, self.pal.text);
                }
                BarKind::Clock => {
                    if let Some(f) = self.fonts.bold() {
                        let size = 13.0 * s;
                        let base = cy as f32 + (f.ascent(size) + f.descent(size)) / 2.0;
                        f.draw(cv, (r.x + self.bpx(10.0, k)) as f32, base, &self.clock_text.clone(), size, self.pal.text);
                    }
                    if self.notes.unread > 0 {
                        cv.fill_circle((r.x + self.bpx(4.0, k)) as f32, cy as f32, 2.5 * s, self.pal.accent);
                    }
                }
                _ => {}
            }
        }
    }

    fn ws_dot_x(&self, r: Rect, i: u8) -> i32 {
        let k = self.bar_scale();
        let step = (r.w - self.bpx(8.0, k)) / WORKSPACES as i32;
        r.x + self.bpx(4.0, k) + step * i as i32 + step / 2
    }

    // ------------------------------------------------------------------ Suche & Menü

    fn search_rect(&self) -> Rect {
        let w = self.px(640.0).min(self.w - self.px(40.0));
        let x = (self.w - w) / 2;
        let y = (self.h as f32 * 0.18) as i32;
        let n = match &self.overlay {
            Overlay::Search { hits, .. } => hits.len().min(8) as i32,
            _ => 0,
        };
        let mut h = self.px(14.0) * 2 + self.px(46.0);
        if n > 0 {
            h += self.px(10.0) + n * self.px(40.0);
        }
        Rect::new(x, y, w, h)
    }

    /// Wie `search_rect`, aber mit der federnden Höhe (beim Zeichnen)
    fn search_rect_now(&mut self, now: u64) -> Rect {
        let r = self.search_rect();
        let h = self.sfx.to("h", r.h as f32, now, self.anim_ms(380), anim::SPRING);
        Rect::new(r.x, r.y, r.w, h.round().max(1.0) as i32)
    }

    fn menu_rect(&self) -> Rect {
        let bar = self.bar_rect();
        let entries = self.open_menu_entries();
        let h: i32 = entries.iter().map(|e| if e.act.is_some() { self.px(34.0) } else { self.px(9.0) }).sum::<i32>() + self.px(6.0) * 2;
        if let (Overlay::Menu { which: dock::CTX, .. }, Some((_, x, y))) = (&self.overlay, &self.ctx) {
            // Am Symbol bzw. am Zeiger, immer ganz auf dem Bildschirm
            let (w, m) = (self.px(230.0), self.px(8.0));
            return Rect::new((*x).clamp(m, (self.w - w - m).max(m)), (*y).clamp(m, (self.h - h - m).max(m)), w, h);
        }
        let w = self.px(if self.classic() { 250.0 } else { 290.0 });
        let y = if self.bar_bottom() { bar.y - self.px(8.0) - h } else { bar.bottom() + self.px(8.0) };
        let x = match self.overlay {
            Overlay::Menu { which, .. } if !self.classic() => {
                let kind = if which == 0 { BarKind::Logo } else { BarKind::Menu(which) };
                self.menu_items().iter().find(|i| i.kind == kind).map(|i| i.rect.x).unwrap_or(self.px(8.0)).min(self.w - w - self.px(8.0))
            }
            _ => bar.x,
        };
        Rect::new(x, y - if self.classic() { 0 } else { self.px(4.0) }, w, h)
    }

    fn overlay_rect(&self) -> Rect {
        match self.overlay {
            Overlay::None => Rect::default(),
            Overlay::Search { .. } => {
                // Beim Schrumpfen noch die alte, größere Fläche mitnehmen
                let r = self.search_rect();
                let h = self.sfx.get("h", self.now()).map_or(r.h, |h| (h.ceil() as i32).max(r.h));
                Rect::new(r.x, r.y, r.w, h)
            }
            Overlay::Menu { .. } => self.menu_rect(),
            Overlay::Quick { .. } => self.pane_area(),
        }
    }

    pub fn overlay_damage(&mut self) {
        let pad = self.px(40.0);
        let r = self.overlay_rect().inset(-pad);
        let last = self.ov_last;
        self.damage_over(r.union(&last));
        self.ov_last = r;
    }

    pub fn open_search(&mut self, now: u64) {
        self.close_register(now, false);
        self.overlay = Overlay::Search { query: String::new(), sel: 0, hits: Vec::new(), all: false };
        self.sfx = Default::default();
        self.typed.clear();
        self.s_active = now;
        self.start_overlay(now);
        // Der Desktop dunkelt dahinter leicht ab
        self.damage_all();
    }

    /// Bewegt sich in der Suche etwas (Zeilen, Lupe, Buchstaben, Einfügemarke)?
    fn search_moving(&self, now: u64) -> bool {
        matches!(self.overlay, Overlay::Search { .. })
            && (self.sfx.running(now) || self.lens.running(now) || now < self.s_active + 8000 && self.settings.bool("anim.enabled"))
    }

    /// Ein Zeichen kam dazu (`add`) oder ging weg: Lupe zuckt, Buchstabe hüpft herein
    fn search_typed(&mut self, add: bool, now: u64) {
        if add {
            self.typed.push(now);
        } else {
            self.typed.pop();
        }
        self.s_active = now;
        let v = self.lens.value(now);
        self.lens = Anim::new(v, 0.0, if add { 0.0045 } else { -0.003 }, now, self.anim_ms(320), anim::SPRING);
    }

    fn open_menu_entries(&self) -> Vec<MenuEntry> {
        self.menu_entries(if let Overlay::Menu { which, .. } = self.overlay { which } else { 0 })
    }

    fn open_menu(&mut self, now: u64) {
        self.open_menu_of(0, now);
    }

    fn open_menu_of(&mut self, which: u8, now: u64) {
        if !matches!(self.overlay, Overlay::None) {
            self.overlay_damage();
        }
        self.overlay = Overlay::Menu { which, hover: None };
        self.start_overlay(now);
    }

    fn start_overlay(&mut self, now: u64) {
        self.close_peek(now);
        // Neu installierte Apps (lucent-box) sofort zeigen
        self.check_new_apps();
        self.apps = apps::load();
        // Beim Schließen erneut geöffnet: vom jetzigen Zustand aus weiter
        let again = std::mem::take(&mut self.ov_closing);
        if !again {
            self.ov_anim = Anim::fixed(0.0);
        }
        self.ov_anim.go(1.0, now, self.anim_ms(380), anim::SPRING);
        self.control_appear(again, now);
        self.overlay_damage();
    }

    pub fn close_overlay(&mut self, now: u64) {
        if matches!(self.overlay, Overlay::None) || self.ov_closing {
            return;
        }
        self.ov_closing = true;
        self.ov_anim.go(0.0, now, self.anim_ms(220), anim::EXIT);
        self.control_vanish(now);
        self.overlay_damage();
    }

    fn anim_ms(&self, ms: u64) -> u64 {
        if !self.settings.bool("anim.enabled") {
            return 0;
        }
        (ms as f32 / self.settings.num("anim.speed", 1.0).clamp(0.25, 4.0)) as u64
    }

    fn update_hits(&mut self) {
        let before: Vec<String> = match &self.overlay {
            Overlay::Search { hits, .. } => hits.iter().map(|h| format!("{}\u{1}{}", h.title, h.sub)).collect(),
            _ => Vec::new(),
        };
        self.update_hits_inner();
        let Overlay::Search { hits, .. } = &self.overlay else { return };
        let after: Vec<String> = hits.iter().map(|h| format!("{}\u{1}{}", h.title, h.sub)).collect();
        for k in before.iter().filter(|k| !after.contains(k)) {
            self.sfx.forget(&format!("a{k}"));
            self.sfx.forget(&format!("y{k}"));
        }
    }

    fn update_hits_inner(&mut self) {
        let Overlay::Search { query, hits, sel, all } = &mut self.overlay else { return };
        hits.clear();
        *sel = 0;
        let q = query.trim();
        if q.is_empty() {
            if *all {
                for a in &self.apps {
                    hits.push(Hit { title: a.name.clone(), sub: "App", icon: HitIcon::App(a.icon.clone(), a.name.clone(), a.image.clone()), action: Some(Action::Launch(a.exec.clone())) });
                }
            }
            return;
        }
        if let Some(v) = calc::eval(q) {
            hits.push(Hit { title: format!("= {}", calc::format(v)), sub: "Rechner", icon: HitIcon::Calc, action: None });
        }
        let mut scored: Vec<(u32, &App)> = self.apps.iter().filter_map(|a| apps::score(a, q).map(|s| (s, a))).collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.name.cmp(&b.1.name)));
        for (_, a) in scored {
            hits.push(Hit { title: a.name.clone(), sub: "App", icon: HitIcon::App(a.icon.clone(), a.name.clone(), a.image.clone()), action: Some(Action::Launch(a.exec.clone())) });
        }
        let ql = q.to_lowercase();
        let sys: [(&str, &str, Icon, Action); 7] = [
            ("Alle Fenster zeigen", "alle fenster mission control übersicht", Icon::Apps, Action::Overview),
            ("Bildschirmfoto", "bildschirmfoto screenshot foto aufnahme", Icon::Image, Action::Shot),
            ("Sperren", "sperren lock bildschirm", Icon::Lock, Action::Lock),
            ("Ruhemodus", "ruhemodus schlafen energie sparen standby suspend sleep", Icon::Moon, Action::Sleep),
            ("Neu starten", "neu starten neustart reboot restart", Icon::Restart, Action::Reboot),
            ("Neustart ins BIOS", "bios uefi firmware neustart setup", Icon::Cpu, Action::Bios),
            ("Ausschalten", "ausschalten herunterfahren shutdown poweroff", Icon::Power, Action::PowerOff),
        ];
        for (t, kw, ic, act) in sys {
            if act == Action::Bios && !dock::bios_ready() {
                continue;
            }
            if t.to_lowercase().starts_with(&ql) || kw.split_whitespace().any(|w| w.starts_with(&ql)) {
                hits.push(Hit { title: t.into(), sub: "System", icon: HitIcon::Sym(ic), action: Some(act) });
            }
        }
        hits.truncate(7);
    }

    /// Inhalt der Suche ohne Glas (wird für die Animation skaliert gezeichnet).
    fn draw_search_content(&mut self, cv: &mut Canvas, r: Rect, opacity: f32) {
        let Overlay::Search { query, sel, hits, .. } = &self.overlay else { return };
        let (query, sel, hits) = (query.clone(), *sel, hits.clone());
        let s = self.s;
        let now = self.frame_now;
        let p = self.px(14.0);
        let field = Rect::new(r.x + p, r.y + p, r.w - 2 * p, self.px(46.0));
        let typing = !query.is_empty();
        // Rand färbt sich, sobald getippt wird; der Platzhalter gleitet weg
        let edge = self.sfx.to("edge", if typing { 1.0 } else { 0.0 }, now, self.anim_ms(300), anim::FLUID);
        let ph = self.sfx.to("ph", if typing { 0.0 } else { 1.0 }, now, self.anim_ms(320), anim::FLUID);
        cv.fill_rrect(field, 12.0 * s, &Paint::Solid(self.pal.hover.mul_alpha(opacity * (1.0 + 0.3 * edge))), true);
        cv.stroke_rrect(field, 12.0 * s, 1.0 + 0.5 * edge, &Paint::Solid(self.pal.border.mix(self.pal.accent, edge).mul_alpha(opacity)), true);
        // Lupe zuckt bei jedem Tastendruck
        let isz = (self.px(18.0) as f32 * (1.0 + self.lens.value(now))).round() as i32;
        let ix = field.x + self.px(23.0) - isz / 2;
        self.icons.draw(cv, Icon::Search, ix, field.y + (field.h - isz) / 2, isz.max(2), self.pal.text_dim.mix(self.pal.accent, edge * 0.6).mul_alpha(opacity));
        if let Some(f) = self.fonts.ui() {
            let size = 17.0 * s;
            let base = field.y as f32 + field.h as f32 / 2.0 + (f.ascent(size) + f.descent(size)) / 2.0;
            let tx = (field.x + self.px(44.0)) as f32;
            if ph > 0.01 {
                f.draw(cv, tx + (1.0 - ph) * 14.0 * s, base, "Suchen …", size, self.pal.text_dim.mul_alpha(opacity * ph));
            }
            // Jeder neue Buchstabe hüpft von unten herein
            let ms = self.anim_ms(300);
            let mut end = tx;
            for (k, ch) in query.chars().enumerate() {
                let at = self.typed.get(k).copied().unwrap_or(0);
                let a = Anim::new(9.0 * s, 0.0, 0.0, at, ms, anim::SPRING);
                let (dy, grow) = if ms == 0 { (0.0, 1.0) } else { (a.value(now), 1.0 - a.value(now) / (9.0 * s) * 0.35) };
                let cs = size * grow;
                end = f.draw(cv, end, base + dy, &ch.to_string(), cs, self.pal.text.mul_alpha(opacity)) + (size - cs) * 0.5;
            }
            // Einfügemarke atmet, solange getippt wird
            let breathe = if now < self.s_active + 8000 && ms > 0 { 0.55 + 0.45 * ((now.saturating_sub(self.s_active)) as f32 / 170.0).cos() } else { 1.0 };
            cv.fill_rect(Rect::new(end as i32 + 1, (base - f.ascent(size)) as i32 + 1, self.px(2.0).max(1), (f.ascent(size) - f.descent(size)) as i32 - 2), self.pal.accent.mul_alpha(opacity * breathe));
        }
        let top = field.bottom() + self.px(10.0);
        let rowh = self.px(40.0);
        let ms = self.anim_ms(420);
        // Auswahlbalken gleitet zur gewählten Zeile
        if !hits.is_empty() {
            // Relativ zur Fläche: beim Öffnen wird sie an anderer Stelle (verkleinert) gezeichnet
            let sy = self.sfx.to("sel", (top - r.y + sel as i32 * rowh) as f32, now, self.anim_ms(300), anim::SPRING);
            let bar = Rect::new(field.x, r.y + sy.round() as i32, field.w, rowh);
            cv.fill_rrect(bar, 10.0 * s, &Paint::Solid(self.pal.accent.with_alpha(0.85 * opacity)), true);
        }
        for (i, hit) in hits.iter().enumerate() {
            // Neue Zeilen gleiten nacheinander herein, die übrigen rutschen an ihren Platz
            let key = format!("{}\u{1}{}", hit.title, hit.sub);
            let target = (top - r.y + i as i32 * rowh) as f32;
            if self.sfx.get(&format!("a{key}"), now).is_none() {
                let delay = (i as u64 * 28).min(200);
                self.sfx.start(&format!("a{key}"), 0.0, 1.0, now + delay, ms, anim::SPRING);
                self.sfx.start(&format!("y{key}"), target + 10.0 * s, target, now + delay, ms, anim::SPRING);
            }
            let y = self.sfx.to(&format!("y{key}"), target, now, ms, anim::SPRING);
            let appear = self.sfx.get(&format!("a{key}"), now).unwrap_or(1.0).clamp(0.0, 1.0);
            let opacity = opacity * appear;
            if opacity < 0.01 {
                continue;
            }
            let row = Rect::new(field.x + ((1.0 - appear) * -14.0 * s) as i32, r.y + y.round() as i32, field.w, rowh);
            let y = row.y;
            let selected = i == sel;
            let isz = self.px(26.0);
            let ix = row.x + self.px(10.0);
            let iy = row.y + (rowh - isz) / 2;
            match &hit.icon {
                HitIcon::App(icon, name, img) => apps::draw_icon(cv, self.fonts.bold(), icon, name, img.as_deref(), ix, iy, isz),
                HitIcon::Sym(ic) => {
                    cv.fill_rrect(Rect::new(ix, iy, isz, isz), isz as f32 * 0.23, &Paint::Solid(self.pal.fg.with_alpha(0.12 * opacity)), true);
                    let ss = self.px(16.0);
                    self.icons.draw(cv, *ic, ix + (isz - ss) / 2, iy + (isz - ss) / 2, ss, self.pal.text.mul_alpha(opacity));
                }
                HitIcon::Calc => {
                    cv.fill_rrect(Rect::new(ix, iy, isz, isz), isz as f32 * 0.23, &Paint::Solid(Color::rgb(0xFF, 0x9F, 0x0A).mul_alpha(opacity)), true);
                    if let Some(f) = self.fonts.bold() {
                        let fs = 15.0 * s;
                        let w = f.measure("=", fs);
                        f.draw(cv, ix as f32 + (isz as f32 - w) / 2.0, iy as f32 + isz as f32 / 2.0 + f.ascent(fs) * 0.36, "=", fs, Color::WHITE.mul_alpha(opacity));
                    }
                }
            }
            let fg = if selected { Color::WHITE } else { self.pal.text };
            let dim = if selected { Color::WHITE.with_alpha(0.8) } else { self.pal.text_dim };
            if let Some(f) = self.fonts.ui() {
                let size = 14.0 * s;
                let base = row.y as f32 + rowh as f32 / 2.0 + (f.ascent(size) + f.descent(size)) / 2.0;
                let tw = row.w as f32 - self.px(120.0) as f32;
                let t = f.ellipsize(&hit.title, size, tw);
                f.draw(cv, (ix + isz + self.px(12.0)) as f32, base, &t, size, fg.mul_alpha(opacity));
                let ss = 12.0 * s;
                let sw = f.measure(hit.sub, ss);
                f.draw(cv, row.right() as f32 - self.px(12.0) as f32 - sw, base, hit.sub, ss, dim.mul_alpha(opacity));
            }
            let _ = y;
        }
    }

    fn draw_menu_content(&mut self, cv: &mut Canvas, r: Rect, opacity: f32) {
        let hover = match self.overlay {
            Overlay::Menu { hover, .. } => hover,
            _ => None,
        };
        let s = self.s;
        let mut y = r.y + self.px(6.0);
        for (i, e) in self.open_menu_entries().iter().enumerate() {
            if e.act.is_none() {
                cv.fill_rect(Rect::new(r.x + self.px(12.0), y + self.px(4.0), r.w - self.px(24.0), 1), self.pal.line.mul_alpha(opacity * 1.5));
                y += self.px(9.0);
                continue;
            }
            let row = Rect::new(r.x + self.px(6.0), y, r.w - self.px(12.0), self.px(34.0));
            let hot = hover == Some(i);
            if hot {
                cv.fill_rrect(row, 8.0 * s, &Paint::Solid(self.pal.accent.with_alpha(0.85 * opacity)), true);
            }
            let fg = if hot { Color::WHITE } else { self.pal.text };
            let mut tx = row.x + self.px(12.0);
            if let Some(ic) = e.icon {
                let sz = self.px(16.0);
                self.icons.draw(cv, ic, tx, row.y + (row.h - sz) / 2, sz, fg.mul_alpha(opacity));
            }
            if e.icon.is_some() || self.classic() {
                tx += self.px(26.0);
            }
            if let Some(f) = self.fonts.ui() {
                let size = 14.0 * s;
                let base = row.y as f32 + row.h as f32 / 2.0 + (f.ascent(size) + f.descent(size)) / 2.0;
                let hs = 12.0 * s;
                let hw = f.measure(&e.hint, hs);
                f.draw(cv, row.right() as f32 - self.px(10.0) as f32 - hw, base, &e.hint, hs, (if hot { Color::WHITE.with_alpha(0.8) } else { self.pal.text_dim }).mul_alpha(opacity));
                f.draw(cv, tx as f32, base, &f.ellipsize(&e.label, size, row.right() as f32 - tx as f32 - hw - self.px(18.0) as f32), size, fg.mul_alpha(opacity));
            }
            y += row.h;
        }
    }

    fn menu_hit(&self, x: f32, y: f32) -> Option<usize> {
        let r = self.menu_rect();
        if !r.contains(x as i32, y as i32) {
            return None;
        }
        let mut yy = r.y + self.px(6.0);
        for (i, e) in self.open_menu_entries().iter().enumerate() {
            let h = if e.act.is_some() { self.px(34.0) } else { self.px(9.0) };
            if (y as i32) >= yy && (y as i32) < yy + h {
                return if e.act.is_some() { Some(i) } else { None };
            }
            yy += h;
        }
        None
    }

    fn draw_overlay(&mut self, cv: &mut Canvas, now: u64) {
        if matches!(self.overlay, Overlay::None) {
            return;
        }
        let t = self.ov_anim.value(now);
        if self.ov_closing && !self.ov_anim.running(now) {
            self.overlay = Overlay::None;
            return;
        }
        let search = matches!(self.overlay, Overlay::Search { .. });
        if search {
            let a = t.clamp(0.0, 1.0);
            if a > 0.005 {
                cv.fill_rect(cv.clip(), Color::rgba(10, 8, 26, 0.26 * a));
            }
        }
        let full = if search { self.search_rect_now(now) } else { self.overlay_rect() };
        if !full.inset(-self.px(40.0)).overlaps(&cv.clip()) {
            return;
        }
        // Auftauchen: von 86 % auf 100 % skalieren und einblenden.
        let scale = 0.86 + 0.14 * t;
        let opacity = (t * 1.6).clamp(0.0, 1.0);
        let sw = (full.w as f32 * scale) as i32;
        let sh = (full.h as f32 * scale) as i32;
        let r = Rect::new(full.x + (full.w - sw) / 2, full.y + (full.h - sh) / 2, sw, sh);
        let radius = match self.overlay {
            Overlay::Search { .. } => (self.settings.num("windows.radius", 14.0) + 8.0) * self.s,
            _ => 18.0 * self.s,
        };
        let r = match self.overlay {
            // Aus dem Symbol in der Leiste heraus
            Overlay::Quick { kind, hover } if kind.in_control() => return self.draw_pane(cv, kind, hover, now),
            Overlay::Quick { .. } => self.from_icon(full, scale),
            _ => r,
        };
        let before = if opacity < 1.0 { Some(cv.snapshot(r)) } else { None };
        glass::panel(cv, r, radius * scale, &self.pal, true);
        if (scale - 1.0).abs() < 0.005 {
            match self.overlay {
                Overlay::Search { .. } => self.draw_search_content(cv, full, 1.0),
                Overlay::Menu { .. } => self.draw_menu_content(cv, full, 1.0),
                Overlay::Quick { .. } => self.draw_quick_content(cv, full),
                Overlay::None => {}
            }
        } else {
            // Inhalt in ein eigenes Bild zeichnen und skaliert einblenden.
            let mut img = Image::new(full.w, full.h);
            {
                let mut c = img.canvas();
                let local = Rect::new(0, 0, full.w, full.h);
                match self.overlay {
                    Overlay::Search { .. } => self.draw_search_content(&mut c, local, 1.0),
                    Overlay::Menu { .. } => self.draw_menu_content(&mut c, local, 1.0),
                    Overlay::Quick { .. } => self.draw_quick_content(&mut c, local),
                    Overlay::None => {}
                }
            }
            cv.draw_image_scaled(&img, r, 1.0);
        }
        if let Some(b) = before {
            fade_over(cv, &b, r, opacity);
        }
    }

    // ------------------------------------------------------------ Fensterwechsler

    pub fn switcher_open(&self) -> bool {
        self.switcher.as_ref().map(|s| !s.closing).unwrap_or(false)
    }

    /// Alt+Tab / ⌘Tab: Wechsler öffnen bzw. eins weiter (rückwärts mit Umschalt)
    fn switcher_step(&mut self, back: bool, now: u64) {
        if !self.switcher_open() {
            // Nur die aktuelle Arbeitsfläche, zuletzt benutzte zuerst
            let ids: Vec<u32> = self.windows.iter().rev().filter(|w| !w.closing && w.popup.is_none() && w.ws == self.ws).map(|w| w.id).collect();
            if ids.is_empty() {
                return;
            }
            let sel = if ids.len() > 1 { if back { ids.len() - 1 } else { 1 } } else { 0 };
            let open = Anim::new(0.0, 1.0, 0.0, now, self.anim_ms(340), anim::SPRING);
            self.switcher = Some(Switcher { ids, sel, anim: open, turn: Anim::fixed(0.0), closing: false, stage: None });
            self.damage_all();
            return;
        }
        self.switcher_move(if back { -1 } else { 1 }, now);
    }

    fn switcher_move(&mut self, d: i32, now: u64) {
        let dur = self.anim_ms(260);
        if let Some(sw) = &mut self.switcher {
            let n = sw.ids.len() as i32;
            if n < 2 {
                return;
            }
            sw.sel = ((sw.sel as i32 + d).rem_euclid(n)) as usize;
            // Ring dreht sich vom alten Platz weiter (weich, ohne Sprung)
            sw.turn = Anim::new(sw.turn.value(now) - d as f32, 0.0, sw.turn.velocity(now), now, dur, anim::SOFT);
        }
        let r = self.switcher_area();
        self.add_damage(r);
    }

    /// Tasten, solange der Wechsler offen ist. true = verbraucht
    fn switcher_key(&mut self, key: Key, now: u64) -> bool {
        match key {
            Key::Escape => self.switcher_close(now),
            Key::Right | Key::Down => self.switcher_move(1, now),
            Key::Left | Key::Up => self.switcher_move(-1, now),
            Key::Enter => self.switcher_commit(now),
            _ => return false,
        }
        true
    }

    fn switcher_close(&mut self, now: u64) {
        let dur = self.anim_ms(160);
        if let Some(sw) = &mut self.switcher {
            if sw.closing {
                return;
            }
            sw.closing = true;
            sw.anim.go(0.0, now, dur, anim::EXIT);
        }
        self.damage_all();
    }

    /// Gewähltes Fenster nach vorn holen und schließen
    fn switcher_commit(&mut self, now: u64) {
        if !self.switcher_open() {
            return;
        }
        let id = self.switcher.as_ref().map(|s| s.ids[s.sel]);
        self.switcher_close(now);
        let Some(id) = id else { return };
        let Some(ws) = self.windows.iter().find(|w| w.id == id && !w.closing).map(|w| w.ws) else { return };
        if ws != self.ws {
            self.switch_ws(ws);
        }
        self.restore(id, now);
        self.focus(id);
    }

    /// Für Messungen: Wechsler öffnen („auf“), weiterdrehen („weiter“) oder Auswahl übernehmen
    pub fn bench_switcher(&mut self, what: &str, now: u64) {
        match what {
            "zu" => self.switcher_commit(now),
            _ => self.switcher_step(false, now),
        }
    }

    /// Mitte, Ringradius und Kreisgröße
    fn switcher_geo(&self, n: usize) -> (f32, f32, f32, f32) {
        let s = self.s;
        let cx = self.w as f32 / 2.0;
        let cy = self.h as f32 / 2.0;
        let ring = (self.h.min(self.w) as f32 * 0.30).min(300.0 * s);
        // Kreise werden kleiner, wenn viele Fenster auf den Ring müssen
        let fit = std::f32::consts::PI * ring / n.max(1) as f32 * 0.82;
        let disc = (64.0 * s).min(fit).max(28.0 * s);
        (cx, cy, ring, disc)
    }

    fn switcher_area(&self) -> Rect {
        let n = self.switcher.as_ref().map(|s| s.ids.len()).unwrap_or(1);
        let (cx, cy, ring, disc) = self.switcher_geo(n);
        let r = (ring + disc * 0.75 + 30.0 * self.s) as i32;
        // unten zusätzlich Platz für den Titel
        Rect::new(cx as i32 - r, cy as i32 - r, 2 * r, 2 * r + self.px(80.0))
    }

    /// Position von Eintrag i auf dem Ring (die Auswahl steht oben)
    fn switcher_pos(&self, i: usize, sel: usize, n: usize, turn: f32, spread: f32) -> (f32, f32) {
        let (cx, cy, ring, _) = self.switcher_geo(n);
        let k = (i as f32 - sel as f32 - turn).rem_euclid(n as f32);
        let a = -std::f32::consts::FRAC_PI_2 + k / n as f32 * std::f32::consts::TAU;
        (cx + a.cos() * ring * spread, cy + a.sin() * ring * spread)
    }

    fn switcher_hit(&self, x: f32, y: f32) -> Option<usize> {
        let sw = self.switcher.as_ref()?;
        let n = sw.ids.len();
        let (cx, cy, ring, disc) = self.switcher_geo(n);
        for i in 0..n {
            let (px, py) = self.switcher_pos(i, sw.sel, n, 0.0, 1.0);
            let rad = if i == sw.sel { disc * 0.62 } else { disc * 0.5 };
            if (x - px).hypot(y - py) <= rad {
                return Some(i);
            }
        }
        // Klick in die große Mitte nimmt die aktuelle Auswahl
        if (x - cx).hypot(y - cy) <= ring * 0.62 {
            return Some(sw.sel);
        }
        None
    }

    /// Bild kreisrund ausschneiden (Kantenglättung über den Abstand zum Rand)
    fn circle_image(src: &Image, d: i32) -> Image {
        let mut img = lucent_ui::wallpaper::cover(src, d, d);
        Self::round_edge(&mut img);
        img
    }

    fn round_edge(img: &mut Image) {
        let d = img.w;
        let r = d as f32 / 2.0;
        for y in 0..d {
            for x in 0..d {
                let dist = ((x as f32 + 0.5 - r).powi(2) + (y as f32 + 0.5 - r).powi(2)).sqrt();
                let cov = (r - dist + 0.5).clamp(0.0, 1.0);
                if cov < 1.0 {
                    let i = (y * d + x) as usize;
                    img.px[i] = lucent_ui::canvas::scale_px(img.px[i], (cov * 256.0) as u32);
                }
            }
        }
    }

    /// Einmal alles Aufwendige zeichnen: `cv` zeigt gerade den Desktop ohne den Wechsler
    fn switcher_stage(&self, cv: &Canvas, ids: &[u32]) -> Stage {
        let s = self.s;
        let (cx, cy, ring, disc_d) = self.switcher_geo(ids.len());
        let scene = cv.snapshot(Rect::new(0, 0, self.w, self.h));
        let mut dark = scene.clone();
        dark.canvas().fill_rect(Rect::new(0, 0, self.w, self.h), Color::BLACK.with_alpha(0.32));
        // Scheibe auf dem abgedunkelten Desktop zeichnen, dann kreisrund ausschneiden
        let rad = (ring + disc_d * 0.75) as i32;
        let margin = self.px(56.0);
        let size = 2 * (rad + margin);
        let (ox, oy) = (cx as i32 - rad - margin, cy as i32 - rad - margin);
        let mut full = dark.clone();
        {
            let mut c = full.canvas();
            let r = Rect::new(cx as i32 - rad, cy as i32 - rad, 2 * rad, 2 * rad);
            c.shadow(r, rad as f32, 40.0 * s, 10.0 * s, Color::BLACK.with_alpha(0.35));
            glass::circle(&mut c, cx as i32 as f32, cy as i32 as f32, rad as f32, &self.pal, false);
            let rr = ring as i32;
            c.stroke_rrect(Rect::new(cx as i32 - rr, cy as i32 - rr, 2 * rr, 2 * rr), rr as f32, 1.0 * s, &Paint::Solid(self.pal.fg.with_alpha(0.10)), false);
        }
        let mut disc = Image::new(size, size);
        disc.canvas().shadow(Rect::new(margin, margin, 2 * rad, 2 * rad), rad as f32, 40.0 * s, 10.0 * s, Color::BLACK.with_alpha(0.35));
        let cut = Self::round_cut(&full, ox + margin, oy + margin, 2 * rad);
        disc.canvas().draw_image(&cut, margin, margin, 1.0);
        // Knöpfe auf dem Ring: Glas, Schatten, Symbol. Der gewählte ist größer und farbig.
        let chips = ids.iter().map(|&id| (self.switcher_chip(id, disc_d, false, &full), self.switcher_chip(id, disc_d * 1.24, true, &full))).collect();
        Stage { scene, dark, disc, margin, chips, thumbs: ids.iter().map(|_| None).collect() }
    }

    /// Kreis mit dem Durchmesser `d` aus einem deckenden Bild
    fn round_cut(src: &Image, x: i32, y: i32, d: i32) -> Image {
        let mut img = Image::new(d, d);
        img.canvas().copy_image(src, -x, -y);
        Self::round_edge(&mut img);
        img
    }

    fn switcher_chip(&self, id: u32, d: f32, chosen: bool, full: &Image) -> Image {
        let s = self.s;
        let d = d as i32;
        let m = self.px(16.0);
        let mut img = Image::new(d + 2 * m, d + 2 * m);
        let r = Rect::new(m, m, d, d);
        let rad = d as f32 / 2.0;
        // Glas, wie es oben auf dem Ring aussieht
        let (cx, cy, ring, _) = self.switcher_geo(1);
        let (gx, gy) = (cx as i32 - d / 2, (cy - ring) as i32 - d / 2);
        let pad = self.px(50.0);
        let mut part = full.crop(Rect::new(gx - pad, gy - pad, d + 2 * pad, d + 2 * pad).intersect(&Rect::new(0, 0, full.w, full.h)));
        let (px, py) = (gx - (gx - pad).max(0), gy - (gy - pad).max(0));
        glass::circle(&mut part.canvas(), px as f32 + rad, py as f32 + rad, rad, &self.pal, true);
        let glas = Self::round_cut(&part, px, py, d);
        let mut c = img.canvas();
        c.shadow(r, rad, 10.0 * s, 3.0 * s, Color::BLACK.with_alpha(0.35));
        c.draw_image(&glas, m, m, 1.0);
        if chosen {
            c.fill_rrect(r, rad, &Paint::Solid(self.pal.accent.with_alpha(0.85)), false);
            c.stroke_rrect(r.inset(-self.px(3.0)), rad + 3.0 * s, 2.0 * s, &Paint::Solid(self.pal.accent), false);
        }
        let app = self.windows.iter().find(|w| w.id == id).and_then(|w| self.apps.iter().position(|a| a.matches(&w.app_id)));
        let isz = (d as f32 * 0.56) as i32;
        self.draw_window_icon(&mut c, id, app, m + (d - isz) / 2, m + (d - isz) / 2, isz);
        img
    }

    /// Steht der Wechsler offen und ist sein Hintergrund fertig? Dann braucht darunter nichts gezeichnet zu werden.
    fn switcher_covers(&self) -> bool {
        self.switcher.as_ref().is_some_and(|s| !s.closing && s.stage.as_ref().is_some_and(|b| (b.scene.w, b.scene.h) == (self.w, self.h)))
    }

    fn draw_switcher(&mut self, cv: &mut Canvas, now: u64) {
        let Some(mut sw) = self.switcher.take() else { return };
        if sw.stage.as_ref().is_none_or(|b| (b.scene.w, b.scene.h) != (self.w, self.h)) {
            sw.stage = Some(self.switcher_stage(cv, &sw.ids));
        }
        if let Some(stage) = &mut sw.stage {
            self.paint_switcher(cv, now, (&sw.ids, sw.sel, sw.anim.value(now), sw.turn.value(now), sw.closing), stage);
        }
        self.switcher = Some(sw);
    }

    fn paint_switcher(&self, cv: &mut Canvas, now: u64, (ids, sel, t, turn, closing): (&[u32], usize, f32, f32, bool), stage: &mut Stage) {
        let _ = now;
        let n = ids.len();
        let s = self.s;
        let (cx, cy, ring, disc) = self.switcher_geo(n);
        let op = t.clamp(0.0, 1.0);
        let clip = cv.clip();
        // Bildschirm leicht abdunkeln, damit der Ring hervortritt. Beim Schließen lebt der Desktop schon wieder.
        if closing {
            cv.fill_rect(clip, Color::BLACK.with_alpha(0.32 * op));
        } else if op >= 1.0 {
            cv.copy_image(&stage.dark, 0, 0);
        } else {
            for y in clip.y..clip.bottom() {
                let (a, b) = ((y * self.w + clip.x) as usize, (y * cv.stride + clip.x) as usize);
                let n = clip.w as usize;
                lucent_ui::rows::mix(&mut cv.px[b..b + n], &stage.scene.px[a..a + n], &stage.dark.px[a..a + n], (op * 256.0) as u32);
            }
        }
        // Glasscheibe hinter dem Ring, wächst beim Öffnen
        let spread = 0.7 + 0.3 * t;
        let put = |cv: &mut Canvas, img: &Image, x: f32, y: f32, k: f32, o: f32| {
            if (k - 1.0).abs() < 0.004 {
                return cv.draw_image(img, (x - img.w as f32 / 2.0).round() as i32, (y - img.h as f32 / 2.0).round() as i32, o);
            }
            let (w, h) = ((img.w as f32 * k).round() as i32, (img.h as f32 * k).round() as i32);
            cv.draw_image_scaled(img, Rect::new((x - w as f32 / 2.0).round() as i32, (y - h as f32 / 2.0).round() as i32, w, h), o);
        };
        debug_assert!(stage.margin > 0);
        put(cv, &stage.disc, cx, cy, spread, op);
        // Große Vorschau in der Mitte: beim Weiterschalten blendet sie weich über
        let center_d = (ring * 1.18) as i32;
        let near = (1.0 - turn.abs()).clamp(0.0, 1.0);
        let prev = (sel as i32 + if turn < 0.0 { -1 } else { 1 }).rem_euclid(n as i32) as usize;
        for (i, o) in [(prev, if n > 1 && near < 1.0 { 1.0 } else { 0.0 }), (sel, near)] {
            if o <= 0.0 {
                continue;
            }
            if stage.thumbs[i].is_none() {
                stage.thumbs[i] = self.windows.iter().find(|w| w.id == ids[i]).and_then(|w| w.content.as_ref()).map(|c| Self::circle_image(c, center_d));
            }
            match &stage.thumbs[i] {
                Some(img) => put(cv, img, cx, cy, spread, op * o),
                None => cv.fill_circle(cx, cy, center_d as f32 * spread / 2.0, self.pal.fg.with_alpha(0.08 * op * o)),
            }
        }
        let cd = (center_d as f32 * spread) as i32;
        let rr = Rect::new(cx as i32 - cd / 2, cy as i32 - cd / 2, cd, cd);
        cv.stroke_rrect(rr.inset(-self.px(3.0)), cd as f32 / 2.0 + 3.0 * s, 2.5 * s, &Paint::Solid(self.pal.accent.mul_alpha(op)), false);
        // Fenster als Kreise auf dem Ring; wer oben ankommt, wächst und färbt sich
        for (i, (calm, chosen)) in stage.chips.iter().enumerate() {
            let (px, py) = self.switcher_pos(i, sel, n, turn, spread);
            let k = (i as f32 - sel as f32 - turn).rem_euclid(n as f32);
            let top = if n == 1 { 1.0 } else { (1.0 - k.min(n as f32 - k)).clamp(0.0, 1.0) };
            let size = disc * (1.0 + 0.24 * top);
            if top < 1.0 {
                put(cv, calm, px, py, size / disc, op);
            }
            if top > 0.0 {
                put(cv, chosen, px, py, size / (disc * 1.24), op * top);
            }
        }
        // Titel unter dem Ring
        let title = self.windows.iter().find(|w| w.id == ids[sel]).map(|w| w.title.clone()).unwrap_or_default();
        if let Some(f) = self.fonts.bold() {
            let fs = 15.0 * s;
            let t = f.ellipsize(&title, fs, ring * 1.6);
            let tw = f.measure(&t, fs);
            let ty = cy + (ring + disc * 0.75) * spread + 44.0 * s;
            let pill = Rect::new((cx - tw / 2.0) as i32 - self.px(14.0), (ty - fs) as i32 - self.px(6.0), tw as i32 + self.px(28.0), (fs * 1.4) as i32 + self.px(10.0));
            let before = (op < 1.0).then(|| cv.snapshot(pill));
            glass::panel(cv, pill, pill.h as f32 / 2.0, &self.pal, true);
            f.draw(cv, cx - tw / 2.0, ty, &t, fs, self.pal.text);
            if let Some(b) = before {
                fade_over(cv, &b, pill, op);
            }
        }
    }

    /// Symbol zu einem Fenster: das der App aus dem Startmenü, sonst das vom Fenster selbst
    fn draw_window_icon(&self, cv: &mut Canvas, id: u32, app: Option<usize>, x: i32, y: i32, sz: i32) {
        let Some(w) = self.windows.iter().find(|w| w.id == id) else { return };
        let a = app.map(|i| &self.apps[i]);
        let image = a.and_then(|a| a.image.clone()).or_else(|| w.icon.clone());
        let name = a.map(|a| a.name.as_str()).unwrap_or(if w.title.is_empty() { &w.app_id } else { &w.title });
        apps::draw_icon(cv, self.fonts.bold(), a.map(|a| a.icon.as_str()).unwrap_or(&w.app_id), name, image.as_deref(), x, y, sz);
    }

    pub fn set_icon(&mut self, id: u32, img: Rc<Image>) {
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            w.icon = Some(img);
        }
    }

    /// Ein Spiel öffnet sich: gleich im Vollbild. Macht es nicht mit (feste Fenstergröße), geht
    /// es nach ein paar Sekunden zurück, damit es nicht klein in einer Ecke klebt.
    pub fn game_opened(&mut self, id: u32, now: u64) {
        let Some(w) = self.windows.iter().find(|w| w.id == id) else { return };
        if !self.settings.bool("games.fullscreen") || w.tile == Tile::Full || w.popup.is_some() || !apps::is_game(&w.app_id) {
            return;
        }
        self.set_full(id, true);
        self.auto_full = Some((id, now + 4000));
    }

    fn check_auto_full(&mut self, now: u64) {
        let Some((id, due)) = self.auto_full else { return };
        let Some(w) = self.windows.iter().find(|w| w.id == id && w.tile == Tile::Full) else {
            self.auto_full = None;
            return;
        };
        if w.content.as_ref().is_some_and(|c| c.w >= self.w && c.h >= self.h) {
            self.auto_full = None;
        } else if now >= due {
            self.auto_full = None;
            self.set_full(id, false);
        }
    }

    // ------------------------------------------------------------------ Fenster

    pub fn add_window(&mut self, title: &str, app_id: &str, w: i32, h: i32, decorated: bool, now: u64) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let title_h = if decorated { self.px(TITLE_H) } else { 0 };
        let fw = w.min(self.w - self.px(40.0));
        let fh = (h + title_h).min(self.h - self.px(80.0));
        let n = self.windows.len() as i32;
        let x = (self.w - fw) / 2 + n * self.px(28.0);
        let y = (self.h - fh) / 2 + n * self.px(28.0) + self.px(20.0);
        self.windows.push(Window {
            id,
            title: title.into(),
            app_id: app_id.into(),
            frame: Rect::new(x, y, fw, fh),
            content: None,
            scan: None,
            opaque: false,
            open: Anim::new(0.0, 1.0, 0.0, now, self.anim_ms(OPEN_MS), anim::FLUID),
            minimized: false,
            aside: false,
            min_target: (0, 0),
            fly: true,
            off: [Anim::fixed(0.0); 4],
            shown: None,
            moving: false,
            icon: None,
            genie: None,
            closing: false,
            ws: self.ws,
            tile: Tile::Free,
            before_full: Tile::Free,
            restore: Rect::new(x, y, fw, fh),
            decorated,
            popup: None,
            pending: None,
        });
        // Das Symbol steht erst jetzt im Dock
        let spot = self.icon_spot(app_id);
        if let Some(w) = self.windows.last_mut() {
            w.min_target = spot;
        }
        self.damage_window(id);
        self.bar_changed();
        self.retile();
        id
    }

    /// Popup-Menü an fester Stelle (über seinem Fenster)
    pub fn add_popup(&mut self, parent: u32, r: Rect, now: u64) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let ws = self.windows.iter().find(|w| w.id == parent).map(|w| w.ws).unwrap_or(self.ws);
        self.windows.push(Window {
            id,
            title: String::new(),
            app_id: String::new(),
            frame: r,
            content: None,
            scan: None,
            opaque: false,
            open: Anim::new(0.0, 1.0, 0.0, now, self.anim_ms(140), anim::FLUID),
            minimized: false,
            aside: false,
            min_target: (0, 0),
            fly: false,
            off: [Anim::fixed(0.0); 4],
            shown: None,
            moving: false,
            icon: None,
            genie: None,
            closing: false,
            ws,
            tile: Tile::Free,
            before_full: Tile::Free,
            restore: r,
            decorated: false,
            popup: Some(parent),
            pending: None,
        });
        self.damage_window(id);
        id
    }

    pub fn move_popup(&mut self, id: u32, x: i32, y: i32) {
        self.damage_window(id);
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            w.frame.x = x;
            w.frame.y = y;
        }
        self.damage_window(id);
    }

    /// Fenster von unten nach oben, wie sie zu sehen sind; Verstecktes (minimiert, andere
    /// Arbeitsfläche, am Schließen) zuunterst. Für XWayland: Klicks gehen an das Fenster, das
    /// dort oben liegt, nicht an das, das hier vorn ist.
    pub fn stacking(&self) -> Vec<u32> {
        let hidden = |w: &&Window| w.minimized || w.closing || w.ws != self.ws;
        let all = || self.windows.iter().filter(|w| w.popup.is_none());
        all().filter(hidden).chain(all().filter(|w| !hidden(w))).map(|w| w.id).collect()
    }

    pub fn is_minimized(&self, id: u32) -> bool {
        self.windows.iter().any(|w| w.id == id && w.minimized)
    }

    /// Inhaltsbereich eines Fensters (für Popup-Positionen)
    pub fn body_of(&self, id: u32) -> Option<Rect> {
        self.windows.iter().find(|w| w.id == id).map(|w| self.body_rect(w))
    }

    pub fn body_rect(&self, w: &Window) -> Rect {
        if w.tile == Tile::Full {
            // Kleineres Bild als der Bildschirm: mittig auf Schwarz
            return match w.content.as_ref().filter(|_| w.pending.is_none()) {
                Some(c) if c.w <= w.frame.w && c.h <= w.frame.h => Rect::new(w.frame.x + (w.frame.w - c.w) / 2, w.frame.y + (w.frame.h - c.h) / 2, c.w, c.h),
                _ => w.frame,
            };
        }
        let th = if w.framed() { self.px(TITLE_H) } else { 0 };
        Rect::new(w.frame.x, w.frame.y + th, w.frame.w, w.frame.h - th)
    }

    pub fn set_content(&mut self, id: u32, img: impl Into<Rc<Image>>) {
        let img: Rc<Image> = img.into();
        let th = self.title_h();
        let wa = self.work_area();
        let tiling = self.tiling();
        self.content_damage(id);
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            let (iw, ih) = (img.w, img.h);
            let extra = if w.framed() { th } else { 0 };
            match w.pending {
                // Die App hat die angefragte Größe geliefert
                Some(p) if p == (iw, ih) => w.pending = None,
                Some(_) => {}
                // Größe bestimmt die App (frei schwebend oder Popup)
                // (beim Tiling bestimmt die Aufteilung, nicht die App)
                None if w.tile == Tile::Free && (w.popup.is_some() || !tiling) && (w.frame.w != iw || w.frame.h != ih + extra) => {
                    w.frame.w = iw;
                    w.frame.h = ih + extra;
                    // Im Arbeitsbereich halten; ist das Fenster größer (Mindestgröße der App),
                    // bleibt wenigstens die linke obere Ecke mit der Titelzeile sichtbar.
                    if w.popup.is_none() {
                        w.frame.x = w.frame.x.min(wa.right() - w.frame.w).max(wa.x);
                        w.frame.y = w.frame.y.min(wa.bottom() - w.frame.h).max(wa.y);
                    }
                }
                None => {}
            }
            // Blockweise: so nutzt der Prozessor breite Register
            w.opaque = img.px.chunks(4096).all(|c| c.iter().fold(u32::MAX, |a, p| a & p) >> 24 == 0xff);
            w.content = Some(img);
            w.scan = None;
        }
        self.content_damage(id);
    }

    /// Neuer Inhalt: nur zeichnen, wenn man ihn auch sieht. Eine App im Hintergrund (Video auf
    /// einer anderen Fläche, unter einem großen Fenster) kostete sonst bei jedem ihrer Bilder Zeit.
    fn content_damage(&mut self, id: u32) {
        let now = self.frame_now;
        let Some(i) = self.windows.iter().position(|w| w.id == id) else { return };
        let w = &self.windows[i];
        let f = self.visual_frame_of(w, now);
        let calm = |w: &Window| !w.closing && !w.gliding(now) && !w.open.running(now);
        let sliding = self.ws_anim.running(now);
        let away = w.ws != self.ws && !sliding || !w.drawn(now) || self.overview.is_some() && !self.overview_moving;
        let covered = || {
            w.popup.is_none()
                && !sliding
                && calm(w)
                && self.windows[i + 1..].iter().any(|o| o.ws == w.ws && o.popup.is_none() && !o.minimized && o.opaque && o.content.is_some() && calm(o) && o.pending.is_none() && self.body_rect(o).inset(self.px(20.0)).intersect(&f) == f)
        };
        if away || covered() {
            if let Some(u) = &mut self.under {
                u.stale(f);
            }
        } else {
            self.damage_window(id);
        }
    }

    pub fn set_title(&mut self, id: u32, title: &str) {
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            w.title = title.into();
        }
        self.damage_window(id);
    }

    pub fn remove_window(&mut self, id: u32, now: u64) {
        let dur = self.anim_ms(CLOSE_MS);
        let spot = self.windows.iter().find(|w| w.id == id).map(|w| w.app_id.clone()).map(|a| self.icon_spot(&a));
        let popup_dur = self.anim_ms(90);
        let ids: Vec<u32> = self.windows.iter().filter(|w| w.id == id || w.popup == Some(id)).map(|w| w.id).collect();
        for i in &ids {
            if let Some(w) = self.windows.iter_mut().find(|w| w.id == *i) {
                if !w.closing {
                    w.closing = true;
                    let d = if w.popup.is_some() { popup_dur } else { dur };
                    w.fly = w.popup.is_none();
                    w.min_target = spot.unwrap_or(w.min_target);
                    w.open.go(0.0, now, d, anim::EXIT);
                }
            }
        }
        for i in ids {
            self.damage_window(i);
        }
        if matches!(self.drag, Some(Drag::Move { id: d, .. }) | Some(Drag::Resize { id: d, .. }) if d == id) {
            self.drag = None;
        }
        self.bar_changed();
        self.retile();
    }

    /// App möchte verschoben werden (xdg_toplevel.move): Ziehen mit dem Zeiger beginnen.
    pub fn begin_move(&mut self, id: u32) {
        let (x, y) = self.pointer;
        self.catch(id);
        if let Some(w) = self.windows.iter().find(|w| w.id == id && w.popup.is_none() && w.tile != Tile::Full) {
            self.drag = Some(Drag::Move { id, ox: x - w.frame.x as f32, oy: y - w.frame.y as f32, sx: x, sy: y });
        }
    }

    /// App möchte an einer Kante die Größe ändern (xdg_toplevel.resize)
    pub fn begin_resize(&mut self, id: u32, edges: u8) {
        let (x, y) = self.pointer;
        if let Some(w) = self.windows.iter().find(|w| w.id == id && w.popup.is_none() && w.tile != Tile::Full) {
            if edges != 0 {
                self.drag = Some(Drag::Resize { id, edges, sx: x, sy: y, start: w.frame });
            }
        }
    }

    pub fn focused(&self) -> Option<u32> {
        self.windows.iter().rev().find(|w| !w.closing && !w.minimized && w.ws == self.ws && w.popup.is_none()).map(|w| w.id)
    }

    fn has_popups(&self) -> bool {
        self.windows.iter().any(|w| w.popup.is_some() && !w.closing)
    }

    /// Menüs, die Klicks daneben abfangen (Wayland-Menüs; X11-Menüs nicht)
    fn grabbing_popups(&self) -> bool {
        self.windows.iter().any(|w| w.popup.is_some() && !w.closing && !self.free_popups.contains(&w.id))
    }

    pub fn set_popup_grab(&mut self, id: u32, grab: bool) {
        if grab {
            self.free_popups.remove(&id);
        } else {
            self.free_popups.insert(id);
        }
    }

    // ------------------------------------------------------------------ Größe, Andocken, Arbeitsflächen

    fn title_h(&self) -> i32 {
        self.px(TITLE_H)
    }

    /// Platz für Fenster: Bildschirm ohne Leiste, mit etwas Abstand
    pub fn work_area(&self) -> Rect {
        let g = self.px(8.0);
        if self.autohide() {
            return Rect::new(g, g, self.w - 2 * g, self.h - 2 * g);
        }
        let bar = self.bar_rect();
        if !self.classic() {
            let bottom = if self.dock_hides() || self.fullscreen().is_some() { self.h } else { self.dock_rect().y };
            return Rect::new(g, bar.bottom() + self.px(4.0), self.w - 2 * g, bottom - g - bar.bottom() - self.px(4.0));
        }
        if self.bar_bottom() {
            Rect::new(g, g, self.w - 2 * g, bar.y - 2 * g)
        } else {
            Rect::new(g, bar.bottom() + g, self.w - 2 * g, self.h - bar.bottom() - 2 * g)
        }
    }

    fn tile_rect(&self, t: Tile) -> Option<Rect> {
        let a = self.work_area();
        let g = self.px(8.0);
        let half = (a.w - g) / 2;
        match t {
            Tile::Free => None,
            Tile::Max => Some(a),
            Tile::Full => Some(Rect::new(0, 0, self.w, self.h)),
            Tile::Left => Some(Rect::new(a.x, a.y, half, a.h)),
            Tile::Right => Some(Rect::new(a.right() - half, a.y, half, a.h)),
        }
    }

    /// Fensterrahmen setzen und der App die neue Größe melden.
    pub fn set_frame(&mut self, id: u32, r: Rect) {
        self.damage_window(id);
        let th = self.title_h();
        let Some(w) = self.windows.iter_mut().find(|w| w.id == id) else { return };
        let resized = w.frame.w != r.w || w.frame.h != r.h;
        w.frame = r;
        let tile = w.tile;
        let bh = r.h - if w.framed() { th } else { 0 };
        if resized {
            w.pending = Some((r.w, bh));
        }
        self.damage_window(id);
        if resized {
            self.actions.push(Action::Configure(id, r.w, bh, tile));
        }
    }

    /// Andocken (links/rechts/maximiert) oder zurück auf die frühere Größe.
    /// Nur für Messungen: Zeit der letzten Eingabe setzen
    pub fn bench_input(&mut self, now: u64) {
        self.last_input = now;
        self.tick(now);
    }

    pub fn set_tile(&mut self, id: u32, t: Tile) {
        let Some(w) = self.windows.iter_mut().find(|w| w.id == id && w.popup.is_none()) else { return };
        if w.tile == Tile::Free {
            w.restore = w.frame;
        }
        let restore = w.restore;
        let old = w.tile;
        w.tile = t;
        let r = self.tile_rect(t).unwrap_or(restore);
        // weich hinübergleiten (nicht beim Ziehen mit der Maus)
        self.glide_to(id, r);
        if old != t && (old == Tile::Full || t == Tile::Full) {
            // Die App immer benachrichtigen, auch wenn der Rahmen gleich groß bleibt
            let th = self.title_h();
            if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
                let (cw, ch) = (w.frame.w, w.frame.h - if w.framed() { th } else { 0 });
                w.pending = w.content.as_ref().is_some_and(|c| (c.w, c.h) != (cw, ch)).then_some((cw, ch));
                self.actions.push(Action::Configure(id, cw, ch, t));
            }
            self.damage_all();
            self.retile();
        }
    }

    /// Vollbild an oder aus; danach kehrt das Fenster in den vorigen Zustand zurück
    pub fn set_full(&mut self, id: u32, on: bool) {
        let Some(w) = self.windows.iter_mut().find(|w| w.id == id && w.popup.is_none()) else { return };
        if on == (w.tile == Tile::Full) {
            return;
        }
        let t = if on {
            w.before_full = w.tile;
            Tile::Full
        } else {
            w.before_full
        };
        self.set_tile(id, t);
    }

    /// Wunsch der App: maximiert oder nicht. Im Vollbild gilt er erst danach.
    pub fn set_max(&mut self, id: u32, on: bool) {
        let t = if on { Tile::Max } else { Tile::Free };
        match self.windows.iter_mut().find(|w| w.id == id && w.tile == Tile::Full) {
            Some(w) => w.before_full = t,
            None => self.set_tile(id, t),
        }
    }

    /// Super+F: Vollbild umschalten
    fn toggle_full(&mut self) {
        if let Some(id) = self.focused() {
            let on = self.windows.iter().any(|w| w.id == id && w.tile == Tile::Full);
            self.set_full(id, !on);
        }
    }

    /// Vorderstes Fenster, wenn es im Vollbild ist
    fn fullscreen(&self) -> Option<&Window> {
        if self.overview.is_some() {
            return None; // alle Fenster sind zu sehen, auch das Spiel nur als eines davon
        }
        let id = self.focused()?;
        self.windows.iter().find(|w| w.id == id && w.tile == Tile::Full)
    }

    /// Vollbild ohne laufende Übergänge, das alles darunter verdeckt
    fn covering(&self, now: u64) -> Option<&Window> {
        self.fullscreen().filter(|w| w.opaque && w.content.is_some() && !w.gliding(now) && !w.open.running(now) && !self.ws_anim.running(now))
    }

    /// Ist nur dieses eine Fenster zu sehen (Vollbild, nichts davor)?
    fn alone(&self, now: u64) -> Option<&Window> {
        self.bare(now).filter(|_| self.notes.list.is_empty())
    }

    /// Vollbild, davor höchstens Mitteilungen
    fn bare(&self, now: u64) -> Option<&Window> {
        let w = self.covering(now)?;
        let alone = self.shot.is_none()
            && self.lock.is_none()
            && !self.sw_cursor
            && matches!(self.overlay, Overlay::None)
            && self.switcher.is_none()
            && !self.asking()
            && !self.news_open()
            && self.snap.is_none()
            && self.dim.value(now) <= 0.001
            && !self.windows.iter().any(|p| p.popup.is_some() && p.ws == self.ws);
        alone.then_some(w)
    }

    /// Kann der GPU-Puffer dieses Fensters direkt auf den Bildschirm?
    pub fn takes_scan(&self, id: u32, u: &crate::gpu::Use, now: u64) -> bool {
        !self.no_scan && !self.shot_wait && !u.dma.no_scan.get() && (u.dma.w, u.dma.h) == (self.w, self.h) && self.alone(now).is_some_and(|w| w.id == id)
    }

    pub fn set_scan(&mut self, id: u32, u: Rc<crate::gpu::Use>) {
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            w.scan = Some(u);
        }
        self.damage_window(id);
    }

    pub fn scanned(&self, id: u32) -> bool {
        self.windows.iter().any(|w| w.id == id && w.scan.is_some())
    }

    pub fn clear_scan(&mut self, id: u32) {
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            if w.scan.take().is_some() {
                self.damage_all();
            }
        }
    }

    /// GPU-Puffer, der jetzt direkt gezeigt werden soll
    pub fn direct_scan(&self, now: u64) -> Option<Rc<crate::gpu::Use>> {
        let (id, u) = self.windows.iter().find_map(|w| Some((w.id, w.scan.as_ref()?)))?;
        self.takes_scan(id, u, now).then(|| u.clone())
    }

    /// Fenster, dessen Bild im Arbeitsspeicher gebraucht wird, aber veraltet ist
    pub fn stale_scan(&self, now: u64) -> Option<u32> {
        self.windows.iter().find(|w| w.scan.as_ref().is_some_and(|u| !self.takes_scan(w.id, u, now))).map(|w| w.id)
    }

    /// Kurzer Weg für Spiele: Ist nur dieses eine Bild zu sehen, geht es ohne Umweg über
    /// den gezeichneten Desktop direkt in den Bildschirmpuffer.
    pub fn direct(&self, now: u64) -> Option<Rc<Image>> {
        self.alone(now)?.content.clone().filter(|c| (c.w, c.h) == (self.w, self.h))
    }

    /// Dasselbe für die Bildschirmaufnahme: Mitteilungen vor dem Spiel kommen nicht mit aufs Bild
    pub fn film(&self, now: u64) -> Option<Rc<Image>> {
        self.bare(now)?.content.clone().filter(|c| (c.w, c.h) == (self.w, self.h))
    }

    /// Rahmen, wie er gerade zu sehen ist (während einer Größenanimation dazwischen)
    fn visual_frame_of(&self, w: &Window, now: u64) -> Rect {
        let [x, y, ww, h] = [0, 1, 2, 3].map(|i| w.off[i].value(now));
        let f = w.frame;
        // Kanten runden, nicht Breiten: sonst zittert die gegenüberliegende Kante
        let (l, t) = (f.x as f32 + x, f.y as f32 + y);
        let (r, b) = (l + f.w as f32 + ww, t + f.h as f32 + h);
        let (l, t) = (l.round() as i32, t.round() as i32);
        Rect::new(l, t, (r.round() as i32 - l).max(1), (b.round() as i32 - t).max(1))
    }

    fn tiling(&self) -> bool {
        self.settings.bool("windows.tiling")
    }

    /// Tiling wie Hyprland („dwindle“): die Fenster der Arbeitsfläche teilen sich den
    /// Platz; jedes weitere Fenster halbiert den übrigen Platz entlang der längeren Seite.
    fn retile(&mut self) {
        if !self.tiling() {
            return;
        }
        let ids: Vec<u32> = self.windows.iter().filter(|w| w.ws == self.ws && w.popup.is_none() && !w.minimized && !w.closing && !matches!(w.tile, Tile::Max | Tile::Full)).map(|w| w.id).collect();
        // feste Reihenfolge: neue Fenster hinten anstellen, geschlossene vergessen
        let alive: Vec<u32> = self.windows.iter().map(|w| w.id).collect();
        self.tile_order.retain(|i| alive.contains(i));
        for &i in &ids {
            if !self.tile_order.contains(&i) {
                self.tile_order.push(i);
            }
        }
        self.tile_ratio.retain(|i, _| alive.contains(i));
        for (id, r, _) in self.tile_layout() {
            if self.windows.iter().any(|w| w.id == id && w.frame != r) {
                self.glide_to(id, r);
            }
        }
    }

    fn tile_gap(&self) -> i32 {
        self.px(self.settings.num("windows.gaps_in", 6.0))
    }

    /// Aufteilung der Arbeitsfläche: (Fenster, Rahmen, Teilung). Teilung = (nebeneinander?,
    /// geteilter Platz); das letzte Fenster nimmt den Rest und hat keine.
    fn tile_layout(&self) -> Vec<(u32, Rect, Option<(bool, Rect)>)> {
        let ids: Vec<u32> = self
            .tile_order
            .iter()
            .copied()
            .filter(|i| self.windows.iter().any(|w| w.id == *i && w.ws == self.ws && w.popup.is_none() && !w.minimized && !w.closing && !matches!(w.tile, Tile::Max | Tile::Full)))
            .collect();
        // Abstände aus Einstellungen → Fenster (work_area hat schon 8 px Rand)
        let out = (self.px(self.settings.num("windows.gaps_out", 12.0)) - self.px(8.0)).max(0);
        let gin = self.tile_gap();
        let mut rest = self.work_area().inset(out);
        let n = ids.len();
        let mut v = Vec::with_capacity(n);
        for (i, id) in ids.into_iter().enumerate() {
            if i + 1 == n {
                v.push((id, rest, None));
                break;
            }
            let ratio = self.tile_ratio.get(&id).copied().unwrap_or(0.5);
            let place = rest;
            let side = place.w >= place.h;
            let r = if side {
                let a = ((place.w - gin) as f32 * ratio) as i32;
                rest = Rect::new(place.x + a + gin, place.y, place.w - a - gin, place.h);
                Rect::new(place.x, place.y, a, place.h)
            } else {
                let a = ((place.h - gin) as f32 * ratio) as i32;
                rest = Rect::new(place.x, place.y + a + gin, place.w, place.h - a - gin);
                Rect::new(place.x, place.y, place.w, a)
            };
            v.push((id, r, Some((side, place))));
        }
        v
    }

    /// Tiling: Kante ziehen verschiebt die Teilung, die Nachbarn rücken mit.
    /// Kanten am Bildschirmrand oder an der Leiste bleiben fest.
    fn tile_resize(&mut self, id: u32, edges: u8, start: Rect, dx: i32, dy: i32) {
        let gin = self.tile_gap();
        // (Kante, nebeneinander?, eigene Teilung?, neue Lage der Trennlinie)
        for (edge, side, own, pos) in [
            (1u8, true, false, start.x + dx - gin),
            (2, true, true, start.right() + dx),
            (4, false, false, start.y + dy - gin),
            (8, false, true, start.bottom() + dy),
        ] {
            if edges & edge == 0 {
                continue;
            }
            let l = self.tile_layout();
            let Some(k) = l.iter().position(|t| t.0 == id) else { return };
            let matches = |t: &&(u32, Rect, Option<(bool, Rect)>)| t.2.is_some_and(|(s, _)| s == side);
            // Rechts/unten teilt das Fenster selbst, links/oben ein früheres Fenster
            let hit = if own { l.get(k).filter(matches) } else { l[..k].iter().rev().find(matches) };
            let Some(&(who, _, Some((_, place)))) = hit else { continue };
            let (from, total) = if side { (place.x, place.w - gin) } else { (place.y, place.h - gin) };
            let min = if side { self.px(MIN_W as f32) } else { self.px(MIN_H as f32) + self.title_h() };
            let min = min.min(total / 2).max(1);
            let size = (pos - from).clamp(min, (total - min).max(min));
            // + 0,5: beim Zurückrechnen in Pixel nicht um eins abrutschen
            self.tile_ratio.insert(who, (size as f32 + 0.5) / total.max(1) as f32);
        }
        self.retile();
    }

    /// Tiling: gezogenes Fenster mit dem Fenster unter dem Zeiger tauschen
    fn tile_swap(&mut self, id: u32, x: f32, y: f32) {
        let target = self
            .windows
            .iter()
            .find(|w| w.id != id && w.ws == self.ws && w.popup.is_none() && !w.minimized && !w.closing && !matches!(w.tile, Tile::Max | Tile::Full) && w.frame.contains(x as i32, y as i32))
            .map(|w| w.id);
        if let Some(t) = target {
            let a = self.tile_order.iter().position(|&i| i == id);
            let b = self.tile_order.iter().position(|&i| i == t);
            if let (Some(a), Some(b)) = (a, b) {
                self.tile_order.swap(a, b);
                // Die Aufteilung gehört zum Platz, nicht zum Fenster
                let (ra, rb) = (self.tile_ratio.remove(&id), self.tile_ratio.remove(&t));
                if let Some(v) = ra {
                    self.tile_ratio.insert(t, v);
                }
                if let Some(v) = rb {
                    self.tile_ratio.insert(id, v);
                }
            }
        }
        // zurück (oder an den neuen Platz) gleiten
        self.retile();
    }

    /// Weich in einen neuen Rahmen gleiten
    fn glide_to(&mut self, id: u32, r: Rect) {
        let now = self.now();
        let from = self.windows.iter().find(|w| w.id == id).map(|w| self.visual_frame_of(w, now)).unwrap_or_default();
        self.set_frame(id, r);
        // Beim Ziehen mit der Maus folgt der Rahmen sofort
        if self.drag.is_none() {
            self.glide(id, from, 300, anim::PIXEL, now);
        }
    }

    /// Vom sichtbaren Rahmen `from` zum echten federn; vorhandener Schwung läuft weiter
    fn glide(&mut self, id: u32, from: Rect, ms: u64, spring: anim::Spring, now: u64) {
        let ms = self.anim_ms(ms);
        let Some(w) = self.windows.iter_mut().find(|w| w.id == id) else { return };
        let (a, b) = ([from.x, from.y, from.w, from.h], [w.frame.x, w.frame.y, w.frame.w, w.frame.h]);
        for (i, o) in w.off.iter_mut().enumerate() {
            *o = Anim::new((a[i] - b[i]) as f32, 0.0, o.velocity(now), now, ms, spring);
        }
        w.shown = Some(from);
        self.damage_of(id, from.inset(-self.px(48.0)));
    }

    /// Geschwindigkeit des Zeigers in Pixeln pro ms (0, wenn er vor dem Loslassen stillstand)
    fn pointer_speed(&self, now: u64) -> (f32, f32) {
        let (Some(&last), Some(&first)) = (self.trail.back(), self.trail.iter().find(|p| p.0 + 80 >= now)) else { return (0.0, 0.0) };
        let dt = last.0.saturating_sub(first.0);
        if dt < 8 || last.0 + 40 < now {
            return (0.0, 0.0);
        }
        let v = ((last.1 - first.1) / dt as f32, (last.2 - first.2) / dt as f32);
        // Höchstens 5 Pixel pro ms
        let k = (5.0 / v.0.hypot(v.1).max(1e-6)).min(1.0);
        (v.0 * k, v.1 * k)
    }

    /// Losgelassenes Fenster nimmt den Schwung des Zeigers mit
    fn push(&mut self, id: u32, now: u64) -> (f32, f32) {
        let v = self.pointer_speed(now);
        let ms = self.anim_ms(300);
        if v == (0.0, 0.0) || ms == 0 {
            return (0.0, 0.0);
        }
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            for (o, v) in w.off.iter_mut().zip([v.0, v.1]) {
                *o = Anim::new(o.value(now), 0.0, v, now, ms, anim::PIXEL);
            }
        }
        v
    }

    /// Frei losgelassen: noch ein Stück gleiten; am Bildschirmrand federt das Fenster zurück
    fn throw(&mut self, id: u32, now: u64) {
        let v = self.push(id, now);
        if v.0.hypot(v.1) < 0.35 {
            // Zu langsam: genau hier stehen bleiben
            if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
                w.off[0] = Anim::fixed(0.0);
                w.off[1] = Anim::fixed(0.0);
            }
            return;
        }
        let wa = self.work_area();
        let title = self.px(TITLE_H);
        let Some(w) = self.windows.iter().find(|w| w.id == id) else { return };
        let (f, from) = (w.frame, self.visual_frame_of(w, now));
        let far = 70.0;
        // Was ganz auf dem Bildschirm war, bleibt es auch
        let x = (f.x + (v.0 * far) as i32).clamp(f.x.min(wa.x), f.x.max(wa.right() - f.w));
        let low = f.y.max((wa.bottom() - f.h).min(wa.bottom() - title)).max(wa.y);
        let y = (f.y + (v.1 * far) as i32).clamp(wa.y, low);
        self.set_frame(id, Rect::new(x, y, f.w, f.h));
        self.glide(id, from, 540, anim::GLIDE, now);
    }

    /// Ein noch gleitendes Fenster dort festhalten, wo es gerade zu sehen ist
    fn catch(&mut self, id: u32) -> Rect {
        let (now, tiling) = (self.now(), self.tiling());
        let Some(i) = self.windows.iter().position(|w| w.id == id) else { return Rect::default() };
        let seen = self.visual_frame_of(&self.windows[i], now);
        let w = &mut self.windows[i];
        if w.gliding(now) && w.tile == Tile::Free && !tiling {
            (w.frame.x, w.frame.y) = (seen.x, seen.y);
            w.off[0] = Anim::fixed(0.0);
            w.off[1] = Anim::fixed(0.0);
        }
        w.frame
    }

    /// Jetzige Zeit, auch wenn gerade keine Eingabe kam (z. B. Fenster schließt sich von selbst)
    fn now(&self) -> u64 {
        self.clock.max(self.last_input)
    }

    pub fn tick(&mut self, now: u64) {
        self.clock = self.clock.max(now);
        self.check_auto_full(now);
        self.live_tick(now);
    }

    /// Super+T: Tiling an/aus (gespeichert)
    fn toggle_tiling(&mut self, now: u64) {
        let on = !self.tiling();
        self.settings.set("windows.tiling", if on { "true" } else { "false" });
        self.save_settings();
        self.notify("settings", if on { "Tiling an" } else { "Tiling aus" }, if on { "Fenster teilen sich den Platz automatisch" } else { "Fenster frei verschiebbar" }, now);
        self.retile();
    }

    fn toggle_tile(&mut self, t: Tile) {
        if let Some(id) = self.focused() {
            let cur = self.windows.iter().find(|w| w.id == id).map(|w| w.tile);
            self.set_tile(id, if cur == Some(t) { Tile::Free } else { t });
        }
    }

    /// Arbeitsfläche wechseln.
    pub fn switch_ws(&mut self, n: u8) {
        if n >= WORKSPACES || n == self.ws {
            return;
        }
        let now = self.now();
        let (t, v) = (self.ws_anim.value(now), self.ws_anim.velocity(now));
        // Mitten im Wechsel zurück: von derselben Stelle aus; weiter in dieselbe Richtung: mit Schwung
        let (from, v) = if !self.ws_anim.running(now) {
            (0.0, 0.0)
        } else if n == self.ws_from {
            (1.0 - t, -v)
        } else if (n > self.ws) == (self.ws > self.ws_from) {
            (0.0, v)
        } else {
            (0.0, 0.0)
        };
        self.ws_from = self.ws;
        self.ws = n;
        self.ws_carry = None;
        self.ws_anim = Anim::new(from, 1.0, v, now, self.anim_ms(340), anim::FLUID);
        self.drag = None;
        self.snap = None;
        self.damage_all();
        let f = self.focused();
        self.actions.push(Action::Focus(f));
    }

    /// Fokussiertes Fenster auf eine andere Arbeitsfläche schieben und mitgehen.
    fn move_to_ws(&mut self, n: u8) {
        if n >= WORKSPACES || n == self.ws {
            return;
        }
        let Some(id) = self.focused() else { return };
        for w in self.windows.iter_mut().filter(|w| w.id == id || w.popup == Some(id)) {
            w.ws = n;
        }
        // Erst die Lücke auf der alten Fläche schließen, dann drüben Platz machen
        self.retile();
        self.focus(id);
        self.switch_ws(n);
        self.ws_carry = Some(id);
        self.retile();
        self.bar_changed();
    }

    /// Fensterkante unter dem Zeiger (auch knapp außerhalb des Rahmens).
    /// Zeigerform hier (Formnummern wie wp_cursor_shape; `client` = Wunsch der App darunter)
    pub fn cursor_shape(&self, client: u32) -> u32 {
        if self.shot.is_some() {
            return 8; // Fadenkreuz
        }
        if self.lock.is_some() || !matches!(self.overlay, Overlay::None) || self.news_open() || self.asking() {
            return 1;
        }
        let by_edges = |e: u8| match e {
            5 | 10 => 29,
            6 | 9 => 28,
            1 | 2 => 26,
            _ => 27,
        };
        match self.drag {
            Some(Drag::Resize { edges, .. }) => return by_edges(edges),
            Some(Drag::Move { .. }) => return 1,
            _ => {}
        }
        let (x, y) = self.pointer;
        if self.overview.is_some() || self.fullscreen().is_none() && (self.bar_rect().contains(x as i32, y as i32) || self.dock_rect().contains(x as i32, y as i32)) {
            return 1;
        }
        if let Some((_, e)) = self.edge_at(x, y) {
            if e != 0 {
                return by_edges(e);
            }
        }
        match self.window_at(x, y) {
            Some(i) => {
                let w = &self.windows[i];
                if w.content.is_some() && self.body_rect(w).contains(x as i32, y as i32) {
                    client
                } else {
                    1
                }
            }
            None if self.player_hot(x, y) || self.live_hot(x, y) => 4, // Hand
            None => 1,
        }
    }

    /// Fenster, dessen App den Zeiger gerade festhalten darf (Maussperre in Spielen): vorn, unter
    /// dem Zeiger und ohne etwas vom Desktop davor. Suche, Fensterwechsel, Bildschirmfoto usw. geben ihn frei.
    pub fn lockable(&self) -> Option<u32> {
        if self.lock.is_some()
            || self.shot.is_some()
            || self.drag.is_some()
            || self.asking()
            || self.countdown_open()
            || self.register_open()
            || self.switcher_open()
            || self.news_open()
            || self.overview_open()
            || self.sliding()
            || !matches!(self.overlay, Overlay::None)
        {
            return None;
        }
        let (x, y) = self.pointer;
        let w = &self.windows[self.window_at(x, y)?];
        (self.focused() == Some(w.id) && self.body_rect(w).contains(x as i32, y as i32)).then_some(w.id)
    }

    fn edge_at(&self, x: f32, y: f32) -> Option<(u32, u8)> {
        let band = self.px(6.0);
        let (x, y) = (x as i32, y as i32);
        for w in self.windows.iter().rev().filter(|w| !w.closing && !w.minimized && w.ws == self.ws && w.popup.is_none()) {
            let f = w.frame;
            if !f.inset(-band).contains(x, y) {
                continue;
            }
            if matches!(w.tile, Tile::Max | Tile::Full) {
                return None;
            }
            let mut e = 0;
            if x < f.x + band {
                e |= 1;
            }
            if x >= f.right() - band {
                e |= 2;
            }
            if y < f.y + band / 2 {
                e |= 4;
            }
            if y >= f.bottom() - band {
                e |= 8;
            }
            return (e != 0).then_some((w.id, e));
        }
        None
    }

    fn snap_target(&self, x: f32, y: f32) -> Option<Tile> {
        let edge = self.px(4.0) as f32;
        if x <= edge {
            Some(Tile::Left)
        } else if x >= self.w as f32 - 1.0 - edge {
            Some(Tile::Right)
        } else if y <= edge {
            Some(Tile::Max)
        } else {
            None
        }
    }

    pub fn focus(&mut self, id: u32) {
        if let Some(i) = self.windows.iter().position(|w| w.id == id) {
            if i + 1 != self.windows.len() {
                let w = self.windows.remove(i);
                self.windows.push(w);
                self.damage_window(id);
                self.bar_changed();
            }
            self.actions.push(Action::Focus(Some(id)));
        }
    }

    /// Bereich neu zeichnen, in dem sich nur dieses Fenster geändert hat
    fn damage_of(&mut self, id: u32, r: Rect) {
        if self.above_under(id) {
            self.damage_over(r);
        } else {
            self.add_damage(r);
        }
    }

    fn damage_window(&mut self, id: u32) {
        if let Some(w) = self.windows.iter().find(|w| w.id == id) {
            // Unterwegs ist das Bild bis zum Rand deckend: Glas daneben zeigt es weichgezeichnet mit
            let pad = self.px(if w.fly { 110.0 } else { 48.0 });
            let mut r = w.frame.inset(-pad);
            if w.fly {
                // Weg bis zum Leisten-Symbol
                r = r.union(&Rect::new(w.min_target.0 - pad, w.min_target.1 - pad, 2 * pad, 2 * pad));
            }
            self.damage_of(id, r);
        }
    }

    fn bar_changed(&mut self) {
        self.sync_bars(self.now());
        // Leiste kann breiter/schmaler werden: großzügig neu zeichnen.
        let b = self.bar_rect();
        let r = Rect::new(0, b.y - self.px(20.0), self.w, b.h + self.px(40.0));
        self.damage_over(r);
        self.dock_damage();
    }

    fn window_at(&self, x: f32, y: f32) -> Option<usize> {
        let now = self.now();
        let hit = |w: &Window| !w.closing && !w.minimized && w.ws == self.ws && self.visual_frame_of(w, now).contains(x as i32, y as i32);
        self.windows.iter().rposition(|w| w.popup.is_some() && hit(w)).or_else(|| self.windows.iter().rposition(|w| w.popup.is_none() && hit(w)))
    }

    /// Knöpfe rechts in der Titelzeile: 0 schließen, 1 maximieren, 2 minimieren
    fn title_button(&self, w: &Window, n: i32) -> Rect {
        self.title_button_in(w.frame, n)
    }

    fn title_button_in(&self, f: Rect, n: i32) -> Rect {
        let sz = self.px(20.0);
        let x = f.right() - self.px(8.0) - sz - n * (sz + self.px(6.0));
        Rect::new(x, f.y + (self.px(TITLE_H) - sz) / 2, sz, sz)
    }

    fn title_button_at(&self, w: &Window, x: f32, y: f32) -> Option<u8> {
        if !w.framed() || w.popup.is_some() {
            return None;
        }
        (0..3).find(|&n| self.title_button(w, n).contains(x as i32, y as i32)).map(|n| n as u8)
    }

    /// Ungefähre aktuelle Zeit (letzte Eingabe) für Anfragen aus Apps
    pub fn now_hint(&self) -> u64 {
        self.last_input
    }

    /// In die Leiste verkleinern
    pub fn minimize(&mut self, id: u32, now: u64) {
        let Some(app) = self.windows.iter().find(|w| w.id == id).map(|w| w.app_id.clone()) else { return };
        let target = self.icon_spot(&app);
        let d = self.anim_ms(CLOSE_MS);
        self.damage_window(id);
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            if w.minimized || w.closing {
                return;
            }
            w.minimized = true;
            w.fly = true;
            w.min_target = target;
            w.open.go(0.0, now, d, anim::EXIT);
        }
        self.actions.push(Action::DismissPopups);
        let f = self.focused();
        self.actions.push(Action::Focus(f));
        self.bar_changed();
        self.retile();
    }

    /// Desktop zeigen: alle Fenster gleiten zur nächsten Seite hinaus, beim zweiten Mal zurück
    pub fn show_desktop(&mut self, now: u64) {
        if !matches!(self.overlay, Overlay::None) {
            self.close_overlay(now);
        }
        let here = |w: &Window, ws: u8| w.ws == ws && w.popup.is_none() && !w.closing;
        let out: Vec<u32> = self.windows.iter().filter(|w| here(w, self.ws) && !w.minimized).map(|w| w.id).collect();
        if out.is_empty() {
            let back: Vec<u32> = self.windows.iter().filter(|w| here(w, self.ws) && w.aside).map(|w| w.id).collect();
            for id in back {
                self.slide_back(id, now);
            }
        }
        let (ms, pad, mid) = (self.anim_ms(460), self.px(60.0), self.w / 2);
        for id in &out {
            let Some(w) = self.windows.iter_mut().find(|w| w.id == *id) else { continue };
            let f = w.frame;
            let to = if f.x + f.w / 2 <= mid { -(f.right() + pad) } else { self.w - f.x + pad };
            (w.minimized, w.aside, w.fly) = (true, true, false);
            w.open = Anim::fixed(1.0);
            w.genie = None;
            w.off[0].go(to as f32, now, ms, anim::SOFT);
        }
        for w in self.windows.iter_mut().filter(|w| w.shown.is_none() && w.gliding(now)) {
            w.shown = Some(w.frame);
        }
        self.drag = None;
        self.actions.push(Action::DismissPopups);
        let f = self.focused();
        self.actions.push(Action::Focus(f));
        self.damage_all();
        self.bar_changed();
        self.retile();
    }

    /// Ein zur Seite geschobenes Fenster gleitet an seinen Platz zurück
    fn slide_back(&mut self, id: u32, now: u64) {
        let ms = self.anim_ms(460);
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id && w.aside) {
            (w.minimized, w.aside) = (false, false);
            w.off[0].go(0.0, now, ms, anim::SOFT);
        }
        self.damage_all();
    }

    /// Verkleinertes Fenster zurückholen (oder einfach nach vorn)
    pub fn restore(&mut self, id: u32, now: u64) {
        self.slide_back(id, now);
        let d = self.anim_ms(OPEN_MS);
        let spot = self.windows.iter().find(|w| w.id == id && w.minimized).map(|w| w.app_id.clone()).map(|a| self.icon_spot(&a));
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            if w.minimized {
                w.minimized = false;
                w.fly = true;
                w.min_target = spot.unwrap_or(w.min_target);
                w.open.go(1.0, now, d, anim::FLUID);
            }
        }
        self.focus(id);
        self.damage_window(id);
        self.retile();
    }

    /// Teil von `r`, unter dem andere Fenster samt Schatten liegen; sonst ist da nur das Hintergrundbild
    fn below(&self, idx: usize, r: Rect) -> Rect {
        if self.draw_dx != 0 || self.ws_anim.running(self.frame_now) || self.snap.is_some() || self.wallpaper.w != self.w || self.wallpaper.h != self.h {
            return r;
        }
        let ws = self.windows[idx].ws;
        let m = self.px(48.0);
        self.windows[..idx]
            .iter()
            .filter(|w| w.ws == ws && w.drawn(self.frame_now))
            .map(|w| {
                // Unterwegs zur Leiste kann es überall auf dem Weg sein
                if w.flying(self.frame_now) { r } else { self.visual_frame_of(w, self.frame_now).inset(-m).intersect(&r) }
            })
            .filter(|x| !x.is_empty())
            .fold(Rect::default(), |a, b| a.union(&b))
    }

    /// Keine App mehr offen: Vorräte für Fenster freigeben
    pub fn slim(&mut self) {
        self.shadows = Vec::new();
        self.under = None;
    }

    /// Schatten für Flächen, die gerade ihre Größe ändern: nicht in den Vorrat legen
    fn shadow_once(&self, cv: &mut Canvas, r: Rect, radius: f32, blur: f32, dy: f32, color: Color) {
        if r.w < 2 || r.h < 2 {
            return;
        }
        let (mask, e) = stretched_shadow(r.w, r.h, radius, blur);
        let ri = radius as i32;
        let skip = Rect::new(e + ri, e + ri, r.w - 2 * ri, r.h - 2 * ri);
        cv.draw_mask_ring(&mask, r.w + 2 * e, r.h + 2 * e, r.x - e, r.y + dy as i32 - e, color, skip);
    }

    /// Fensterschatten aus dem Vorrat (Fenster ändern beim Ziehen ihre Größe nicht)
    fn shadow(&mut self, cv: &mut Canvas, r: Rect, radius: f32, blur: f32, dy: f32, color: Color) {
        let key = [r.w as u32, r.h as u32, radius.to_bits(), blur.to_bits()];
        let m = match self.shadows.iter().position(|(k, _)| *k == key) {
            Some(i) => {
                let e = self.shadows.remove(i);
                self.shadows.push(e.clone());
                e.1
            }
            None => {
                let m = std::rc::Rc::new(stretched_shadow(r.w, r.h, radius, blur));
                self.shadows.push((key, m.clone()));
                if self.shadows.len() > 12 {
                    self.shadows.remove(0);
                }
                m
            }
        };
        let (mask, e) = (&m.0, m.1);
        // Innen liegt das Fenster: dort nichts tun
        let ri = radius as i32;
        let skip = Rect::new(e + ri, e + ri, r.w - 2 * ri, r.h - 2 * ri);
        cv.draw_mask_ring(mask, r.w + 2 * e, r.h + 2 * e, r.x - e, r.y + dy as i32 - e, color, skip);
    }

    fn ensure_wall_blur(&mut self) {
        // Alles, was in `glass::blurred` einfließt: Bliebe nach Hell/Dunkel das alte Bild stehen,
        // hätte Glas über einem anderen Fenster ringsum eine Kante
        let key = [self.pal.blur.to_bits(), self.pal.vibrancy.to_bits(), self.pal.brightness.to_bits(), self.pal.dark as u32];
        if self.wall_blur.as_ref().is_some_and(|(_, k)| *k == key) {
            return;
        }
        let img = glass::blurred(&self.wallpaper, &self.pal);
        self.wall_blur = Some((img, key));
    }

    fn draw_window(&mut self, cv: &mut Canvas, idx: usize, now: u64) {
        if self.windows[idx].flying(now) && self.windows[idx].popup.is_none() {
            return self.draw_genie(cv, idx, now);
        }
        let s = self.s;
        let focused = self.focused();
        let (frame, title, id, open, content_some, decorated, popup) = {
            let w = &self.windows[idx];
            let mut f = self.visual_frame_of(w, now);
            f.x += self.draw_dx;
            (f, w.title.clone(), w.id, w.open.value(now), w.content.is_some(), w.framed(), w.popup.is_some())
        };
        let active = focused == Some(id);
        if !frame.inset(-self.px(48.0)).overlaps(&cv.clip()) {
            return;
        }
        let scale = 0.86 + 0.14 * open;
        let opacity = open.clamp(0.0, 1.0);
        let fw = (frame.w as f32 * scale) as i32;
        let fh = (frame.h as f32 * scale) as i32;
        let (cx, cy) = (frame.x + frame.w / 2, frame.y + frame.h / 2);
        let r = Rect::new(cx - fw / 2, cy - fh / 2, fw, fh);
        let radius = self.settings.num("windows.radius", 14.0) * s * scale;
        let before = if opacity < 0.999 { Some(cv.snapshot(r.inset(-self.px(48.0)))) } else { None };

        if self.windows[idx].tile == Tile::Full {
            cv.fill_rect(r, Color::BLACK);
            let w = &self.windows[idx];
            if let Some(img) = &w.content {
                let old = cv.clip();
                cv.set_clip(old.intersect(&r));
                let body = self.body_rect(w);
                if (body.w, body.h) == (img.w, img.h) && r == w.frame {
                    cv.draw_image(img, body.x, body.y, 1.0);
                } else {
                    // Übergang: bis die App in der neuen Größe zeichnet, das alte Bild strecken
                    cv.draw_image_scaled(img, r, 1.0);
                }
                cv.set_clip(old);
            }
            if let Some(b) = before {
                fade_over(cv, &b, r.inset(-self.px(48.0)), opacity);
            }
            return;
        }

        // Ohne eigene Dekoration (GTK, Menüs): die App zeichnet Rahmen und Ecken selbst
        if !decorated {
            if self.settings.bool("windows.shadows") && !popup {
                let c = self.pal.shadow.mul_alpha(if active { 0.8 } else { 0.45 });
                self.shadow(cv, r, 10.0 * s, 24.0 * s, 8.0 * s, c);
            }
            if let Some(img) = &self.windows[idx].content {
                let old = cv.clip();
                cv.set_clip(old.intersect(&r));
                if (scale - 1.0).abs() < 0.005 {
                    if popup {
                        cv.draw_image(img, r.x, r.y, 1.0);
                    } else {
                        // Apps aus dem Arch-Container zeichnen oft eckig: alle vier Ecken abrunden
                        let shape = RRect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32, radius, true);
                        blit_rounded(cv, img, r, &shape, radius, true, self.windows[idx].opaque);
                    }
                } else {
                    let dst = Rect::new(r.x, r.y, (img.w as f32 * scale) as i32, (img.h as f32 * scale) as i32);
                    cv.draw_image_scaled(img, dst, 1.0);
                }
                cv.set_clip(old);
            }
            if let Some(b) = before {
                fade_over(cv, &b, r.inset(-self.px(48.0)), opacity);
            }
            return;
        }

        if self.settings.bool("windows.shadows") {
            let c = self.pal.shadow.mul_alpha(if active { 1.0 } else { 0.6 });
            self.shadow(cv, r, radius, 28.0 * s, 10.0 * s, c);
        }
        let bg = if active { self.pal.window } else { self.pal.window_inactive };
        // Undurchsichtiger Inhalt in voller Größe: Glas nur für die Titelzeile
        let th0 = (self.px(TITLE_H) as f32 * scale) as i32;
        // Während einer Größenanimation wird der Inhalt auf die ganze Fläche gestreckt
        let stretch = {
            let w = &self.windows[idx];
            w.content.is_some() && w.resizing(now)
        };
        let full_opaque = {
            let w = &self.windows[idx];
            let body = self.body_rect(w);
            w.opaque && (stretch || w.content.as_ref().is_some_and(|c| c.w >= body.w && c.h >= body.h))
        };
        let old_clip = cv.clip();
        if full_opaque {
            cv.set_clip(old_clip.intersect(&Rect::new(r.x, r.y, r.w, th0 + radius.ceil() as i32 + 1)));
        }
        if bg.a < 0.999 && self.pal.blur > 0.0 {
            // Nur wo andere Fenster darunter liegen, muss neu weichgezeichnet werden
            let live = self.below(idx, r);
            let clip = cv.clip();
            cv.set_clip(clip.intersect(&live));
            glass::blur_behind(cv, r, radius, &self.pal);
            if live != r {
                // Sonst ist da nur das Hintergrundbild: vorberechnete Unschärfe kopieren (schnell)
                self.ensure_wall_blur();
                let mut rest = vec![r];
                if !live.is_empty() {
                    rest = vec![
                        Rect::new(r.x, r.y, r.w, live.y - r.y),
                        Rect::new(r.x, live.bottom(), r.w, r.bottom() - live.bottom()),
                        Rect::new(r.x, live.y, live.x - r.x, live.h),
                        Rect::new(live.right(), live.y, r.right() - live.right(), live.h),
                    ];
                }
                if let Some((img, _)) = &self.wall_blur {
                    for part in rest {
                        cv.set_clip(clip.intersect(&part));
                        glass::copy_rounded(cv, r, radius, img);
                    }
                }
            }
            cv.set_clip(clip);
        }
        cv.fill_rrect(r, radius, &Paint::Solid(bg), true);
        cv.set_clip(old_clip);

        // Titelzeile
        let th = (self.px(TITLE_H) as f32 * scale) as i32;
        cv.fill_rect(Rect::new(r.x, r.y + th - 1, r.w, 1), self.pal.line);
        if let Some(f) = self.fonts.bold() {
            let size = 13.0 * s * scale;
            let t = f.ellipsize(&title, size, r.w as f32 - 220.0 * s);
            let tw = f.measure(&t, size);
            let base = r.y as f32 + th as f32 / 2.0 + (f.ascent(size) + f.descent(size)) / 2.0;
            f.draw(cv, r.x as f32 + (r.w as f32 - tw) / 2.0, base, &t, size, if active { self.pal.text } else { self.pal.text_dim });
        }
        if scale > 0.99 {
            let w = &self.windows[idx];
            let maxed = w.tile == Tile::Max;
            let btns = [(0u8, self.title_button_in(r, 0), Icon::Close), (1, self.title_button_in(r, 1), if maxed { Icon::Restore } else { Icon::Maximize }), (2, self.title_button_in(r, 2), Icon::Minimize)];
            for (n, cb, icon) in btns {
                let hot = self.close_hover == Some((id, n));
                let bgc = match (hot, n) {
                    (true, 0) => Color::rgb(0xFF, 0x45, 0x3A),
                    (true, _) => self.pal.accent,
                    _ => self.pal.hover,
                };
                cv.fill_circle(cb.x as f32 + cb.w as f32 / 2.0, cb.y as f32 + cb.h as f32 / 2.0, cb.w as f32 / 2.0, bgc);
                let isz = self.px(12.0);
                let ic = if hot { Color::WHITE } else { self.pal.text_dim };
                self.icons.draw(cv, icon, cb.x + (cb.w - isz) / 2, cb.y + (cb.h - isz) / 2, isz, ic);
            }
        }

        // Inhalt (mit abgerundeten unteren Ecken)
        if content_some {
            let body = Rect::new(r.x, r.y + th, r.w, r.h - th);
            let shape = RRect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32, radius, true);
            let w = &self.windows[idx];
            if let Some(img) = &w.content {
                if stretch {
                    let old = cv.clip();
                    cv.set_clip(old.intersect(&body));
                    cv.draw_image_stretch_fast(img, body, w.opaque);
                    cv.set_clip(old);
                } else if (scale - 1.0).abs() < 0.005 {
                    blit_rounded(cv, img, body, &shape, radius, false, w.opaque);
                } else {
                    let dst = Rect::new(body.x, body.y, (img.w as f32 * scale) as i32, (img.h as f32 * scale) as i32);
                    let old = cv.clip();
                    cv.set_clip(old.intersect(&body));
                    cv.draw_image_scaled(img, dst, 1.0);
                    cv.set_clip(old);
                }
            }
        }

        if self.pal.mode == lucent_ui::theme::GlassMode::Liquid {
            glass::rim(cv, r, radius, self.pal.glow.a * if active { 1.0 } else { 0.55 });
        } else {
            let border = if active { self.pal.glow.mul_alpha(0.8) } else { self.pal.border.mul_alpha(0.6) };
            cv.stroke_rrect(r, radius, 1.0, &Paint::Solid(border), true);
        }

        if let Some(b) = before {
            fade_over(cv, &b, r.inset(-self.px(48.0)), opacity);
        }
    }

    // ------------------------------------------------------------------ Zeichnen

    /// Alles im Bereich `damage` neu zeichnen.
    pub fn render(&mut self, cv: &mut Canvas, damage: Rect, now: u64) {
        self.frame_now = now;
        // Fertig geschlossene Fenster entfernen
        self.windows.retain(|w| !(w.closing && !w.open.running(now)));
        self.ringed(cv, damage, None, &mut |d, cv, r| d.render_in(cv, r, now));
    }

    /// Unschärfe braucht ihre Umgebung. Außerhalb von `area` steht aber schon das fertige
    /// Bild samt Glas: dort einen Rand mitzeichnen und danach wieder zurücksetzen.
    /// `skip`: dieses Fenster wird nicht gezeichnet
    fn ringed(&mut self, cv: &mut Canvas, area: Rect, skip: Option<u32>, draw: &mut dyn FnMut(&mut Desktop, &mut Canvas, Rect)) {
        let wide = area.inset(-self.px(40.0)).intersect(&cv.bounds());
        if wide == area || !self.glass_over_windows(area, skip) {
            return draw(self, cv, area);
        }
        let ring = [
            Rect::new(wide.x, wide.y, wide.w, area.y - wide.y),
            Rect::new(wide.x, area.bottom(), wide.w, wide.bottom() - area.bottom()),
            Rect::new(wide.x, area.y, area.x - wide.x, area.h),
            Rect::new(area.right(), area.y, wide.right() - area.right(), area.h),
        ];
        let old: Vec<(Rect, Image)> = ring.into_iter().filter(|r| !r.is_empty()).map(|r| (r, cv.snapshot(r))).collect();
        draw(self, cv, wide);
        cv.reset_clip();
        for (r, img) in old {
            cv.copy_image(&img, r.x, r.y);
        }
    }

    /// Liegt in `r` Glas über einem Fenster (dann wird dort live weichgezeichnet)?
    fn glass_over_windows(&self, r: Rect, skip: Option<u32>) -> bool {
        if self.pal.blur <= 0.0 || self.fullscreen().is_some() {
            return false;
        }
        (0..self.windows.len()).any(|i| {
            let w = &self.windows[i];
            let f = self.visual_frame_of(w, self.frame_now).intersect(&r);
            Some(w.id) != skip && w.ws == self.ws && !w.minimized && w.framed() && !f.is_empty() && !self.below(i, f).is_empty()
        })
    }

    /// Alles unter den Fenstern
    fn draw_back(&mut self, cv: &mut Canvas, now: u64) {
        cv.copy_image(&self.wallpaper, 0, 0);
        self.draw_player(cv, now);
        if let Some((_, r)) = self.snap {
            let rad = self.settings.num("windows.radius", 14.0) * self.s;
            cv.fill_rrect(r, rad, &Paint::Solid(self.pal.accent.with_alpha(0.18)), true);
            cv.stroke_rrect(r, rad, 1.5, &Paint::Solid(self.pal.accent.with_alpha(0.7)), true);
        }
    }

    fn draw_popups(&mut self, cv: &mut Canvas, now: u64) {
        self.draw_layer(cv, true, None, now);
    }

    fn draw_windows(&mut self, cv: &mut Canvas, skip: Option<u32>, now: u64) {
        self.draw_layer(cv, false, skip, now);
    }

    /// Alle Fenster oder alle Menüs zeichnen
    fn draw_layer(&mut self, cv: &mut Canvas, popups: bool, skip: Option<u32>, now: u64) {
        if self.overview.is_some() {
            return;
        }
        let full = self.covering(now).map(|w| w.id);
        // Beim Wechsel der Arbeitsfläche gleitet die alte hinaus und die neue herein
        let t = self.ws_anim.value(now);
        let dir = if self.ws > self.ws_from { 1 } else { -1 };
        let gap = self.w + self.px(40.0);
        let layers: Vec<(u8, i32)> = if self.ws_anim.running(now) {
            vec![(self.ws_from, (-(dir * gap) as f32 * t) as i32), (self.ws, ((dir * gap) as f32 * (1.0 - t)) as i32)]
        } else {
            vec![(self.ws, 0)]
        };
        for (ws, dx) in layers {
            for i in 0..self.windows.len() {
                let w = &self.windows[i];
                // verkleinerte Fenster nur, solange die Animation läuft
                if w.ws != ws || w.popup.is_some() != popups || !w.drawn(now) || Some(w.id) == skip || !popups && full.is_some_and(|id| id != w.id) {
                    continue;
                }
                // Das mitgenommene Fenster steht still, die Flächen ziehen darunter durch
                let carried = self.ws_carry.is_some_and(|c| w.id == c || w.popup == Some(c));
                self.draw_dx = if carried { 0 } else { dx };
                self.draw_window(cv, i, now);
            }
        }
        self.draw_dx = 0;
    }

    fn render_in(&mut self, cv: &mut Canvas, damage: Rect, now: u64) {
        cv.set_clip(damage);
        let hidden = self.splash.as_ref().is_some_and(|s| s.covers(now));
        let big = self.entering_big();
        let covered = hidden || !big && self.lock.as_ref().map(|l| l.opacity(now) >= 1.0).unwrap_or(false) || self.shot.is_some();
        // Bedenkzeit oder App-Register decken den Desktop ganz mit ihrem Schleier ab
        let power_fog = self.countdown_covers(now);
        let fogged = power_fog || self.register_covers(now);
        // Vollbild verdeckt alles andere: nichts darunter zeichnen
        let full = self.covering(now).map(|w| w.id);
        if !covered && power_fog {
            // Nur der Schleier der Bedenkzeit; er wird unten gezeichnet
        } else if !covered && self.switcher_covers() {
            self.draw_switcher(cv, now);
        } else if !covered {
            if !big && !fogged && full.is_none() {
                self.draw_stack(cv, now);
                self.draw_popups(cv, now);
            } else {
                if big {
                    self.draw_enter_back(cv, now);
                }
                // Im Vollbild (Spiel) den Speicher freigeben
                if full.is_some() {
                    self.under = None;
                }
                // Unter dem Schleier ändert sich nichts Sichtbares
                if !fogged {
                    self.draw_windows(cv, None, now);
                    self.draw_popups(cv, now);
                }
            }
            self.draw_overview(cv, now);
            self.draw_register_back(cv, now);
            if self.fullscreen().is_none() {
                self.draw_bar(cv);
                self.draw_peek(cv, now);
            }
            self.draw_register(cv, now);
            self.draw_overlay(cv, now);
            self.draw_switcher(cv, now);
            self.draw_mode_confirm(cv);
            if !big {
                self.draw_news(cv);
            }
        }
        if !covered {
            let geo = self.notes_geo();
            self.notes.draw(cv, &geo, &self.fonts, &self.pal, now, &|cv, app, x, y, sz| self.draw_note_icon(cv, app, x, y, sz));
        }
        if self.shot.is_some() {
            self.draw_shot(cv, now);
        }
        if !covered {
            self.draw_countdown(cv, now);
        }
        let dim = self.dim.value(now);
        if dim > 0.001 {
            cv.fill_rect(damage, Color::BLACK.with_alpha(0.55 * dim));
        }
        if let Some(l) = self.lock.as_ref().filter(|_| !hidden) {
            let t = now_unix();
            let local = DateTime::from_unix(t + self.zone.offset_at(t) as i64);
            l.draw(cv, &self.fonts, &mut self.icons, self.pal.accent, self.s, &local, big, now);
        }
        if big {
            self.draw_enter_word(cv, now);
        }
        if let Some(sp) = &self.splash {
            sp.draw(cv, &self.fonts, self.s, now);
        }
        if self.sw_cursor {
            if let Some(img) = &self.cursor_img {
                cv.draw_image(img, self.pointer.0 as i32 - self.cursor_hot.0, self.pointer.1 as i32 - self.cursor_hot.1, 1.0);
            }
        }
        cv.reset_clip();
    }

    /// Laufen Animationen? Dann braucht es weitere Bilder.
    pub fn animating(&mut self, now: u64) -> bool {
        self.tick(now);
        let mut any = false;
        if self.shot_animating(now) {
            self.damage_all();
            any = true;
        }
        let before = self.notes.list.len();
        let visible = self.lock.is_none();
        let animate = self.settings.bool("anim.enabled");
        self.notes.update(now, visible, animate);
        if self.notes.animating(now) || self.notes.list.len() != before {
            let a = self.notes_geo().area();
            self.damage_over(a);
            any |= self.notes.animating(now);
        }
        if let Some(sp) = &self.splash {
            if sp.finished(now) {
                self.splash = None;
            }
            self.damage_all();
            any = true;
        }
        any |= self.player_tick(now);
        any |= self.enter_tick(now);
        any |= self.overview_tick(now);
        if self.center_scroll.running(now) {
            self.overlay_damage();
            any = true;
        }
        if self.news_leaving && !self.news_anim.running(now) {
            (self.news, self.news_leaving) = (None, false);
            self.damage_all();
        }
        if self.news.is_some() && (self.news_scroll.running(now) || self.news_anim.running(now)) {
            self.damage_all();
            any = true;
        }
        if self.dim.running(now) {
            self.damage_all();
            any = true;
        }
        if let Some(l) = &self.lock {
            if l.finished(now) {
                self.lock = None;
                self.damage_all();
                return true;
            }
            if l.animating(now) {
                self.damage_all();
                any = true;
            }
        }
        if !matches!(self.overlay, Overlay::None) {
            let fade = self.ov_anim.running(now) || self.ov_closing;
            let run = fade || self.control.in_motion(now) || self.search_moving(now);
            // Danach noch ein Bild im Endzustand
            if std::mem::replace(&mut self.ov_moving, run) || run {
                if fade && matches!(self.overlay, Overlay::Search { .. }) {
                    self.damage_all();
                } else {
                    self.overlay_damage();
                }
            }
            any |= run;
        }
        if self.ws_anim.running(now) {
            self.damage_all();
            any = true;
        }
        any |= self.register_tick(now);
        any |= self.countdown_tick(now);
        if let Some(sw) = &self.switcher {
            if sw.closing && !sw.anim.running(now) {
                self.switcher = None;
                self.damage_all();
            } else if sw.anim.running(now) {
                // Abdunkeln betrifft den ganzen Bildschirm
                self.damage_all();
                any = true;
            } else if sw.turn.running(now) {
                let r = self.switcher_area();
                self.add_damage(r);
                any = true;
            }
        }
        self.update_bar_reveal(now);
        if (self.autohide() || self.dock_hides()) && self.bar_vis.running(now) {
            self.bar_strip_damage();
            self.dock_strip_damage();
            any = true;
        }
        self.sync_bars(now);
        let slide = self.slide_bar.running(now) || self.slide_dock.running(now);
        // Nach der Bewegung noch ein Bild in Ruhe
        if std::mem::replace(&mut self.slide_moving, slide) || slide || self.bar_lift.1.running(now) || self.bar_drop.1.running(now) {
            self.bar_changed();
            any = true;
        }
        for i in 0..self.windows.len() {
            let w = &self.windows[i];
            let (run, open) = (w.gliding(now), w.open.running(now) || w.closing);
            let seen = self.visual_frame_of(w, now);
            // Was im letzten Bild zu sehen war und was jetzt kommt; am Ende noch ein Bild in Ruhe
            if let Some(old) = w.shown {
                self.damage_of(self.windows[i].id, old.union(&seen).inset(-self.px(48.0)));
            }
            let w = &mut self.windows[i];
            w.shown = run.then_some(seen);
            let last = std::mem::replace(&mut w.moving, open) && !open;
            let id = w.id;
            if open || last {
                self.damage_window(id);
            }
            if last {
                self.windows[i].genie = None;
                self.windows[i].fly = self.windows[i].minimized;
            }
            any |= run || open;
        }
        any
    }

    // ------------------------------------------------------------------ Eingabe

    /// Hover in der Leiste und im Dock
    fn bar_motion(&mut self, x: f32, y: f32) {
        let hover = self.bar_items().iter().position(|it| it.rect.contains(x as i32, y as i32) && !matches!(it.kind, BarKind::Sep | BarKind::Space));
        if hover != self.bar_hover {
            self.bar_hover = hover;
            let (now, ms) = (self.now(), self.anim_ms(260));
            let back = if self.bar_drop.0 == hover { self.bar_drop.1 } else { Anim::fixed(0.0) };
            self.bar_drop = std::mem::replace(&mut self.bar_lift, (hover, back));
            self.bar_lift.1.go(1.0, now, ms, anim::SPRING);
            self.bar_drop.1.go(0.0, now, ms, anim::FLUID);
            self.bar_changed();
        }
    }

    pub fn pointer_motion(&mut self, x: f32, y: f32) {
        let old = self.pointer;
        self.pointer = (x.clamp(0.0, self.w as f32 - 1.0), y.clamp(0.0, self.h as f32 - 1.0));
        let (x, y) = self.pointer;
        if self.sw_cursor {
            self.add_damage(Rect::new(old.0 as i32 - 66, old.1 as i32 - 66, 132, 132));
            self.add_damage(Rect::new(x as i32 - 66, y as i32 - 66, 132, 132));
        }
        if self.lock.is_some() {
            return;
        }
        if self.shot.is_some() {
            self.damage_all();
            return;
        }
        let now = self.now();
        self.trail.push_back((now, x, y));
        while self.trail.front().is_some_and(|p| p.0 + 120 < now) || self.trail.len() > 256 {
            self.trail.pop_front();
        }
        self.update_bar_reveal(now);
        if self.countdown_open() {
            // Knopf „Abbrechen“ leuchtet unter dem Zeiger
            self.damage_all();
            return;
        }
        if self.register_motion(x, y) {
            // Das Dock liegt über dem Register und bleibt bedienbar
            self.bar_motion(x, y);
            return;
        }
        if self.overview_open() {
            return self.overview_motion(x, y);
        }
        match self.drag {
            Some(Drag::Move { id, mut ox, oy, sx, sy }) => {
                // Titelzeile bleibt immer greifbar: nicht unter der Leiste, nicht unter dem Rand
                let wa = self.work_area();
                let top_min = wa.y;
                let top_max = (wa.bottom() - self.px(TITLE_H)).max(top_min);
                let Some(w) = self.windows.iter().find(|w| w.id == id) else { return };
                let (tile, frame, restore) = (w.tile, w.frame, w.restore);
                // Angedocktes Fenster losziehen: frühere Größe, Zeiger bleibt an derselben Stelle der Titelzeile
                if tile != Tile::Free {
                    if (x - sx).abs() + (y - sy).abs() < self.px(12.0) as f32 {
                        return;
                    }
                    ox = ox * restore.w as f32 / frame.w.max(1) as f32;
                    if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
                        w.tile = Tile::Free;
                    }
                    self.drag = Some(Drag::Move { id, ox, oy, sx, sy });
                    let seen = self.windows.iter().find(|w| w.id == id).map(|w| self.visual_frame_of(w, now)).unwrap_or(frame);
                    self.set_frame(id, Rect::new((x - ox) as i32, ((y - oy) as i32).clamp(top_min, top_max), restore.w, restore.h));
                    // Schrumpft unter dem Zeiger auf die alte Größe
                    self.glide(id, seen, 300, anim::PIXEL, now);
                } else {
                    self.damage_window(id);
                    if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
                        w.frame.x = (x - ox) as i32;
                        w.frame.y = ((y - oy) as i32).clamp(top_min, top_max);
                    }
                    self.damage_window(id);
                }
                // Vorschau beim Andocken an Bildschirmränder
                let snap = self.snap_target(x, y).and_then(|t| self.tile_rect(t).map(|r| (t, r)));
                if snap.map(|s| s.0) != self.snap.map(|s| s.0) {
                    for r in [self.snap.map(|s| s.1), snap.map(|s| s.1)].into_iter().flatten() {
                        self.add_damage(r.inset(-self.px(4.0)));
                    }
                    self.snap = snap;
                }
                return;
            }
            Some(Drag::Resize { id, edges, sx, sy, start }) => {
                let (dx, dy) = ((x - sx) as i32, (y - sy) as i32);
                if self.tiling() {
                    self.tile_resize(id, edges, start, dx, dy);
                    return;
                }
                // Nie unter die Leiste (oben wie unten)
                let wa = self.work_area();
                let (mw, mh) = (self.px(MIN_W as f32), self.px(MIN_H as f32) + self.title_h());
                let mut r = start;
                if edges & 1 != 0 {
                    let nx = (start.x + dx).min(start.right() - mw);
                    r.w = start.right() - nx;
                    r.x = nx;
                }
                if edges & 2 != 0 {
                    r.w = (start.w + dx).max(mw);
                }
                if edges & 4 != 0 {
                    let ny = (start.y + dy).min(start.bottom() - mh).max(wa.y.min(start.y));
                    r.h = start.bottom() - ny;
                    r.y = ny;
                }
                if edges & 8 != 0 {
                    let nb = (start.bottom() + dy).min(wa.bottom().max(start.bottom()));
                    r.h = (nb - start.y).max(mh);
                }
                if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
                    w.tile = Tile::Free;
                }
                self.set_frame(id, r);
                return;
            }
            None => {}
        }
        self.peek_motion(x, y, now);
        self.bar_motion(x, y);
        self.player_motion(x, y);
        if self.sliding() {
            self.slide_to(x);
        }
        if let Overlay::Quick { kind, hover } = self.overlay {
            let h = self.quick_hit(x, y);
            if h != hover {
                self.overlay = Overlay::Quick { kind, hover: h };
                self.overlay_damage();
            }
        }
        // Offenes Menü: Nachbarn in der Menüleiste klappen beim Darüberfahren auf
        let items = self.bar_items();
        if let (Overlay::Menu { which, .. }, false) = (&self.overlay, self.ov_closing) {
            let over = items.iter().find(|i| i.rect.contains(x as i32, y as i32)).and_then(|i| match i.kind {
                BarKind::Menu(m) => Some(m),
                BarKind::Logo if !self.classic() => Some(0),
                _ => None,
            });
            if let Some(m) = over.filter(|m| m != which) {
                self.overlay_damage();
                self.overlay = Overlay::Menu { which: m, hover: None };
                self.ov_anim = Anim::fixed(1.0);
                self.overlay_damage();
                self.bar_changed();
            }
        }
        if let Overlay::Menu { which, hover } = self.overlay {
            let h = self.menu_hit(x, y);
            if h != hover {
                self.overlay = Overlay::Menu { which, hover: h };
                self.overlay_damage();
            }
        }
        // Schließen-Knopf
        let ch = self.window_at(x, y).and_then(|i| {
            let w = &self.windows[i];
            self.title_button_at(w, x, y).map(|n| (w.id, n))
        });
        if ch != self.close_hover {
            for (id, _) in [self.close_hover, ch].into_iter().flatten() {
                self.damage_window(id);
            }
            self.close_hover = ch;
        }
        // An das Fenster unter dem Zeiger weitergeben
        if matches!(self.overlay, Overlay::None) {
            if let Some(i) = self.window_at(x, y) {
                let body = self.body_rect(&self.windows[i]);
                if body.contains(x as i32, y as i32) {
                    self.actions.push(Action::PointerToClient(self.windows[i].id, x - body.x as f32, y - body.y as f32));
                }
            }
        }
    }

    pub fn button(&mut self, code: u16, pressed: bool, now: u64) {
        self.super_tap = false;
        if let Some(l) = &self.lock {
            // Ohne Passwort: Klick meldet an
            if pressed && !l.has_pw && !l.leaving {
                self.actions.push(Action::Unlock(String::new()));
            }
            return;
        }
        if self.shot.is_some() {
            return self.shot_button(code, pressed);
        }
        if self.countdown_open() {
            if pressed && code == 0x110 {
                let p = self.pointer;
                self.countdown_input(Some(p), None, now);
            }
            return;
        }
        if self.register_open() && self.register_button(code, pressed, now) {
            return;
        }
        if self.switcher_open() {
            if pressed {
                let (x, y) = self.pointer;
                match self.switcher_hit(x, y) {
                    Some(i) => {
                        if let Some(sw) = &mut self.switcher {
                            sw.sel = i;
                        }
                        self.switcher_commit(now);
                    }
                    None => self.switcher_close(now),
                }
            }
            return;
        }
        if self.asking() {
            if pressed {
                let p = self.pointer;
                self.mode_confirm_input(Some(p), None);
            }
            return;
        }
        if self.news_open() {
            if pressed && code == 0x110 {
                let p = self.pointer;
                self.news_input(Some(p), None);
            }
            return;
        }
        if self.overview_open() {
            if pressed && code == 0x110 {
                let (x, y) = self.pointer;
                self.overview_click(x, y, now);
            }
            return;
        }
        // Klick auf eine Mitteilung zeigt ihre App, Rechtsklick schließt sie nur
        if pressed {
            let geo = self.notes_geo();
            if let Some(id) = self.notes.hit(&geo, self.pointer.0 as i32, self.pointer.1 as i32, now) {
                let (app, body) = self.notes.list.iter().find(|n| n.id == id).map(|n| (n.app.clone(), n.body.clone())).unwrap_or_default();
                self.notes.dismiss(id, now);
                self.notes.history.retain(|n| n.id != id);
                self.notes.unread = self.notes.unread.min(self.notes.history.len());
                self.add_damage(geo.area());
                self.bar_changed();
                if code == 0x110 {
                    self.note_open(&app, &body, now);
                }
                return;
            }
        }
        if pressed && self.drag.is_none() && self.peek_click(self.pointer.0, self.pointer.1, now) {
            return;
        }
        let (x, y) = self.pointer;
        if !pressed && self.sliding() {
            self.slide_end();
            return;
        }
        if !pressed {
            if let Some(d) = self.drag.take() {
                // Gezogen ist nicht geklickt: gleich wieder angefasst zählt nicht als Doppelklick
                if matches!(d, Drag::Move { sx, sy, .. } if (x - sx).hypot(y - sy) > 4.0) {
                    self.title_click = (0, 0);
                }
                if let (true, Drag::Move { id, .. }) = (self.tiling(), d) {
                    // Tiling: Ziehen tauscht nur die Plätze
                    if let Some((_, r)) = self.snap.take() {
                        self.add_damage(r.inset(-self.px(4.0)));
                    }
                    self.push(id, now);
                    self.tile_swap(id, x, y);
                    return;
                }
                match (d, self.snap.take()) {
                    (Drag::Move { id, .. }, Some((t, r))) => {
                        self.add_damage(r.inset(-self.px(4.0)));
                        self.push(id, now);
                        self.set_tile(id, t);
                    }
                    (Drag::Move { id, .. }, None) if self.windows.iter().any(|w| w.id == id && w.tile == Tile::Free) => self.throw(id, now),
                    _ => {}
                }
                return;
            }
            // Loslassen geht an das Fenster, das den Druck bekommen hat (Menüeinträge!)
            if let Some(id) = self.press_target.take().or_else(|| self.focused()) {
                self.actions.push(Action::ButtonToClient(id, code, false));
            }
            return;
        }
        // Popup-Menüs: Klick hinein geht an die App, Klick daneben schließt sie
        if self.has_popups() && matches!(self.overlay, Overlay::None) {
            match self.window_at(x, y).filter(|&i| self.windows[i].popup.is_some()) {
                Some(i) => {
                    let id = self.windows[i].id;
                    self.press_target = Some(id);
                    self.actions.push(Action::ButtonToClient(id, code, true));
                    return;
                }
                None if self.grabbing_popups() => {
                    self.actions.push(Action::DismissPopups);
                    return;
                }
                // Nur X11-Menüs offen: der Klick geht normal ans Fenster darunter
                None => {}
            }
        }
        if code == 0x111 && self.quick_kind() == Some(QuickKind::Apps) && self.quick_context(x, y, now) {
            return;
        }
        // Offenes Menü / Suche
        match self.overlay {
            Overlay::Quick { kind, .. } => {
                // Klick auf das eigene Leisten-Symbol schließt; auf das andere wechselt
                let other = self.bar_items().into_iter().find(|it| it.rect.contains(x as i32, y as i32)).and_then(|it| match it.kind {
                    BarKind::Clipboard => Some(QuickKind::Clipboard),
                    // auch aus einer Unterseite heraus schließt das Symbol
                    BarKind::Control if kind.in_control() => Some(kind),
                    BarKind::Control => Some(QuickKind::Control),
                    BarKind::Tray => Some(QuickKind::Apps),
                    BarKind::Clock => Some(QuickKind::Center),
                    _ => None,
                });
                match other {
                    Some(k) if k != kind => self.open_quick(k, now),
                    Some(_) => self.close_overlay(now),
                    None => self.quick_click(x, y, now),
                }
                return;
            }
            Overlay::Menu { .. } => {
                let act = self.menu_hit(x, y).and_then(|i| self.open_menu_entries().swap_remove(i).act);
                self.close_overlay(now);
                self.bar_changed();
                if let Some(a) = act {
                    self.menu_do(a, now);
                }
                return;
            }
            Overlay::Search { .. } => {
                let r = self.search_rect();
                if !r.contains(x as i32, y as i32) {
                    self.close_overlay(now);
                } else {
                    let row0 = r.y + self.px(14.0) + self.px(46.0) + self.px(10.0);
                    if y as i32 >= row0 {
                        let i = ((y as i32 - row0) / self.px(40.0)) as usize;
                        self.activate_hit(Some(i), now);
                    }
                }
                return;
            }
            Overlay::None => {}
        }
        // Leiste
        let items = self.bar_items();
        if let Some(it) = items.iter().find(|it| it.rect.contains(x as i32, y as i32)) {
            match it.kind {
                BarKind::Logo => self.open_menu(now),
                BarKind::App(a) => {
                    let app = self.apps[a].clone();
                    let found = self.windows.iter().rev().find(|w| app.matches(&w.app_id) && !w.closing && w.ws == self.ws).or_else(|| self.windows.iter().rev().find(|w| app.matches(&w.app_id) && !w.closing)).map(|w| (w.id, w.ws));
                    if let Some((w, ws)) = found {
                        // Wie im Dock: aktives Fenster verkleinern, sonst hervorholen
                        let minimized = self.windows.iter().any(|x| x.id == w && x.minimized);
                        if !minimized && ws == self.ws && self.focused() == Some(w) {
                            self.minimize(w, now);
                        } else {
                            self.switch_ws(ws);
                            self.restore(w, now);
                        }
                    } else {
                        self.actions.push(Action::Launch(app.exec));
                    }
                }
                BarKind::Search => self.open_search(now),
                // Nur mit links, andere Tasten tun hier nichts
                BarKind::Register => {
                    if code == 0x110 {
                        self.toggle_register(now);
                    }
                }
                BarKind::Clock => self.open_quick(QuickKind::Center, now),
                BarKind::Menu(m) => self.open_menu_of(m, now),
                BarKind::TrayApp(i) if code == 0x111 => {
                    let key = self.tray[i].key.clone();
                    self.open_context(dock::Ctx::Tray(key), it.rect.x, it.rect.bottom() + self.px(4.0), now);
                }
                BarKind::TrayApp(i) => self.tray_click(i, now),
                BarKind::Downloads | BarKind::Trash => self.open_folder(it.kind == BarKind::Trash, now),
                BarKind::Power => self.open_menu(now),
                BarKind::Clipboard => self.open_quick(QuickKind::Clipboard, now),
                BarKind::Media => {
                    let k = if self.classic() { self.bar_scale() } else { 1.0 };
                    if !self.media_press(it.rect, x, k) {
                        self.open_quick(QuickKind::Control, now);
                    }
                }
                BarKind::Record => self.actions.push(Action::Record),
                BarKind::Control => self.open_quick(QuickKind::Control, now),
                BarKind::Tray => self.open_quick(QuickKind::Apps, now),
                BarKind::Workspaces => {
                    let r = it.rect;
                    let i = (0..WORKSPACES).min_by_key(|&i| (self.ws_dot_x(r, i) - x as i32).abs()).unwrap_or(0);
                    self.switch_ws(i);
                }
                _ => {}
            }
            return;
        }
        // Fensterkante: Größe ändern
        if let Some((id, edges)) = self.edge_at(x, y) {
            self.focus(id);
            if let Some(w) = self.windows.iter().find(|w| w.id == id) {
                self.drag = Some(Drag::Resize { id, edges, sx: x, sy: y, start: w.frame });
            }
            return;
        }
        // Fenster
        if let Some(i) = self.window_at(x, y) {
            let id = self.windows[i].id;
            self.focus(id);
            let w = self.windows.iter().find(|w| w.id == id).unwrap();
            match self.title_button_at(w, x, y) {
                Some(0) => {
                    self.actions.push(Action::Close(id));
                    return;
                }
                Some(1) => {
                    let t = if w.tile == Tile::Max { Tile::Free } else { Tile::Max };
                    self.set_tile(id, t);
                    return;
                }
                Some(2) => {
                    self.minimize(id, now);
                    return;
                }
                _ => {}
            }
            let body = self.body_rect(w);
            if w.tile == Tile::Full {
                // Vollbild lässt sich nicht verschieben oder in der Größe ziehen
                if body.contains(x as i32, y as i32) {
                    self.press_target = Some(id);
                    self.actions.push(Action::ButtonToClient(id, code, true));
                }
            } else if self.mods.logo && code == 0x111 {
                // Super + rechte Maustaste: Größe von der nächsten Ecke aus ändern
                let f = w.frame;
                let e = (if x < (f.x + f.w / 2) as f32 { 1 } else { 2 }) | (if y < (f.y + f.h / 2) as f32 { 4 } else { 8 });
                self.drag = Some(Drag::Resize { id, edges: e, sx: x, sy: y, start: f });
            } else if !body.contains(x as i32, y as i32) || self.mods.logo {
                // Titelzeile (oder Super + Ziehen überall): verschieben; Doppelklick maximiert
                let tile = w.tile;
                let frame = self.catch(id);
                if !self.mods.logo && self.title_click.0 == id && now.saturating_sub(self.title_click.1) < 400 {
                    self.title_click = (0, 0);
                    self.set_tile(id, if tile == Tile::Max { Tile::Free } else { Tile::Max });
                    return;
                }
                self.title_click = (id, now);
                self.drag = Some(Drag::Move { id, ox: x - frame.x as f32, oy: y - frame.y as f32, sx: x, sy: y });
            } else {
                self.press_target = Some(id);
                self.actions.push(Action::ButtonToClient(id, code, true));
            }
        } else {
            self.actions.push(Action::Focus(None));
            if code == 0x110 && !self.player_click(x, y) {
                self.live_click(x, y, now);
            }
        }
    }

    pub fn scroll(&mut self, dx: f32, dy: f32) {
        if self.lock.is_some() || self.shot.is_some() {
            return;
        }
        if self.news_open() {
            self.news_wheel(dy);
            return;
        }
        if self.countdown_open() || self.register_wheel(dx, dy) {
            return;
        }
        let (x, y) = self.pointer;
        if dy != 0.0 && self.control_wheel(x, y, dy < 0.0) {
            return;
        }
        if self.overview.is_some() {
            return;
        }
        if matches!(self.overlay, Overlay::Quick { kind: QuickKind::Center, .. }) && self.quick_rect().contains(x as i32, y as i32) {
            if dy != 0.0 {
                self.center_wheel(dy);
            }
            return;
        }
        if matches!(self.overlay, Overlay::Quick { kind: QuickKind::Clipboard, .. }) && self.quick_rect().contains(x as i32, y as i32) {
            if dy != 0.0 {
                self.clip_wheel(dy > 0.0);
            }
            return;
        }
        // Mausrad über dem Kontrollzentrum in der Leiste: Lautstärke
        let over_vol = self.bar_items().iter().any(|it| it.kind == BarKind::Control && it.rect.contains(x as i32, y as i32));
        if over_vol {
            if dy != 0.0 {
                self.refresh_volume();
                let step = if dy > 0.0 { -5 } else { 5 };
                self.set_volume(self.vol.0 as i32 + step);
            }
            return;
        }
        if let Some(i) = self.window_at(x, y) {
            self.actions.push(Action::ScrollToClient(self.windows[i].id, dx, dy));
        }
    }

    fn activate_hit(&mut self, idx: Option<usize>, now: u64) {
        let Overlay::Search { hits, sel, .. } = &self.overlay else { return };
        let i = idx.unwrap_or(*sel);
        if let Some(hit) = hits.get(i) {
            if let Some(a) = hit.action.clone() {
                self.close_overlay(now);
                if a == Action::Overview {
                    return self.open_overview(now);
                }
                self.actions.push(a);
            }
        }
    }

    fn tap_allowed(&self) -> bool {
        self.lock.is_none() && self.shot.is_none() && self.capture.is_none() && !self.countdown_open() && !self.asking() && !self.news_open() && !self.switcher_open() && !self.overview_open()
    }

    /// Tastendruck. Gibt true zurück, wenn der Desktop die Taste verbraucht hat.
    pub fn key(&mut self, code: u16, pressed: bool, now: u64) -> bool {
        let tapped = std::mem::replace(&mut self.super_tap, false);
        if matches!(code, 125 | 126) && !self.settings.bool("input.mac") {
            if pressed {
                self.super_tap = !(self.mods.ctrl || self.mods.alt || self.mods.shift);
            } else if tapped && self.tap_allowed() {
                self.key_inner(code, false, now);
                self.toggle_register(now);
                return true;
            }
        }
        if !pressed {
            if let Some(i) = self.short_held.iter().position(|c| *c == code) {
                self.short_held.remove(i);
                return true;
            }
            self.switcher_release(code, now);
        } else if !is_modifier(code) && self.capture_key(code) {
            return true;
        }
        if self.shot_hotkey(code, pressed) {
            return true;
        }
        if self.shot.is_some() && pressed && !matches!(code, 29 | 42 | 54 | 56 | 97 | 100 | 125 | 126) {
            self.shot_key(keymap::translate(self.layout, code, &Mods::default()));
            return true;
        }
        if pressed && !is_modifier(code) && self.shortcut_key(code, now) {
            self.short_held.push(code);
            return true;
        }
        if self.settings.bool("input.mac") {
            return self.mac_key(code, pressed, now);
        }
        self.key_inner(code, pressed, now)
    }

    /// Gedrückte Taste mit allem, was gerade gehalten wird
    pub(super) fn combo(&self, code: u16) -> Combo {
        let m = &self.mods;
        let key = match keymap::translate(self.layout, code, &Mods::default()) {
            Key::Char(c) => Key::Char(c.to_lowercase().next().unwrap_or(c)),
            k => k,
        };
        Combo { logo: m.logo || self.mac_cmd, ctrl: m.ctrl, alt: m.alt || self.mac_opt, shift: m.shift, key }
    }

    /// Tests schreiben nichts in die Einstellungen des Entwicklers
    pub(super) fn save_settings(&self) {
        if cfg!(test) {
            return;
        }
        if let Err(e) = self.settings.save() {
            eprintln!("lucent-shell: Einstellungen nicht gespeichert: {e}");
        }
    }

    /// Einstellungen → Tastenkürzel: die nächste Kombination gehört diesem Kürzel ("" = doch nicht)
    pub fn capture_shortcut(&mut self, id: &str) {
        self.capture = shortcuts::LIST.iter().find(|s| s.id == id).map(|s| s.id);
    }

    fn capture_key(&mut self, code: u16) -> bool {
        let Some(id) = self.capture else { return false };
        // Nur solange die Einstellungen vorn sind
        let there = self.lock.is_none() && self.focused().is_some_and(|f| self.windows.iter().any(|w| w.id == f && w.app_id == "settings"));
        let c = self.combo(code);
        let r = if there { shortcuts::record(&mut self.settings, id, c) } else { shortcuts::Taken::Cancel };
        match r {
            // Escape erreicht die Einstellungen, dort endet die Eingabe auch
            shortcuts::Taken::Cancel => {
                self.capture = None;
                return false;
            }
            shortcuts::Taken::Wait => {}
            shortcuts::Taken::Done => {
                self.save_settings();
                self.capture = None;
            }
        }
        self.short_held.push(code);
        true
    }

    /// Kürzel aus der Liste ausführen. true = verbraucht
    fn shortcut_key(&mut self, code: u16, now: u64) -> bool {
        if self.lock.is_some() || self.asking() || self.news_open() {
            return false;
        }
        let c = self.combo(code);
        let id = shortcuts::find(&self.settings, &c);
        // Beim Wechseln geht es mit Umschalt rückwärts
        let back = c.shift && id.is_none() && shortcuts::find(&self.settings, &Combo { shift: false, ..c }) == Some("switch");
        let Some(id) = id.or(back.then_some("switch")) else { return false };
        // Diese Ansichten haben eigene Tasten
        if self.switcher_open() && id != "switch" {
            return false;
        }
        if self.overview_open() && id != "overview" && !(self.settings.bool("input.mac") && id.starts_with("ws")) {
            return false;
        }
        self.run_shortcut(id, back, now);
        true
    }

    fn run_shortcut(&mut self, id: &str, back: bool, now: u64) {
        let start = |d: &mut Self, cmd: &str| d.actions.push(Action::Launch(cmd.into()));
        match id {
            "close" => {
                if let Some(id) = self.focused() {
                    self.actions.push(Action::Close(id));
                }
            }
            "desktop" => self.show_desktop(now),
            "switch" => self.switcher_step(back, now),
            "overview" => self.open_overview(now),
            "full" => self.toggle_full(),
            "max" => self.toggle_tile(Tile::Max),
            "left" => self.toggle_tile(Tile::Left),
            "right" => self.toggle_tile(Tile::Right),
            "down" => {
                // Angedockt → frei, frei → in die Leiste
                if let Some(id) = self.focused() {
                    match self.windows.iter().find(|w| w.id == id).map(|w| w.tile) {
                        Some(Tile::Full) => self.set_full(id, false),
                        Some(Tile::Free) | None => self.minimize(id, now),
                        // ⌘M verkleinert wie am Mac immer
                        _ if self.settings.bool("input.mac") => self.minimize(id, now),
                        _ => self.set_tile(id, Tile::Free),
                    }
                }
            }
            "tiling" => self.toggle_tiling(now),
            "search" if matches!(self.overlay, Overlay::Search { .. }) && !self.ov_closing => self.close_overlay(now),
            "search" => self.open_search(now),
            "monitor" => self.task_manager(now),
            "menu" => self.open_menu(now),
            "control" => self.open_quick(QuickKind::Control, now),
            "center" => self.open_quick(QuickKind::Center, now),
            "clipboard" => self.open_quick(QuickKind::Clipboard, now),
            "terminal" => start(self, "/bin/lucent-term"),
            "settings" => start(self, "/bin/lucent-settings"),
            "files" => start(self, "/bin/lucent-files"),
            "lock" => self.actions.push(Action::Lock),
            "record" => self.actions.push(Action::Record),
            _ => {
                let n = match &id[2..] {
                    "-" => self.ws.wrapping_sub(1),
                    "+" => self.ws + 1,
                    n => n.parse::<u8>().unwrap_or(1) - 1,
                };
                if n < WORKSPACES {
                    if id.starts_with("to") {
                        self.move_to_ws(n);
                    } else {
                        self.switch_ws(n);
                    }
                }
            }
        }
    }

    /// Haltetaste des Fensterwechslers losgelassen: gewähltes Fenster nach vorn
    fn switcher_release(&mut self, code: u16, now: u64) {
        let held = |c: &Combo| match code {
            56 | 100 => c.alt,
            125 | 126 => c.logo,
            29 | 97 => c.ctrl,
            _ => false,
        };
        if self.switcher_open() && shortcuts::of(&self.settings, "switch").iter().any(held) {
            self.switcher_commit(now);
        }
    }

    /// Bedienung wie auf dem Mac: ⌘ ist die Befehlstaste (⌘C = Kopieren usw.), ⌥ die
    /// Wahltaste (Sonderzeichen, wortweise springen). Beide gehen nie direkt an die Apps;
    /// stattdessen erzeugt der Compositor die passenden Strg-/AltGr-Tastendrücke.
    fn mac_key(&mut self, code: u16, pressed: bool, now: u64) -> bool {
        const CTRL: u16 = 29;
        const SHIFT: u16 = 42;
        const ALT: u16 = 56;
        const ALTGR: u16 = 100;
        match code {
            125 | 126 => {
                self.mac_cmd = pressed;
                return true;
            }
            56 | 100 => {
                self.mac_opt = pressed;
                // Sperrbildschirm: ⌥ als AltGr (Passwörter mit @ usw.)
                if self.lock.is_some() {
                    return self.key_inner(ALTGR, pressed, now);
                }
                return true;
            }
            _ => {}
        }
        if !pressed {
            if let Some(i) = self.mac_held.iter().position(|h| h.0 == code) {
                let (_, seq) = self.mac_held.remove(i);
                for (c, p) in seq {
                    self.key_inner(c, p, now);
                }
                return true;
            }
            return self.key_inner(code, false, now);
        }
        if self.lock.is_some() {
            return self.key_inner(code, true, now);
        }
        // Umschalt und Strg zu ⌘ oder ⌥ dazu: einfach durchreichen
        if is_modifier(code) {
            return self.key_inner(code, true, now);
        }
        let key = keymap::translate(self.layout, code, &Mods::default());
        if self.switcher_open() && self.switcher_key(key, now) {
            return true;
        }
        let ctrl = self.mods.ctrl;
        let shift = self.mods.shift;
        // Ereignisse senden: `down` jetzt, `up` beim Loslassen von `code`
        let send = |d: &mut Self, down: Vec<(u16, bool)>, up: Vec<(u16, bool)>| {
            for (c, p) in down {
                d.key_inner(c, p, now);
            }
            d.mac_held.push((code, up));
            true
        };
        if self.mac_cmd {
            // ⌘H verkleinert wie ⌘M
            if key == Key::Char('h') && !ctrl && !shift {
                if let Some(id) = self.focused() {
                    self.minimize(id, now);
                }
                return true;
            }
            // Textbewegung wie am Mac
            let c_down = if ctrl { vec![] } else { vec![(CTRL, true)] };
            let c_up = if ctrl { vec![] } else { vec![(CTRL, false)] };
            match key {
                Key::Left => return send(self, vec![(102, true)], vec![(102, false)]),
                Key::Right => return send(self, vec![(107, true)], vec![(107, false)]),
                Key::Up | Key::Down => {
                    let k = if key == Key::Up { 102 } else { 107 };
                    return send(self, [c_down.clone(), vec![(k, true)]].concat(), [vec![(k, false)], c_up.clone()].concat());
                }
                Key::Backspace => {
                    // bis zum Zeilenanfang löschen: markieren, dann löschen
                    let mut d = if shift { vec![] } else { vec![(SHIFT, true)] };
                    d.extend([(102, true), (102, false)]);
                    if !shift {
                        d.push((SHIFT, false));
                    }
                    d.push((14, true));
                    return send(self, d, vec![(14, false)]);
                }
                _ => {}
            }
            // Alles andere: ⌘X → Strg+X (im Terminal ⌘C/⌘V → Strg+Umschalt+C/V)
            let term = self.focused().and_then(|id| self.windows.iter().find(|w| w.id == id)).map(|w| w.app_id == "terminal" || w.app_id == "foot").unwrap_or(false);
            if term && matches!(key, Key::Char('c') | Key::Char('v')) && !shift {
                return send(self, [c_down.clone(), vec![(SHIFT, true), (code, true)]].concat(), [vec![(code, false), (SHIFT, false)], c_up].concat());
            }
            return send(self, [c_down, vec![(code, true)]].concat(), [vec![(code, false)], c_up].concat());
        }
        if self.mac_opt {
            match key {
                Key::Left | Key::Right | Key::Backspace | Key::Delete => {
                    let (d, u) = if ctrl { (vec![], vec![]) } else { (vec![(CTRL, true)], vec![(CTRL, false)]) };
                    return send(self, [d, vec![(code, true)]].concat(), [vec![(code, false)], u].concat());
                }
                Key::Char(_) => return send(self, vec![(ALTGR, true), (code, true)], vec![(code, false), (ALTGR, false)]),
                _ => return send(self, vec![(ALT, true), (code, true)], vec![(code, false), (ALT, false)]),
            }
        }
        self.key_inner(code, true, now)
    }

    /// Downloads oder Papierkorb aus dem Dock: höchstens ein Fenster. „Dateien“ nennt den Ordner
    /// im Titel, daran ist es zu erkennen.
    fn open_folder(&mut self, trash: bool, now: u64) {
        let (name, dir) = if trash { ("Papierkorb", ".local/share/Trash/files") } else { ("Downloads", "Downloads") };
        let title = format!("Dateien – {name}");
        let here = |t: &str| t.strip_prefix(title.as_str()).is_some_and(|r| r.is_empty() || r.starts_with('/'));
        if let Some((id, ws)) = self.windows.iter().rev().find(|w| w.app_id == "files" && !w.closing && here(&w.title)).map(|w| (w.id, w.ws)) {
            self.switch_ws(ws);
            return self.restore(id, now);
        }
        // Doppelklick: Das erste Fenster ist unterwegs, aber noch nicht da
        let last = &mut self.folder_start[trash as usize];
        if last.is_some_and(|t| now.saturating_sub(t) < 2000) {
            return;
        }
        *last = Some(now);
        let home = std::env::var("HOME").unwrap_or_else(|_| "/home/lucent".into());
        self.actions.push(Action::Launch(format!("/bin/lucent-files {home}/{dir}")));
    }

    /// Super+Escape: Aufgabenmanager starten, ein offenes Fenster nach vorn holen
    fn task_manager(&mut self, now: u64) {
        if !matches!(self.overlay, Overlay::None) {
            self.close_overlay(now);
        }
        match self.windows.iter().find(|w| w.app_id == "monitor" && !w.closing).map(|w| (w.id, w.ws)) {
            Some((id, ws)) => {
                self.switch_ws(ws);
                self.restore(id, now);
            }
            None => self.actions.push(Action::Launch("/bin/lucent-apps monitor".into())),
        }
    }

    /// Home-Taste des Controllers: Konsolen-Modus starten oder nach vorn holen. Im Spiel nur
    /// nach langem Druck, der kurze gehört dort Steam.
    pub fn guide(&mut self, long: bool, now: u64) {
        let game = self.focused().and_then(|id| self.windows.iter().find(|w| w.id == id)).is_some_and(|w| apps::is_game(&w.app_id) || w.app_id.eq_ignore_ascii_case("steam"));
        if self.lock.is_some() || game && !long {
            return;
        }
        if !matches!(self.overlay, Overlay::None) {
            self.close_overlay(now);
        }
        self.close_register(now, false);
        match self.windows.iter().find(|w| w.app_id == "konsole" && !w.closing).map(|w| (w.id, w.ws)) {
            Some((id, ws)) => {
                self.switch_ws(ws);
                self.restore(id, now);
            }
            None => self.actions.push(Action::Launch("/bin/lucent-apps konsole".into())),
        }
    }

    fn key_inner(&mut self, code: u16, pressed: bool, now: u64) -> bool {
        let was_mod = self.mods.update(code, pressed);
        if self.lock.is_some() {
            if was_mod {
                self.actions.push(Action::ModKey(code, pressed));
            } else if pressed {
                self.lock_key(code, now);
            }
            return true;
        }
        if was_mod {
            // Umschalt, Strg usw. auch an die App (sie verfolgt die Modifikatoren selbst)
            // Sonst bleibt z. B. Super nach Super+L oder Super+Leertaste für die App „gedrückt“
            // und jede Taste wirkt als Kürzel statt als Eingabe.
            match self.focused().filter(|_| matches!(self.overlay, Overlay::None)) {
                Some(id) => self.actions.push(Action::KeyToClient(id, code, pressed)),
                None => self.actions.push(Action::ModKey(code, pressed)),
            }
            return false;
        }
        let key = keymap::translate(self.layout, code, &self.mods);
        if self.countdown_open() {
            if pressed {
                self.countdown_input(None, Some(key), now);
            }
            return true;
        }
        if self.register_open() && !(self.mods.ctrl || self.mods.logo || self.mods.alt) {
            if pressed {
                self.register_key(key, now);
            }
            return true;
        }
        if self.asking() {
            if pressed {
                self.mode_confirm_input(None, Some(key));
            }
            return true;
        }
        if self.news_open() {
            if pressed {
                self.news_input(None, Some(key));
            }
            return true;
        }

        if self.overview_open() {
            if pressed {
                self.overview_key(key, now);
            }
            return true;
        }

        if pressed && self.switcher_open() && self.switcher_key(key, now) {
            return true;
        }

        match &mut self.overlay {
            Overlay::Search { query, sel, hits, all } => {
                if !pressed {
                    return true;
                }
                match key {
                    Key::Escape => self.close_overlay(now),
                    Key::Enter => self.activate_hit(None, now),
                    Key::Down => {
                        if hits.is_empty() && query.is_empty() {
                            *all = true;
                            self.update_hits();
                        } else if *sel + 1 < hits.len() {
                            *sel += 1;
                        }
                        self.overlay_damage();
                    }
                    Key::Up => {
                        *sel = sel.saturating_sub(1);
                        self.overlay_damage();
                    }
                    Key::Backspace => {
                        let had = query.pop().is_some();
                        *all = false;
                        self.update_hits();
                        if had {
                            self.search_typed(false, now);
                        }
                        self.overlay_damage();
                    }
                    Key::Char(c) if !self.mods.ctrl && !self.mods.logo => {
                        query.push(c);
                        *all = false;
                        self.update_hits();
                        self.search_typed(true, now);
                        self.overlay_damage();
                    }
                    _ => {}
                }
                true
            }
            Overlay::Menu { .. } | Overlay::Quick { .. } => {
                if pressed && key == Key::Escape {
                    self.close_overlay(now);
                } else if pressed && matches!(self.overlay, Overlay::Quick { kind: QuickKind::Clipboard, .. }) {
                    self.clip_key(key, now);
                }
                true
            }
            Overlay::None => {
                if let Some(id) = self.focused() {
                    self.actions.push(Action::KeyToClient(id, code, pressed));
                }
                false
            }
        }
    }

    // ------------------------------------------------------------------ Mitteilungen

    fn notes_geo(&self) -> Geo {
        let top = if self.bar_bottom() { 0 } else { self.bar_rect().bottom() };
        Geo { w: self.w, top, s: self.s }
    }

    /// Neue Mitteilung (bei „Nicht stören“ wird sie verworfen).
    pub fn notify(&mut self, app: &str, title: &str, body: &str, now: u64) {
        // „~app“: dieselbe Mitteilung mit neuem Stand (z. B. Fortschritt) – nicht noch einmal sammeln
        let app = match app.strip_prefix('~') {
            Some(a) if self.notes.replace(a, title, body, now_unix()) => {
                let area = self.notes_geo().area();
                self.add_damage(area);
                if self.quick_kind() == Some(QuickKind::Center) {
                    self.overlay_damage();
                }
                return;
            }
            Some(a) => a,
            None => app,
        };
        self.notes.remember(app, title, body, now_unix());
        self.bar_changed();
        if self.quick_kind() == Some(QuickKind::Center) {
            // Offene Mitteilungszentrale: dort erscheint sie gleich
            self.notes.unread = 0;
            return self.overlay_damage();
        }
        if self.settings.bool("notifications.dnd") {
            return;
        }
        self.notes.push(app, title, body);
        let visible = self.lock.is_none();
        self.notes.update(now, visible, self.settings.bool("anim.enabled"));
        let a = self.notes_geo().area();
        self.add_damage(a);
    }

    /// Wann muss spätestens wieder etwas passieren (Mitteilung läuft ab, Ruhezustand)?
    pub fn next_deadline(&self) -> Option<u64> {
        let idle = match self.idle {
            0 => self.idle_at("power.dim_after").or_else(|| self.idle_at("power.screen_off_after")),
            1 => self.idle_at("power.screen_off_after"),
            _ => None,
        };
        [self.notes.next_deadline(), idle, self.idle_at("power.sleep_after"), self.sleep_at, self.control_deadline(), self.record_deadline(), self.overview_deadline(), self.live_deadline(), self.player_deadline(), self.auto_full.map(|f| f.1)].into_iter().flatten().min()
    }

    // ------------------------------------------------------------------ Ruhezustand

    fn idle_at(&self, key: &str) -> Option<u64> {
        let min = self.settings.num(key, 0.0);
        (min > 0.0).then(|| self.last_input + (min * 60_000.0) as u64)
    }

    /// Ruhemodus vorbereiten.
    pub fn sleep_soon(&mut self, now: u64) {
        self.overlay = Overlay::None;
        self.sleep_at = Some(now + if self.idle == 2 { 0 } else { 500 });
        self.damage_all();
    }

    /// Jetzt schlafen gehen? (einmal `true` je Wunsch)
    pub fn sleep_due(&mut self, now: u64) -> bool {
        if self.sleep_at.is_some_and(|t| now >= t) {
            self.sleep_at = None;
            return true;
        }
        if self.sleep_at.is_none() && self.idle_at("power.sleep_after").is_some_and(|t| now >= t) && !self.actions.contains(&Action::Sleep) {
            self.actions.push(Action::Sleep);
        }
        false
    }

    /// Eingabe: Ruhezustand beenden. Gibt true zurück, wenn der Bildschirm aus war.
    pub fn activity(&mut self, now: u64) -> bool {
        self.last_input = now;
        if self.idle == 0 {
            return false;
        }
        let was_off = self.idle == 2;
        self.idle = 0;
        self.dim.retarget(0.0, now, if was_off { 0 } else { 250 }, anim::FLUID);
        self.damage_all();
        was_off
    }

    /// Ist eine Ruhezeit um?
    pub fn idle_due(&self, now: u64) -> bool {
        ["power.dim_after", "power.screen_off_after", "power.sleep_after"].iter().any(|k| self.idle_at(k).is_some_and(|t| now >= t))
    }

    /// Fenster auf dieser Arbeitsfläche, nicht minimiert und nicht hinter dem Sperrbildschirm
    pub fn in_view(&self, id: u32) -> bool {
        self.lock.is_none() && self.windows.iter().any(|w| w.id == id && w.ws == self.ws && !w.minimized && !w.closing)
    }

    /// Prüft die Ruhezeiten. Gibt true zurück, wenn der Bildschirm jetzt ausgehen soll.
    pub fn idle_tick(&mut self, now: u64) -> bool {
        self.control_tick(now);
        self.record_tick(now);
        if self.last_input == 0 {
            self.last_input = now;
        }
        if self.idle == 0 && self.idle_at("power.dim_after").is_some_and(|t| now >= t) {
            self.idle = 1;
            self.dim.retarget(1.0, now, 1200, anim::FLUID);
            self.damage_all();
        }
        if self.idle < 2 && self.idle_at("power.screen_off_after").is_some_and(|t| now >= t) {
            self.idle = 2;
            return true;
        }
        false
    }

    // ------------------------------------------------------------------ Sperrbildschirm

    /// Bildschirm sperren. `has_pw`: ob ein Passwort gesetzt ist.
    /// Schriftzug beim Laden des Desktops
    pub fn start_splash(&mut self, now: u64) {
        if self.settings.bool("anim.enabled") {
            self.splash = Some(splash::Splash::new(self.w, self.h, self.pal.accent, now));
            self.damage_all();
        }
    }

    /// Das erste Bild ist wirklich auf dem Monitor: Er braucht nach dem Umschalten noch einen
    /// Moment, bis er etwas zeigt. Erst dann fängt der Schriftzug an.
    pub fn splash_visible(&mut self, now: u64) {
        if self.splash.is_some() {
            self.start_splash(now + 900);
        }
    }

    pub fn splash_open(&self) -> bool {
        self.splash.is_some()
    }

    pub fn lock(&mut self, has_pw: bool, now: u64, animate: bool) {
        if self.lock.as_ref().map(|l| !l.leaving).unwrap_or(false) {
            return;
        }
        self.overlay = Overlay::None;
        self.drag = None;
        let animate = animate && self.settings.bool("anim.enabled");
        self.lock = Some(Lock::new(&self.wallpaper, has_pw, now, animate));
        self.actions.push(Action::Focus(None));
        self.damage_all();
    }

    fn lock_key(&mut self, code: u16, now: u64) {
        let key = keymap::translate(self.layout, code, &self.mods);
        let Some(l) = &mut self.lock else { return };
        if l.leaving {
            return;
        }
        match key {
            Key::Enter => {
                let pw = std::mem::take(&mut l.pw);
                l.msg = None;
                self.actions.push(Action::Unlock(pw));
            }
            Key::Backspace => {
                l.pw.pop();
            }
            Key::Escape => lock::clear(&mut l.pw),
            Key::Char(c) if !self.mods.ctrl && !self.mods.logo && l.pw.len() < 256 => {
                l.pw.push(c);
                l.msg = None;
            }
            _ => return,
        }
        let _ = now;
        self.damage_all();
    }

    /// Antwort von lucent-init auf die Passwortprüfung.
    pub fn unlock_result(&mut self, answer: &str, now: u64) {
        let Some(l) = &mut self.lock else { return };
        match answer {
            "ok" => {
                if self.settings.bool("anim.enabled") {
                    l.leave(now);
                    self.start_enter(true, now);
                } else {
                    self.lock = None;
                }
            }
            "wait" => l.fail("Zu viele Versuche – bitte kurz warten", now),
            "fail" => l.fail("Falsches Passwort", now),
            _ => l.fail("Passwort kann gerade nicht geprüft werden", now),
        }
        self.damage_all();
    }

    /// Für die Vorschau: Sperrbildschirm mit eingetipptem Passwort.
    /// Für die Vorschau: Anmeldung ohne Passwort
    /// Nach dem Anmelden, zur Zeit `at`
    pub fn preview_enter(&mut self, at: u64) {
        self.lock(false, 0, false);
        self.unlock_result("ok", at);
    }

    pub fn preview_login(&mut self) {
        self.lock(false, 0, false);
        if let Some(l) = &mut self.lock {
            l.user = "lucent".into();
        }
    }

    pub fn preview_lock(&mut self) {
        self.lock(true, 0, false);
        if let Some(l) = &mut self.lock {
            l.pw = "geheim".into();
            l.user = "lucent".into();
        }
    }

    /// Für die Vorschau: zwei Mitteilungen
    pub fn preview_notes(&mut self) {
        self.notify("terminal", "Build fertig", "lucentos-core.img wurde erfolgreich erstellt", 1);
        self.notify("settings", "Netzwerk verbunden", "eth0 · 192.168.1.42", 1);
    }

    /// Für die Vorschau: Suche mit Text füllen.
    /// Für die Vorschau: App-Register mit vielen Apps, `at` = Zeitpunkt des Öffnens
    pub fn preview_register(&mut self, view: &str, query: &str, at: u64) {
        let more = [
            ("firefox", "Firefox", "network webbrowser"), ("box-steam", "Steam", "game"), ("spotify", "Spotify", "audiovideo"),
            ("discord", "Discord", "network chat"), ("heroic", "Heroic", "game"), ("obs", "OBS Studio", "audiovideo"),
            ("prism", "Prism Launcher", "game"), ("vlc", "VLC", "audiovideo"), ("gimp", "GIMP", "graphics"),
            ("libreoffice", "LibreOffice", "office"), ("telegram", "Telegram", "network"), ("lutris", "Lutris", "game"),
            ("blender", "Blender", "graphics"), ("audacity", "Audacity", "audiovideo"), ("rechner", "Rechner", "utility"),
            ("thunderbird", "Thunderbird", "network email"), ("kate", "Kate", "utility"), ("bottles", "Bottles", "game"),
        ];
        let mut list = apps::builtin();
        for (id, name, cat) in more {
            list.push(App { id: id.into(), name: name.into(), exec: "x".into(), icon: id.into(), keywords: String::new(), pinned: false, wmclass: String::new(), image: None, category: cat.into(), source: None, package: None, flatpak: None });
        }
        list.sort_by_key(|a| a.name.to_lowercase());
        self.apps = list;
        self.settings.set("register.view", view);
        self.open_register(at);
        if let Some(r) = &mut self.register {
            r.preview_query(query);
        }
    }

    /// Für die Vorschau: Bedenkzeit vor dem Ausschalten, `at` = Zeitpunkt des Klicks
    pub fn preview_power(&mut self, what: Power, at: u64) {
        self.ask_power(what, at);
    }

    /// Für die Vorschau: Suche, deren Buchstaben zu diesen Zeitpunkten getippt wurden
    pub fn preview_typed(&mut self, q: &str, times: &[u64]) {
        self.preview_query(q);
        self.typed = times.to_vec();
        self.s_active = times.last().copied().unwrap_or(0);
    }

    pub fn preview_query(&mut self, q: &str) {
        if let Overlay::Search { query, .. } = &mut self.overlay {
            *query = q.into();
        }
        self.update_hits();
    }
    pub fn preview_menu(&mut self) {
        self.preview_menu_of(0);
    }
    pub fn preview_menu_of(&mut self, which: u8) {
        self.open_menu_of(which, 0);
        self.ov_anim = Anim::fixed(1.0);
        if let Overlay::Menu { hover, .. } = &mut self.overlay {
            *hover = Some(1);
        }
    }
    pub fn finish_animations(&mut self) {
        self.ov_anim = Anim::fixed(1.0);
        self.news_anim = Anim::fixed(1.0);
        self.control.reset_motion();
        self.ws_anim = Anim::fixed(1.0);
        if let Some(sw) = &mut self.switcher {
            sw.anim = Anim::fixed(1.0);
            sw.turn = Anim::fixed(0.0);
        }
        for w in &mut self.windows {
            w.open = Anim::fixed(1.0);
            // Zur Seite geschobene bleiben neben dem Bildschirm
            w.off = w.off.map(|a| Anim::fixed(a.to));
            w.fly = w.minimized && !w.aside;
        }
    }
}

/// Ergebnis mit dem vorherigen Inhalt mischen (für Ein-/Ausblenden).
fn fade_over(cv: &mut Canvas, before: &Image, r: Rect, opacity: f32) {
    let r = r.intersect(&cv.bounds());
    let t = (opacity.clamp(0.0, 1.0) * 256.0) as u32;
    let clip = cv.clip();
    let (x0, x1) = (r.x.max(clip.x), r.right().min(clip.right()).min(r.x + before.w));
    if x1 <= x0 {
        return;
    }
    for y in r.y.max(clip.y)..r.bottom().min(clip.bottom()).min(r.y + before.h) {
        let b = ((y - r.y) * before.w + x0 - r.x) as usize;
        let i = (y * cv.stride + x0) as usize;
        let n = (x1 - x0) as usize;
        lucent_ui::rows::fade(&mut cv.px[i..i + n], &before.px[b..b + n], t);
    }
}

/// Fensterinhalt zeichnen; Pixel außerhalb der abgerundeten Form werden ausgeblendet.
fn blit_rounded(cv: &mut Canvas, img: &Image, body: Rect, shape: &RRect, radius: f32, top: bool, opaque: bool) {
    let (x, y) = (body.x, body.y);
    let dst = Rect::new(x, y, img.w, img.h).intersect(&cv.clip()).intersect(&body);
    if dst.is_empty() {
        return;
    }
    let zone = (radius * 1.2).ceil() as i32 + 1;
    let bottom = body.bottom();
    let stride = cv.stride as usize;
    lucent_ui::par::bands(cv.px, stride, dst.y..dst.bottom(), dst.w as usize, |ys, px| for (py, line) in ys.zip(px.chunks_mut(stride)) {
        let corner_row = py >= bottom - zone || (top && py < body.y + zone);
        let srow = ((py - y) * img.w) as usize;
        if opaque && !corner_row {
            let (a, b) = (dst.x, dst.right());
            line[a as usize..b as usize].copy_from_slice(&img.px[srow + (a - x) as usize..srow + (b - x) as usize]);
            continue;
        }
        // Dazwischen am Stück mischen, nur an den Ecken rechnen
        let side = if corner_row { zone } else { 0 };
        let a = (x + side).clamp(dst.x, dst.right().max(dst.x));
        let b = (body.right() - side).clamp(a, dst.right().max(a));
        lucent_ui::rows::blend(&mut line[a as usize..b as usize], &img.px[srow + (a - x) as usize..srow + (b - x) as usize]);
        for px in (dst.x..a).chain(b..dst.right()) {
            let mut s = img.px[srow + (px - x) as usize];
            if corner_row && (px < x + zone || px >= body.right() - zone) {
                let c = shape.coverage(px as f32 + 0.5, py as f32 + 0.5);
                if c <= 0.0 {
                    continue;
                }
                s = lucent_ui::canvas::scale_px(s, (c * 256.0) as u32);
            }
            line[px as usize] = lucent_ui::canvas::blend(line[px as usize], s);
        }
    });
}

/// Netzwerkzustand für die Leiste.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetInfo {
    pub up: bool,
    pub wired: bool,
}

/// Liest den Zustand von lucent-net (/run/lucent/net); ohne den Dienst wird /sys gefragt.
fn net_info() -> NetInfo {
    if let Ok(text) = std::fs::read_to_string("/run/lucent/net") {
        let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('='))).unwrap_or("");
        return NetInfo { up: get("state") == "up", wired: get("kind") == "ethernet" };
    }
    let Ok(rd) = std::fs::read_dir("/sys/class/net") else { return NetInfo::default() };
    let up = rd.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        name != "lo" && std::fs::read_to_string(e.path().join("operstate")).map(|s| s.trim() == "up").unwrap_or(false)
    });
    NetInfo { up, wired: false }
}

/// Schatten-Maske: klein berechnen (Ecken + ein Mittelstück) und auf die Größe dehnen.
/// Entlang der geraden Kanten ändert sich der Schatten nicht – so kostet eine neue
/// Fenstergröße (Animationen!) nur noch Kopieren statt Weichzeichnen.
fn stretched_shadow(w: i32, h: i32, radius: f32, blur: f32) -> (Vec<u8>, i32) {
    let e = blur.ceil() as i32;
    let core = 2 * (radius.ceil() as i32 + 2 * e) + 2;
    if w <= core && h <= core {
        return Canvas::shadow_mask(w, h, radius, blur);
    }
    let (sw, sh) = (w.min(core), h.min(core));
    let (small, _) = Canvas::shadow_mask(sw, sh, radius, blur);
    let (smw, smh) = (sw + 2 * e, sh + 2 * e);
    let (mw, mh) = (w + 2 * e, h + 2 * e);
    // Ziel → Quelle: vordere Hälfte 1:1, hintere Hälfte vom Ende her, dazwischen die Mitte
    let map = |v: i32, big: i32, sm: i32| -> i32 {
        let half = sm / 2;
        if v < half {
            v
        } else if v >= big - (sm - half) {
            v - (big - sm)
        } else {
            half
        }
    };
    let cols: Vec<usize> = (0..mw).map(|x| map(x, mw, smw) as usize).collect();
    let mut m = vec![0u8; (mw * mh) as usize];
    for y in 0..mh {
        let sy = map(y, mh, smh) as usize;
        let src = &small[sy * smw as usize..(sy + 1) * smw as usize];
        let dst = &mut m[(y * mw) as usize..((y + 1) * mw) as usize];
        for (d, &c) in dst.iter_mut().zip(cols.iter()) {
            *d = src[c];
        }
    }
    (m, e)
}

#[cfg(test)]
mod mac_tests {
    use super::*;

    fn keys(d: &mut Desktop, seq: &[(u16, bool)]) -> Vec<(u16, bool)> {
        d.actions.clear();
        for &(c, p) in seq {
            d.key(c, p, 0);
        }
        d.actions.iter().filter_map(|a| if let Action::KeyToClient(_, c, p) = a { Some((*c, *p)) } else { None }).collect()
    }

    #[test]
    fn fenster_in_beliebigen_ausschnitten() {
        let mut d = Desktop::new(640, 480, "");
        d.settings.set("glass.windows", "true");
        let mut cur = Image::new(64, 64);
        cur.px.fill(0x80ff_ffff);
        d.use_software_cursor_hot(cur.px, 4, 4);
        for (i, alpha) in [0.0, 1.0].into_iter().enumerate() {
            let id = d.add_window("A", "a", 260, 200, true, 0);
            let b = d.body_rect(d.windows.iter().find(|w| w.id == id).unwrap());
            let mut img = Image::new(b.w, b.h);
            img.canvas().clear(Color::WHITE.with_alpha(alpha));
            d.set_content(id, img);
            d.set_frame(id, Rect::new(-90 + 420 * i as i32, 300, 260, 233));
        }
        let mut f = Image::new(640, 480);
        let mut x = 5u32;
        let mut rnd = |n: i32| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x % n as u32) as i32
        };
        for i in 0..1500 {
            d.pointer = (rnd(640) as f32, rnd(480) as f32);
            let dmg = Rect::new(rnd(640), rnd(480), rnd(300), rnd(200)).intersect(&Rect::new(0, 0, 640, 480));
            d.render(&mut f.canvas(), dmg, 10 + i);
        }
    }

    #[test]
    fn leiste_waechst_ganz_mit() {
        let mut d = Desktop::new(1920, 1080, "");
        d.settings.set("bar.design", "classic");
        let width = |d: &Desktop| d.bar_rect().w;
        let normal = width(&d);
        assert_eq!(d.bar_scale(), 1.0);
        d.settings.set("bar.height", "76");
        assert_eq!((d.bar_rect().h, d.bar_scale()), (76, 2.0));
        assert!((width(&d) - 2 * normal).abs() < 40);
        assert!(d.bar_items().iter().all(|i| i.rect.h == 60 && d.bar_rect().intersect(&i.rect) == i.rect));
        // Kleiner Bildschirm: nie breiter als der Platz
        let mut d = Desktop::new(800, 600, "");
        d.settings.set("bar.design", "classic");
        d.settings.set("bar.height", "76");
        let r = d.bar_rect();
        assert!(r.x >= 0 && r.right() <= 800, "{r:?}");
    }

    #[test]
    fn desktop_zeigen_und_kuerzel_aendern() {
        let mut d = Desktop::new(1280, 800, "/gibt/es/nicht");
        d.settings.set("input.mac", "false");
        d.layout = Layout::De;
        let l = d.add_window("L", "files", 300, 300, true, 0);
        let r = d.add_window("R", "settings", 300, 300, true, 0);
        d.set_frame(l, Rect::new(100, 100, 300, 300));
        d.set_frame(r, Rect::new(800, 100, 300, 300));
        let alt = |d: &mut Desktop, c: u16| keys(d, &[(56, true), (c, true), (c, false), (56, false)]);
        let seen = |d: &Desktop, id: u32, t: u64| d.visual_frame_of(d.windows.iter().find(|w| w.id == id).unwrap(), t);
        // Alt+D: links nach links, rechts nach rechts, nichts ist mehr zu treffen
        assert!(!alt(&mut d, 32).iter().any(|k| k.0 == 32), "D kommt nicht bei der App an");
        assert!(seen(&d, l, 60).x < 100 && seen(&d, r, 60).x > 800 && seen(&d, r, 60).x < 1280, "gleitet");
        assert!(seen(&d, l, 5000).right() <= 0 && seen(&d, r, 5000).x >= 1280);
        assert_eq!((d.focused(), d.window_at(850.0, 150.0).is_some()), (None, false));
        // Noch einmal: beide zurück, das vordere bleibt vorn
        alt(&mut d, 32);
        assert_eq!((d.focused(), seen(&d, l, 5000).x, seen(&d, r, 5000).x), (Some(r), 100, 800));
        // Einzeln über die Leiste zurückholen
        alt(&mut d, 32);
        d.restore(l, 0);
        assert_eq!((d.focused(), seen(&d, l, 5000).x, seen(&d, r, 5000).x >= 1280), (Some(l), 100, true));
        // Jetzt schiebt Alt+D wieder alle weg, danach kommen beide
        alt(&mut d, 32);
        alt(&mut d, 32);
        assert_eq!(d.windows.iter().filter(|w| !w.minimized).count(), 2);
        // Von Hand verkleinerte bleiben unten
        d.minimize(l, 0);
        alt(&mut d, 32);
        alt(&mut d, 32);
        assert_eq!(d.windows.iter().filter(|w| !w.minimized).map(|w| w.id).collect::<Vec<_>>(), [r]);
        // Alt+Q schließt
        alt(&mut d, 16);
        assert!(d.actions.contains(&Action::Close(r)));
        // Neues Kürzel aufnehmen: Buchstabe allein zählt nicht, Alt+W gilt sofort
        d.capture_shortcut("close");
        keys(&mut d, &[(17, true), (17, false)]);
        assert!(d.capture.is_some());
        alt(&mut d, 17);
        assert!(d.capture.is_none() && !d.actions.contains(&Action::Close(r)));
        alt(&mut d, 17);
        assert!(d.actions.contains(&Action::Close(r)));
        alt(&mut d, 16);
        assert!(!d.actions.contains(&Action::Close(r)), "altes Kürzel gilt nicht mehr");
        // Escape bricht ab, Rücktaste schaltet ab
        d.capture_shortcut("close");
        keys(&mut d, &[(1, true), (1, false)]);
        assert!(d.capture.is_none());
        d.capture_shortcut("close");
        keys(&mut d, &[(14, true), (14, false)]);
        alt(&mut d, 17);
        assert!(!d.actions.contains(&Action::Close(r)));
    }

    #[test]
    fn ordner_im_dock_nur_einmal() {
        let mut d = Desktop::new(1280, 800, "/gibt/es/nicht");
        let starts = |d: &Desktop| d.actions.iter().filter(|a| matches!(a, Action::Launch(c) if c.contains("lucent-files"))).count();
        // Doppelklick, bevor das Fenster da ist
        d.open_folder(false, 100);
        d.open_folder(false, 300);
        assert_eq!(starts(&d), 1);
        d.open_folder(true, 300);
        assert_eq!(starts(&d), 2, "der Papierkorb ist ein eigenes Fenster");
        let a = d.add_window("Dateien – Downloads/Spiele", "files", 400, 300, true, 0);
        d.add_window("Dateien – Downloads-alt", "files", 400, 300, true, 0);
        d.minimize(a, 5000);
        d.switch_ws(2);
        d.open_folder(false, 9000);
        assert_eq!((starts(&d), d.focused()), (2, Some(a)), "das offene Fenster kommt nach vorn");
        d.open_folder(true, 9000);
        assert_eq!(starts(&d), 3, "geschlossen: neu öffnen");
    }

    #[test]
    fn aufgabenmanager_mit_super_escape() {
        for mac in ["false", "true"] {
            let mut d = Desktop::new(1280, 800, "/gibt/es/nicht");
            d.settings.set("input.mac", mac);
            let starts = |d: &Desktop| d.actions.iter().filter(|a| matches!(a, Action::Launch(c) if c.ends_with("monitor"))).count();
            let press = [(125, true), (1, true), (1, false), (125, false)];
            d.open_search(0);
            keys(&mut d, &press);
            assert_eq!((starts(&d), d.ov_closing), (1, true), "auch aus der Suche");
            d.add_window("Aufgabenmanager", "monitor", 400, 300, true, 0);
            let m = d.focused();
            d.add_window("Text", "gedit", 400, 300, true, 0);
            keys(&mut d, &press);
            assert_eq!((starts(&d), d.focused()), (0, m), "kein zweites Fenster");
            keys(&mut d, &[(125, true), (42, true), (1, true), (1, false), (42, false), (125, false)]);
            assert!(matches!(d.overlay, Overlay::Menu { .. }) && starts(&d) == 0);
        }
    }

    #[test]
    fn home_taste_holt_die_konsole() {
        let mut d = Desktop::new(1280, 800, "/gibt/es/nicht");
        let starts = |d: &Desktop| d.actions.iter().filter(|a| matches!(a, Action::Launch(c) if c.ends_with("konsole"))).count();
        d.guide(false, 0);
        assert_eq!(starts(&d), 1);
        let k = d.add_window("Konsolen-Modus", "konsole", 400, 300, true, 0);
        let g = d.add_window("Spiel", "steam_app_42", 400, 300, true, 0);
        d.guide(false, 0);
        assert_eq!(d.focused(), Some(g), "kurz gehört im Spiel Steam");
        d.guide(true, 0);
        assert_eq!((starts(&d), d.focused()), (1, Some(k)));
    }

    #[test]
    fn windows_taste_oeffnet_das_register() {
        let mut d = Desktop::new(1280, 800, "/gibt/es/nicht");
        d.settings.set("input.mac", "false");
        d.add_window("Text", "gedit", 400, 300, true, 0);
        // Auch die App erfährt, dass Super wieder los ist
        assert_eq!(keys(&mut d, &[(125, true), (125, false)]), vec![(125, true), (125, false)]);
        assert!(d.register_open() && !d.mods.logo);
        keys(&mut d, &[(125, true), (125, false)]);
        assert!(!d.register_open());
        d.key(125, true, 0);
        d.button(0x110, true, 0);
        d.button(0x110, false, 0);
        d.key(125, false, 0);
        assert!(!d.register_open(), "Super + Ziehen verschiebt ein Fenster");
        keys(&mut d, &[(125, true), (30, true), (30, false), (125, false)]);
        assert!(!d.register_open(), "Super+A ist ein Kürzel");
    }

    #[test]
    fn befehlstaste() {
        let mut d = Desktop::new(1280, 800, "/gibt/es/nicht");
        d.settings.set("input.mac", "true");
        d.layout = Layout::DeMac;
        d.add_window("Text", "gedit", 400, 300, true, 0);
        // ⌘C → Strg+C, ⌘ selbst kommt nie an
        assert_eq!(keys(&mut d, &[(125, true), (46, true), (46, false), (125, false)]), vec![(29, true), (46, true), (46, false), (29, false)]);
        // ⌘← → Pos1
        assert_eq!(keys(&mut d, &[(125, true), (105, true), (105, false), (125, false)]), vec![(102, true), (102, false)]);
        // ⌥L → AltGr+L (= @ in der Mac-Belegung)
        assert_eq!(keys(&mut d, &[(56, true), (38, true), (38, false), (56, false)]), vec![(100, true), (38, true), (38, false), (100, false)]);
        // ⌥← → Strg+← (wortweise)
        assert_eq!(keys(&mut d, &[(56, true), (105, true), (105, false), (56, false)]), vec![(29, true), (105, true), (105, false), (29, false)]);
        // Normale Taste unverändert
        assert_eq!(keys(&mut d, &[(30, true), (30, false)]), vec![(30, true), (30, false)]);
        // ⌘Leertaste öffnet die Suche statt an die App zu gehen
        assert!(keys(&mut d, &[(125, true), (57, true), (57, false), (125, false)]).is_empty());
        // ⌘Tab (⌘ gehalten): Wechsler, beim Loslassen von ⌘ wechselt das Fenster
        d.add_window("Zwei", "files", 400, 300, true, 0);
        let vorne = d.focused();
        keys(&mut d, &[(125, true), (15, true), (15, false)]);
        assert!(d.switcher_open());
        keys(&mut d, &[(125, false)]);
        assert!(!d.switcher_open());
        assert_ne!(d.focused(), vorne);
        // Terminal: ⌘V → Strg+Umschalt+V
        let mut d = Desktop::new(1280, 800, "/gibt/es/nicht");
        d.settings.set("input.mac", "true");
        d.add_window("Terminal", "terminal", 400, 300, true, 0);
        assert_eq!(keys(&mut d, &[(125, true), (47, true), (47, false), (125, false)]), vec![(29, true), (42, true), (47, true), (47, false), (42, false), (29, false)]);
    }
}

#[cfg(test)]
mod tiling_tests {
    use super::*;

    #[test]
    fn fenster_teilen_sich_den_platz() {
        let mut d = Desktop::new(1280, 800, "/nicht/da");
        d.settings.set("windows.tiling", "true");
        let a = d.add_window("A", "a", 500, 400, true, 0);
        let fa = d.windows.iter().find(|w| w.id == a).unwrap().frame;
        assert_eq!(fa, d.work_area().inset((d.px(12.0) - d.px(8.0)).max(0)));
        let b = d.add_window("B", "b", 500, 400, true, 0);
        let (fa, fb) = (d.windows.iter().find(|w| w.id == a).unwrap().frame, d.windows.iter().find(|w| w.id == b).unwrap().frame);
        assert!(fa.right() < fb.x && fa.y == fb.y, "nebeneinander: {fa:?} {fb:?}");
        let c = d.add_window("C", "c", 500, 400, true, 0);
        let (fb, fc) = (d.windows.iter().find(|w| w.id == b).unwrap().frame, d.windows.iter().find(|w| w.id == c).unwrap().frame);
        assert!(fb.bottom() < fc.y && fb.x == fc.x, "rechts untereinander: {fb:?} {fc:?}");
        d.remove_window(c, 0);
        let fb = d.windows.iter().find(|w| w.id == b).unwrap().frame;
        assert_eq!(fb.bottom(), d.work_area().inset((d.px(12.0) - d.px(8.0)).max(0)).bottom());
    }

    #[test]
    fn ziehen_tauscht_plaetze() {
        let mut d = Desktop::new(1280, 800, "/nicht/da");
        d.settings.set("windows.tiling", "true");
        let a = d.add_window("A", "a", 500, 400, true, 0);
        let b = d.add_window("B", "b", 500, 400, true, 0);
        let (fa, fb) = (d.windows.iter().find(|w| w.id == a).unwrap().frame, d.windows.iter().find(|w| w.id == b).unwrap().frame);
        d.tile_swap(a, (fb.x + fb.w / 2) as f32, (fb.y + fb.h / 2) as f32);
        assert_eq!(d.windows.iter().find(|w| w.id == a).unwrap().frame, fb);
        assert_eq!(d.windows.iter().find(|w| w.id == b).unwrap().frame, fa);
    }

    #[test]
    fn x11_menue_faengt_keine_klicks() {
        let mut d = Desktop::new(1280, 800, "/nicht/da");
        let a = d.add_window("Steam", "steam", 500, 400, true, 0);
        let p = d.add_popup(a, Rect::new(10, 10, 50, 50), 0);
        assert!(d.grabbing_popups());
        d.set_popup_grab(p, false);
        assert!(!d.grabbing_popups());
    }

    fn frame(d: &Desktop, id: u32) -> Rect {
        d.windows.iter().find(|w| w.id == id).unwrap().frame
    }

    /// Kante ziehen: von der Kantenmitte um (dx, dy)
    fn ziehen(d: &mut Desktop, id: u32, edges: u8, dx: f32, dy: f32) {
        let f = frame(d, id);
        let (x, y) = ((f.x + f.w / 2) as f32, (f.y + f.h / 2) as f32);
        d.pointer_motion(x, y);
        d.begin_resize(id, edges);
        d.pointer_motion(x + dx, y + dy);
        d.button(0x110, false, 0);
    }

    #[test]
    fn groesse_aendern_endet_an_der_leiste() {
        for style in ["island", "full"] {
            for pos in ["top", "bottom"] {
                let mut d = Desktop::new(1280, 800, "/nicht/da");
                d.settings.set("bar.style", style);
                d.settings.set("bar.position", pos);
                let a = d.add_window("A", "a", 500, 400, true, 0);
                ziehen(&mut d, a, 4, 0.0, -700.0);
                ziehen(&mut d, a, 8, 0.0, 700.0);
                let (f, wa) = (frame(&d, a), d.work_area());
                assert_eq!((f.y, f.bottom()), (wa.y, wa.bottom()), "{style} {pos}");
                assert!(!f.overlaps(&d.bar_rect()), "{style} {pos}: {f:?}");
            }
        }
    }

    #[test]
    fn vollbild_hin_und_zurueck() {
        let mut d = Desktop::new(1280, 800, "/nicht/da");
        let bild = |w, h, c| {
            let mut i = Image::new(w, h);
            i.px.fill(c);
            i
        };
        let a = d.add_window("Spiel", "spiel", 500, 400, true, 0);
        let vorher = frame(&d, a);
        d.set_full(a, true);
        assert_eq!(frame(&d, a), Rect::new(0, 0, 1280, 800));
        // Die App bekommt die ganze Fläche, ohne Titelzeile
        assert!(d.actions.iter().any(|x| matches!(x, Action::Configure(i, 1280, 800, Tile::Full) if *i == a)));
        assert!(d.bar_items().is_empty() && d.edge_at(0.0, 0.0).is_none());
        d.set_content(a, bild(1280, 800, 0xff11_2233));
        d.finish_animations();
        let t = 10_000;
        assert!(d.direct(t).is_some());
        // Zeichnen zeigt überall das Spiel – auch wo sonst Leiste und Ecken sind
        let mut f = Image::new(1280, 800);
        let dmg = d.take_damage();
        assert_eq!(dmg, Rect::new(0, 0, 1280, 800));
        d.render(&mut f.canvas(), dmg, t);
        assert!(f.px.iter().all(|&p| p == 0xff11_2233));
        // Maximieren-Wunsch der App beendet das Vollbild nicht
        d.set_max(a, false);
        assert!(d.fullscreen().is_some());
        // Menü davor: normal zeichnen
        let p = d.add_popup(a, Rect::new(10, 10, 50, 50), t);
        assert!(d.direct(t + 5000).is_none());
        d.windows.retain(|w| w.id != p);
        // Kleineres Bild steht mittig auf Schwarz, der Zeiger passt dazu
        d.set_content(a, bild(640, 400, 0xff44_5566));
        assert!(d.direct(t).is_none());
        assert_eq!(d.body_of(a), Some(Rect::new(320, 200, 640, 400)));
        let dmg = d.take_damage();
        d.render(&mut f.canvas(), dmg, t);
        assert_eq!((f.px[0], f.px[400 * 1280 + 640]), (0xff00_0000, 0xff44_5566));
        // Zurück: alter Rahmen, Leiste wieder da, alles neu zeichnen
        d.set_full(a, false);
        assert_eq!(frame(&d, a), vorher);
        assert_eq!(d.take_damage(), Rect::new(0, 0, 1280, 800));
        assert!(!d.bar_items().is_empty());
    }

    #[test]
    fn vollbild_im_tiling() {
        let mut d = Desktop::new(1280, 800, "/nicht/da");
        d.settings.set("windows.tiling", "true");
        let a = d.add_window("A", "a", 500, 400, true, 0);
        let b = d.add_window("B", "b", 500, 400, true, 0);
        let vorher = (frame(&d, a), frame(&d, b));
        d.set_full(b, true);
        assert_eq!(frame(&d, b), Rect::new(0, 0, 1280, 800));
        d.set_full(b, false);
        assert_eq!((frame(&d, a), frame(&d, b)), vorher);
    }

    #[test]
    fn tiling_kante_verschiebt_die_teilung() {
        let mut d = Desktop::new(1280, 800, "/nicht/da");
        d.settings.set("windows.tiling", "true");
        let a = d.add_window("A", "a", 500, 400, true, 0);
        let b = d.add_window("B", "b", 500, 400, true, 0);
        let c = d.add_window("C", "c", 500, 400, true, 0);
        let (fa, fb, fc) = (frame(&d, a), frame(&d, b), frame(&d, c));
        // Außenkanten bleiben fest
        ziehen(&mut d, a, 4, 0.0, -300.0);
        ziehen(&mut d, c, 8, 0.0, 300.0);
        assert_eq!((frame(&d, a), frame(&d, b), frame(&d, c)), (fa, fb, fc));
        // Rechte Kante von A: B und C rücken mit
        ziehen(&mut d, a, 2, 100.0, 0.0);
        assert_eq!(frame(&d, a).right(), fa.right() + 100);
        assert_eq!((frame(&d, b).x, frame(&d, c).x), (fb.x + 100, fc.x + 100));
        // Linke Kante von C bewegt dieselbe Linie zurück
        ziehen(&mut d, c, 1, -100.0, 0.0);
        assert_eq!((frame(&d, a), frame(&d, b), frame(&d, c)), (fa, fb, fc));
        // Obere Kante von C: B wird kleiner; ganz nach oben bleibt B eine Mindesthöhe
        ziehen(&mut d, c, 4, 0.0, -50.0);
        assert_eq!((frame(&d, b).bottom(), frame(&d, c).y), (fb.bottom() - 50, fc.y - 50));
        ziehen(&mut d, c, 4, 0.0, -2000.0);
        assert!(frame(&d, b).h > 0 && frame(&d, c).y > frame(&d, b).bottom());
        assert!([a, b, c].iter().all(|&i| !frame(&d, i).overlaps(&d.bar_rect())));
    }

    #[test]
    fn nur_neue_punkte() {
        let text = "## 19.12.2026\n- Neu A\n- Neu B\n\n## 18.12.2026\n- Alt C\n- Alt D\n";
        let seen = vec!["Alt C".to_string(), "Alt D".to_string(), "Neu B".to_string()];
        let n = News::parse_unseen("2", "v", text, &seen).unwrap();
        assert_eq!(n.items, vec!["Neu A".to_string()]);
        assert_eq!(n.title, "19.12.2026");
        let all: Vec<String> = ["Neu A", "Neu B", "Alt C", "Alt D"].iter().map(|s| s.to_string()).collect();
        assert!(News::parse_unseen("2", "v", text, &all).is_none());
    }

    #[test]
    fn anmelden_ohne_passwort_per_klick() {
        let mut d = Desktop::new(1280, 800, "/nicht/da");
        d.lock(false, 0, false);
        d.button(0x110, true, 10);
        assert!(d.actions.iter().any(|a| matches!(a, Action::Unlock(p) if p.is_empty())));
    }

    #[test]
    fn leiste_durchgehend() {
        let mut d = Desktop::new(1280, 800, "/nicht/da");
        d.settings.set("bar.design", "classic");
        d.settings.set("bar.style", "full");
        let b = d.bar_rect();
        assert_eq!((b.x, b.y, b.w), (0, 0, 1280));
        let items = d.bar_items();
        assert!(items.first().unwrap().rect.x < 40 && items.last().unwrap().rect.right() > 1240);
        assert!(d.work_area().y >= b.bottom());
    }
}

#[cfg(test)]
mod wechsler_tests {
    use super::*;

    #[test]
    fn alt_tab_bleibt_auf_der_arbeitsflaeche() {
        let mut d = Desktop::new(1280, 800, "/gibt/es/nicht");
        d.settings.set("input.mac", "false");
        d.settings.set("anim.enabled", "false");
        let a = d.add_window("A", "files", 400, 300, true, 0);
        d.switch_ws(1);
        let b = d.add_window("B", "settings", 400, 300, true, 0);
        let c = d.add_window("C", "terminal", 400, 300, true, 0);
        d.key(56, true, 0);
        d.key(15, true, 0);
        let mut ids = d.switcher.as_ref().unwrap().ids.clone();
        ids.sort();
        assert_eq!(ids, [b, c], "A liegt auf einer anderen Arbeitsfläche");
        d.key(56, false, 0);
        assert_eq!((d.focused(), d.ws), (Some(b), 1));
        // Leere Arbeitsfläche: nichts zu wechseln
        d.switch_ws(2);
        d.key(56, true, 1);
        d.key(15, true, 1);
        assert!(!d.switcher_open());
        let _ = a;
    }

    #[test]
    fn fenster_nimmt_die_arbeitsflaeche_mit() {
        let mut d = Desktop::new(1280, 800, "/gibt/es/nicht");
        d.settings.set("windows.tiling", "true");
        let a = d.add_window("A", "files", 400, 300, true, 0);
        let b = d.add_window("B", "settings", 400, 300, true, 0);
        d.switch_ws(1);
        let c = d.add_window("C", "terminal", 400, 300, true, 0);
        d.switch_ws(0);
        d.focus(b);
        let half = d.windows.iter().find(|w| w.id == a).unwrap().frame;
        d.actions.clear();
        d.move_to_ws(1);
        assert_eq!((d.ws, d.focused()), (1, Some(b)));
        assert_eq!(d.actions.iter().rev().find(|a| matches!(a, Action::Focus(_))), Some(&Action::Focus(Some(b))));
        let at = |id: u32| d.windows.iter().find(|w| w.id == id).map(|w| (w.ws, w.frame)).unwrap();
        assert!(at(a).0 == 0 && at(a).1.w > half.w, "A füllt die alte Fläche wieder aus");
        assert!(at(c).0 == 1 && !at(c).1.overlaps(&at(b).1), "B und C teilen sich die neue");
    }

    #[test]
    fn suche_nur_mit_alt_r() {
        let mut d = Desktop::new(1280, 800, "/gibt/es/nicht");
        d.settings.set("input.mac", "false");
        for code in [125, 126] {
            d.key(code, true, 0);
            d.key(code, false, 0);
            assert!(matches!(d.overlay, Overlay::None), "Windows-Taste allein tut nichts");
        }
        d.key(56, true, 1);
        d.key(19, true, 1);
        d.key(19, false, 1);
        d.key(56, false, 1);
        assert!(matches!(d.overlay, Overlay::Search { .. }));
        d.key(1, true, 2);
        assert!(d.ov_closing);
    }

    #[test]
    fn neuigkeiten_kommen_und_gehen_weich() {
        let mut d = Desktop::new(1280, 800, "/gibt/es/nicht");
        d.show_news(News::parse("1", "0.6.2", "## Heute\n- Punkt\n").unwrap());
        assert!(d.news_open());
        let now = d.now();
        assert!(d.animating(now));
        d.key(28, true, now);
        // Schon nicht mehr bedienbar, aber noch zu sehen; „gesehen“ wird genau einmal gemeldet
        d.key(28, true, now);
        assert!(!d.news_open() && d.news.is_some());
        assert_eq!(d.actions.iter().filter(|a| matches!(a, Action::NewsSeen(_))).count(), 1);
        d.animating(now + 5000);
        assert!(d.news.is_none());
    }

    #[test]
    fn menueleiste_mitte_und_abstand() {
        let mut d = Desktop::new(1920, 1080, "/gibt/es/nicht");
        let at = |d: &Desktop, k| d.menu_items().into_iter().find(|i| i.kind == k).unwrap().rect;
        // Zwei füllende Abstandhalter: die Uhr steht in der Bildschirmmitte, obwohl links mehr liegt
        d.settings.set("bar.menu_layout", "logo,search,clipboard,flex,clock,flex,control");
        let r = at(&d, BarKind::Clock);
        assert!((r.x + r.w / 2 - 960).abs() <= 1, "{r:?}");
        let c = at(&d, BarKind::Control);
        assert!(c.right() > 1900 && c.right() <= 1920, "{c:?}");
        // Fester Abstand verschiebt um genau seine Breite
        d.settings.set("bar.menu_layout", "logo,clock");
        let x = at(&d, BarKind::Clock).x;
        d.settings.set("bar.menu_layout", "logo,space:40,clock");
        assert_eq!(at(&d, BarKind::Clock).x - x, d.px(40.0));
    }

    #[test]
    fn alt_tab_im_kreis() {
        let mut d = Desktop::new(1280, 800, "/gibt/es/nicht");
        d.settings.set("input.mac", "false");
        let a = d.add_window("A", "files", 400, 300, true, 0);
        let b = d.add_window("B", "settings", 400, 300, true, 0);
        let c = d.add_window("C", "terminal", 400, 300, true, 0);
        assert_eq!(d.focused(), Some(c));
        // Alt halten, zweimal Tab: C → B → A, Alt los → A vorn
        d.key(56, true, 0);
        d.key(15, true, 0);
        d.key(15, false, 0);
        d.key(15, true, 0);
        d.key(15, false, 0);
        assert!(d.switcher_open());
        d.key(56, false, 0);
        assert!(!d.switcher_open());
        assert_eq!(d.focused(), Some(a));
        // Esc bricht ab, nichts ändert sich
        d.key(56, true, 0);
        d.key(15, true, 0);
        d.key(1, true, 0);
        d.key(56, false, 0);
        assert_eq!(d.focused(), Some(a));
        let _ = b;
    }
}

#[cfg(test)]
mod leiste_tests {
    use super::*;

    fn arten(d: &Desktop) -> Vec<BarKind> {
        d.bar_items().into_iter().map(|i| i.kind).collect()
    }

    #[test]
    fn module_frei_waehlbar() {
        let mut d = Desktop::new(1920, 1080, "/gibt/es/nicht");
        d.settings.set("bar.design", "classic");
        // Eigene Reihenfolge, doppelte/randständige Trennstriche fallen weg
        d.settings.set("bar.layout", "sep,clock,sep,sep,search,power,sep");
        assert_eq!(arten(&d), vec![BarKind::Clock, BarKind::Sep, BarKind::Search, BarKind::Power]);
        // Apps: nur die gewählten, in dieser Reihenfolge
        d.settings.set("bar.layout", "apps");
        d.settings.set("bar.pinned", "files,terminal");
        let ids: Vec<String> = d.bar_items().iter().filter_map(|i| if let BarKind::App(a) = i.kind { Some(d.apps[a].id.clone()) } else { None }).collect();
        assert_eq!(ids, vec!["files", "terminal"]);
        // Keine Apps und keine geöffneten zeigen
        d.settings.set("bar.pinned", "-");
        d.settings.set("bar.running", "false");
        d.add_window("T", "terminal", 300, 200, true, 0);
        d.settings.set("bar.layout", "apps,clock");
        assert_eq!(arten(&d), vec![BarKind::Clock]);
        // Ganz leer: das Logo bleibt
        d.settings.set("bar.layout", "");
        assert_eq!(arten(&d), vec![BarKind::Logo]);
    }
}

#[cfg(test)]
mod feder_tests {
    use super::*;

    fn desk() -> (Desktop, u32) {
        let mut d = Desktop::new(1280, 800, "/nicht/da");
        d.settings.set("windows.tiling", "false");
        let a = d.add_window("A", "a", 500, 300, true, 0);
        let mut img = Image::new(500, 300);
        for (i, p) in img.px.iter_mut().enumerate() {
            *p = 0xff00_0000 | (i as u32).wrapping_mul(2654435761) >> 8;
        }
        d.set_content(a, img);
        d.finish_animations();
        (d, a)
    }

    fn win(d: &Desktop, id: u32) -> &Window {
        d.windows.iter().find(|w| w.id == id).unwrap()
    }

    /// An der Titelzeile ziehen: je Schritt 8 ms; danach `pause` ms stillhalten und loslassen
    fn ziehen(d: &mut Desktop, id: u32, t: &mut u64, step: (f32, f32), n: usize, pause: u64) {
        let f = win(d, id).frame;
        let (mut x, mut y) = (f.x as f32 + 200.0, f.y as f32 + 10.0);
        d.activity(*t);
        d.pointer_motion(x, y);
        d.button(0x110, true, *t);
        for _ in 0..n {
            *t += 8;
            (x, y) = (x + step.0, y + step.1);
            d.activity(*t);
            d.pointer_motion(x, y);
        }
        *t += pause;
        d.activity(*t);
        d.button(0x110, false, *t);
    }

    #[test]
    fn losgelassen_gleitet_weiter() {
        let (mut d, a) = desk();
        let mut t = 10_000;
        let f = win(&d, a).frame;
        ziehen(&mut d, a, &mut t, (8.0, 0.0), 10, 0);
        // Im Moment des Loslassens kein Sprung, danach weiter in dieselbe Richtung
        let seen = |d: &Desktop, t| d.visual_frame_of(win(d, a), t);
        assert_eq!(seen(&d, t).x, f.x + 80);
        let v = seen(&d, t + 16).x - seen(&d, t).x;
        assert!((10..=16).contains(&v), "Tempo des Zeigers bleibt: {v}");
        assert!(win(&d, a).frame.x > f.x + 120 && win(&d, a).frame.y == f.y);
        assert_eq!(seen(&d, t + 3000), win(&d, a).frame);
        // Mitten im Gleiten gefangen: bleibt, wo es ist
        let at = seen(&d, t + 60);
        d.activity(t + 60);
        d.pointer_motion(at.x as f32 + 200.0, at.y as f32 + 10.0);
        d.button(0x110, true, t + 60);
        assert_eq!((win(&d, a).frame, seen(&d, t + 90)), (at, at));
        d.button(0x110, false, t + 400);
        // Vor dem Loslassen stillgehalten: kein Schwung
        t += 5000;
        let f = win(&d, a).frame;
        ziehen(&mut d, a, &mut t, (-8.0, 0.0), 10, 100);
        assert_eq!((seen(&d, t).x, win(&d, a).frame.x), (f.x - 80, f.x - 80));
    }

    #[test]
    fn rand_und_ohne_animationen() {
        let (mut d, a) = desk();
        let mut t = 10_000;
        ziehen(&mut d, a, &mut t, (30.0, 22.0), 6, 0);
        let (wa, f) = (d.work_area(), win(&d, a).frame);
        assert!(f.right() <= wa.right() && f.bottom() <= wa.bottom(), "{f:?} in {wa:?}");
        let (mut d, a) = desk();
        d.settings.set("anim.enabled", "false");
        let f = win(&d, a).frame;
        ziehen(&mut d, a, &mut t, (8.0, 0.0), 10, 0);
        assert_eq!(d.visual_frame_of(win(&d, a), t), Rect::new(f.x + 80, f.y, f.w, f.h));
        assert!(!win(&d, a).gliding(t));
    }

    #[test]
    fn umkehren_ohne_sprung() {
        let (mut d, a) = desk();
        let t = 10_000;
        d.activity(t);
        let nah = |a: Rect, b: Rect, m: i32| (a.x - b.x).abs() <= m && (a.y - b.y).abs() <= m && (a.w - b.w).abs() <= m && (a.h - b.h).abs() <= m;
        d.set_tile(a, Tile::Max);
        let seen = d.visual_frame_of(win(&d, a), t + 80);
        d.activity(t + 80);
        d.set_tile(a, Tile::Free);
        assert!(nah(d.visual_frame_of(win(&d, a), t + 80), seen, 1));
        // Arbeitsfläche: zurück von derselben Stelle
        d.activity(t + 2000);
        d.switch_ws(1);
        let v = d.ws_anim.value(t + 2090);
        d.activity(t + 2090);
        d.switch_ws(0);
        assert!((d.ws_anim.value(t + 2090) - (1.0 - v)).abs() < 1e-3);
        // Verkleinern und sofort zurück: fliegt von dort zurück, wo es gerade ist
        d.minimize(a, t + 5000);
        let o = win(&d, a).open.value(t + 5070);
        d.restore(a, t + 5070);
        assert!((win(&d, a).open.value(t + 5070) - o).abs() < 1e-3 && win(&d, a).flying(t + 5070));
    }

    /// Glas über einem anderen Fenster geht ohne Kante in das Glas über dem Hintergrundbild über,
    /// auch nachdem zwischen Hell und Dunkel gewechselt wurde
    #[test]
    fn keine_umrandung_hinter_glas() {
        for (first, then) in [("light", "light"), ("dark", "light"), ("light", "dark")] {
            for blur in ["20", "41", "60"] {
                let mut d = Desktop::new(1280, 800, "/gibt/es/nicht");
                let look = |d: &mut Desktop, scheme: &str| {
                    d.settings.set("appearance.scheme", scheme);
                    d.settings.set("glass.blur", blur);
                    d.settings.set("glass.windows", "true");
                    d.settings.set("windows.shadows", "true");
                    d.pal = Palette::from_settings(&d.settings);
                };
                look(&mut d, first);
                // Ruhiger Hintergrund: Dann ist jeder Sprung im Glas ein Fehler
                d.wallpaper = Image { w: 1280, h: 800, px: vec![0xff50_3040; 1280 * 800] };
                let a = d.add_window("A", "a", 400, 300, true, 0);
                d.set_content(a, Image::new(400, 300));
                let b = d.add_window("B", "b", 700, 500, true, 0);
                d.set_content(b, Image::new(700, 500));
                for (id, x, y) in [(a, 100, 100), (b, 300, 200)] {
                    let w = d.windows.iter_mut().find(|w| w.id == id).unwrap();
                    (w.frame.x, w.frame.y) = (x, y);
                }
                d.finish_animations();
                let mut f = Image::new(1280, 800);
                d.render(&mut f.canvas(), Rect::new(0, 0, 1280, 800), 10_000);
                look(&mut d, then);
                d.render(&mut f.canvas(), Rect::new(0, 0, 1280, 800), 10_000);
                // Mitten durch das vordere Fenster, rechts am hinteren vorbei
                let row: Vec<u32> = (480..960).map(|x| f.px[300 * 1280 + x]).collect();
                let jump = row.windows(2).map(|p| (0..24).step_by(8).map(|s| (p[0] >> s & 255).abs_diff(p[1] >> s & 255)).max().unwrap()).enumerate().max_by_key(|j| j.1).unwrap();
                println!("MESS {first}->{then} {blur}: größter Sprung {} bei x={}", jump.1, jump.0 + 480);
                assert!(jump.1 <= 3, "{first} → {then}, Unschärfe {blur}: Kante {} bei x={}", jump.1, jump.0 + 480);
            }
        }
    }

    /// Jedes Teilbild muss so aussehen, als wäre alles neu gezeichnet worden
    #[test]
    fn keine_reste() {
        let (mut d, a) = desk();
        d.preview_control();
        let b = d.add_window("B", "b", 420, 260, true, 0);
        d.set_content(b, Image::new(420, 260));
        d.finish_animations();
        let mut t = 10_000u64;
        let mut f = Image::new(1280, 800);
        d.activity(t);
        d.damage_all();
        let dmg = d.take_damage();
        d.render(&mut f.canvas(), dmg, t);
        let mut run = |d: &mut Desktop, t: &mut u64, what: &str, n: usize| {
            for i in 0..n {
                *t += 11;
                d.animating(*t);
                let dmg = d.take_damage();
                if dmg.is_empty() {
                    assert!(i > 0, "{what}: nichts bewegt");
                    return;
                }
                d.render(&mut f.canvas(), dmg, *t);
                let mut g = Image::new(1280, 800);
                d.render(&mut g.canvas(), Rect::new(0, 0, 1280, 800), *t);
                let bad = f.px.iter().zip(&g.px).position(|(a, b)| (0..24).step_by(8).any(|s| (a >> s & 255).abs_diff(b >> s & 255) > 6));
                if let Some(k) = bad {
                    panic!("{what}, Bild {i}: Rest bei {},{} ({:08x} statt {:08x}), neu gezeichnet {dmg:?}", k % 1280, k / 1280, f.px[k], g.px[k]);
                }
            }
        };
        ziehen(&mut d, b, &mut t, (14.0, 6.0), 8, 0);
        run(&mut d, &mut t, "gleiten", 300);
        ziehen(&mut d, b, &mut t, (-40.0, -20.0), 8, 0);
        run(&mut d, &mut t, "Wurf an den Rand", 300);
        d.activity(t);
        d.set_tile(b, Tile::Left);
        run(&mut d, &mut t, "andocken", 6);
        d.activity(t);
        d.set_tile(b, Tile::Free);
        run(&mut d, &mut t, "lösen", 300);
        d.minimize(a, t);
        run(&mut d, &mut t, "verkleinern", 8);
        d.restore(a, t);
        run(&mut d, &mut t, "zurückholen", 300);
        d.open_quick(QuickKind::Control, t);
        run(&mut d, &mut t, "Kontrollzentrum auf", 9);
        d.close_overlay(t);
        run(&mut d, &mut t, "Kontrollzentrum zu", 5);
        d.open_quick(QuickKind::Control, t);
        run(&mut d, &mut t, "wieder auf", 300);
        d.close_overlay(t);
        run(&mut d, &mut t, "Ende", 300);
        d.remove_window(b, t);
        run(&mut d, &mut t, "schließen", 300);
    }
}
