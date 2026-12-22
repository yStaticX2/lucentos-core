//! WLAN-Verwaltung: suchen, verbinden (offen, WPA2- oder WPA3-Personal), Schlüssel setzen,
//! gespeicherte Netze automatisch wählen. Die Adresse holt danach der DHCP-Client.

use super::nl::{self, Genl, Msg};
use super::sae::Sae;
use super::wpa::{self, Handshake, Rsn, Step};
use crate::iface::{self, Iface};
use std::time::{Duration, Instant};

const STA_FLAG_AUTHORIZED: u32 = 1 << 1;
const KEY_TYPE_GROUP: u32 = 0;
const KEY_TYPE_PAIRWISE: u32 = 1;

#[derive(Clone, Debug, PartialEq)]
pub enum Sec {
    Open,
    Wpa2(Rsn),
    /// WPA3-Personal (SAE, mit PMF)
    Sae(Rsn),
    /// Nicht unterstützt (Begründung für die Anzeige)
    Unsupported(&'static str),
}

#[derive(Clone, Debug)]
pub struct Bss {
    pub bssid: [u8; 6],
    pub freq: u32,
    pub signal: i32,
    pub ssid: Vec<u8>,
    pub sec: Sec,
}

impl Bss {
    /// 5 oder 6 GHz
    fn fast(&self) -> bool {
        self.freq > 4000
    }

    /// Rang bei der Auswahl: 5 und 6 GHz sind viel schneller und stören Bluetooth nicht, ihr
    /// Signal ist aber immer schwächer. Reicht es gut aus, geht es deshalb vor. Ein Zugangspunkt,
    /// mit dem es eben nicht klappte, kommt zuletzt.
    fn rank(&self, weak: bool) -> i32 {
        self.signal + if self.fast() && self.signal >= FAST_MIN { 50 } else { 0 } - if weak { 200 } else { 0 }
    }
}

/// Ab diesem Signal ist 5 GHz (80 MHz breit) schneller als ein volles 2,4-GHz-Band
const FAST_MIN: i32 = -78;

/// Welches Band der Benutzer will
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Band {
    Auto,
    /// Nur 5 und 6 GHz, solange dort etwas zu empfangen ist
    Fast,
    /// Nur 2,4 GHz (reicht weiter)
    Slow,
}

impl Band {
    pub fn parse(s: &str) -> Band {
        match s.trim() {
            "5" => Band::Fast,
            "2" => Band::Slow,
            _ => Band::Auto,
        }
    }
    fn key(self) -> &'static str {
        match self {
            Band::Auto => "auto",
            Band::Fast => "5",
            Band::Slow => "2",
        }
    }
    /// Zugangspunkte, die nur im Notfall drankommen
    fn unwanted(self, b: &Bss) -> bool {
        match self {
            Band::Auto => false,
            Band::Fast => !b.fast(),
            Band::Slow => b.fast(),
        }
    }
}

/// Netzname ohne Zusatz für das Band: „Heim-5G“, „Heim 5GHz“ und „Heim_2.4GHz“ gehören zu „Heim“
fn family(ssid: &[u8]) -> String {
    let mut s = String::from_utf8_lossy(ssid).to_lowercase();
    for end in ["5ghz", "5 ghz", "5g", "2.4ghz", "2,4ghz", "2.4 ghz", "2.4g", "24ghz", "24g"] {
        if let Some(r) = s.strip_suffix(end) {
            // „Netz15G“ meint kein Band
            if !r.ends_with(|c: char| c.is_ascii_digit()) {
                s = r.to_string();
                break;
            }
        }
    }
    s.trim_end_matches([' ', '-', '_', '.', '(', '[']).to_string()
}

/// Dasselbe Netz auf dem schnellen Band, auch wenn es dort einen Zusatz im Namen trägt
fn better_band(cur: &Bss, scan: &[Bss], weak: &[[u8; 6]], min: i32) -> Option<Bss> {
    if cur.fast() {
        return None;
    }
    let kind = |s: &Sec| match s {
        Sec::Open => 0,
        Sec::Wpa2(_) => 1,
        Sec::Sae(_) => 2,
        Sec::Unsupported(_) => 3,
    };
    // Nie zu einem schlechter geschützten Netz; ein offenes nur bei genau gleichem Namen
    let safe = |b: &Bss| kind(&b.sec) != 3 && kind(&b.sec) >= kind(&cur.sec) && (cur.sec != Sec::Open || b.sec == Sec::Open);
    let same = |b: &Bss| b.ssid == cur.ssid || cur.sec != Sec::Open && !cur.ssid.is_empty() && family(&b.ssid) == family(&cur.ssid);
    scan.iter().filter(|b| b.fast() && b.signal >= min && same(b) && safe(b) && !weak.contains(&b.bssid)).max_by_key(|b| (b.ssid == cur.ssid, b.signal)).cloned()
}

/// Eine Verbindung, die eben noch stand: das Passwort stimmt also
struct Held {
    ssid: Vec<u8>,
    bssid: [u8; 6],
    until: Instant,
}

/// Was ein Fehlversuch nach sich zieht: ob das ganze Netz kurz gesperrt wird, und wie viele
/// Sekunden der Zugangspunkt gemieden wird. Stand das Netz eben noch, ist nur dieser eine
/// Zugangspunkt weg (Router startet neu, Kanalwechsel): gleich den anderen nehmen, und den
/// bisherigen so kurz meiden, dass ihn die zweite Suche nach dem schnellen Band wieder findet.
fn setback(held: Option<&Held>, ssid: &[u8], bssid: [u8; 6], now: Instant) -> (bool, u64) {
    match held.filter(|h| h.until > now && h.ssid == ssid) {
        Some(h) => (false, if h.bssid == bssid { 90 } else { 600 }),
        None => (true, 600),
    }
}

#[derive(Clone)]
pub struct Saved {
    pub ssid: Vec<u8>,
    /// None = offenes Netz
    pub psk: Option<[u8; 32]>,
    /// Passwort im Klartext – WPA3 (SAE) rechnet damit statt mit dem PSK
    pub pass: Option<String>,
}

enum State {
    Idle,
    Connecting { bss: Bss, since: Instant },
    /// WPA3: SAE-Austausch (Commit/Confirm) per Authentifizierungsrahmen
    Auth { bss: Bss, sae: Box<Sae>, since: Instant },
    Handshake { bss: Bss, hs: Box<Handshake>, since: Instant },
    Connected { bss: Bss, hs: Option<Box<Handshake>> },
}

pub struct Wifi {
    pub ifc: Iface,
    nl: Genl,
    ev: Genl,
    eapol: Option<i32>,
    state: State,
    pub scan: Vec<Bss>,
    scanning: bool,
    next_scan: Option<Instant>,
    pub saved: Vec<Saved>,
    /// Netz, mit dem gerade verbunden werden soll (noch nicht gespeichert)
    pending: Option<Saved>,
    pub error: Option<String>,
    conf: String,
    /// Gerade fehlgeschlagene Netze nicht sofort wieder versuchen
    blocked: Vec<(Vec<u8>, Instant)>,
    /// Zuletzt versuchter Zugangspunkt, und solche, mit denen es vor Kurzem nicht klappte
    last: [u8; 6],
    weak: Vec<([u8; 6], Instant)>,
    /// Abbrüche einer stehenden Verbindung: Zeitpunkte und Anzahl seit dem Start
    drops: Vec<Instant>,
    dropped: u32,
    /// Gilt für genau einen Fehlversuch, sonst ginge es ohne Pause immer weiter
    held: Option<Held>,
    /// Auf 2,4 GHz gelandet: wann (und wie oft noch) nach dem schnellen Band gesehen wird
    better: Vec<Instant>,
    looked: bool,
    band: Band,
    /// Umzug auf das schnelle Band: wohin, und warum er zuletzt nicht klappte
    moving: Option<[u8; 6]>,
    move_error: Option<String>,
    /// Netz mit Zusatz im Namen: Zugang vom Hauptnetz geliehen, gemerkt erst nach Erfolg
    guess: Option<Saved>,
    /// Geliehener Zugang passte nicht: in dieser Sitzung nicht noch einmal
    strangers: Vec<Vec<u8>>,
    /// Wie oft der Umzug hintereinander nicht klappte
    moves: usize,
    /// Vor dem ersten Verbinden auf 2,4 GHz schon ein zweites Mal gesucht
    second_look: bool,
    /// Zuletzt protokollierter Grund für 2,4 GHz
    told: Option<String>,
    /// Funkland laut Kernel („00“ = Weltregeln, viele 5-GHz-Kanäle stumm)
    land: String,
}

/// Wartezeiten bis zur Suche nach dem schnellen Band. Nur wenige: jede Suche stört kurz.
const BETTER: [u64; 3] = [12, 120, 660];
/// Danach nur noch jede halbe Stunde
const BETTER_LATER: u64 = 1800;

/// Umzug auf das schnelle Band gescheitert: so viele Sekunden Pause bis zum nächsten Versuch.
/// Oft ist nur der erste Versuch zu früh (Router oder Karte noch nicht so weit), deshalb folgen
/// zwei weitere schon bei den nächsten Suchen aus `BETTER`. Danach ist Ruhe: Jeder Versuch
/// unterbricht das Netz, und wer dreimal abgewiesen wurde, wird es meist auch beim vierten Mal.
fn move_wait(fails: usize) -> u64 {
    [10, 100, 4 * 3600][fails.clamp(1, 3) - 1]
}

/// Warum der Schlüsselaustausch scheiterte. `proven`: Die Probe des Passworts war schon hinaus.
fn refused(proven: bool, fast: bool, other: bool) -> String {
    match (proven, fast && other) {
        (true, true) => "Der Router lehnt das Passwort auf 5 GHz ab. Vielleicht hat 5 GHz in den Router-Einstellungen ein anderes".into(),
        (true, false) => "Passwort falsch".into(),
        _ => "Der Zugangspunkt antwortet nicht auf die Anmeldung".into(),
    }
}

fn log(m: &str) {
    println!("lucent-net: {m}");
}

pub fn ssid_text(s: &[u8]) -> String {
    String::from_utf8_lossy(s).replace(['\n', '\r', '\t'], " ")
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

impl Wifi {
    pub fn new(ifc: Iface, conf: String) -> Result<Wifi, String> {
        let nl = Genl::open("nl80211")?;
        let ev = Genl::open("nl80211")?;
        ev.join("scan");
        ev.join("mlme");
        let fl = lsys::fcntl(ev.fd, 3, 0).unwrap_or(0);
        let _ = lsys::fcntl(ev.fd, 4, fl | 0o4000);
        let mut w = Wifi {
            ifc,
            nl,
            ev,
            eapol: None,
            state: State::Idle,
            scan: Vec::new(),
            scanning: false,
            next_scan: Some(Instant::now()),
            saved: Vec::new(),
            pending: None,
            error: None,
            conf,
            blocked: Vec::new(),
            last: [0; 6],
            weak: Vec::new(),
            drops: Vec::new(),
            held: None,
            dropped: 0,
            better: Vec::new(),
            looked: false,
            band: Band::Auto,
            moving: None,
            move_error: None,
            guess: None,
            strangers: Vec::new(),
            moves: 0,
            second_look: false,
            told: None,
            land: String::new(),
        };
        w.band = Band::parse(&std::fs::read_to_string(w.band_file()).unwrap_or_default());
        w.load();
        w.set_country();
        iface::set_up(&w.ifc.name);
        // Eine noch bestehende Verbindung (z. B. vom vorigen Start des Dienstes) lösen:
        // ohne Schlüssel und Handshake-Zustand wäre sie ohnehin nutzlos.
        let mut m = Msg::genl(w.nl.family, nl::CMD_DISCONNECT, nl::NLM_F_REQUEST);
        m.u32(nl::ATTR_IFINDEX, w.ifc.index as u32);
        m.u16(nl::ATTR_REASON_CODE, 3);
        if w.nl.request(&m).is_ok() {
            log(&format!("{}: alte Verbindung getrennt", w.ifc.name));
            w.wait_disconnect();
        }
        Ok(w)
    }

    fn band_file(&self) -> String {
        format!("{}.band", self.conf)
    }

    /// Bevorzugtes Band ändern (aus den Einstellungen) und gleich danach richten
    pub fn set_band(&mut self, b: Band) {
        self.band = b;
        if let Err(e) = std::fs::write(self.band_file(), b.key()) {
            log(&format!("{}: Band merken: {e}", self.ifc.name));
        }
        self.weak.clear();
        self.move_error = None;
        self.moves = 0;
        if let State::Connected { bss, .. } = &self.state {
            if b == Band::Slow && bss.fast() {
                self.hold();
                self.disconnect();
                self.next_scan = Some(Instant::now());
                return;
            }
        }
        self.request_scan();
    }

    /// Warum es gerade 2,4 GHz ist – für die Einstellungen
    fn band_hint(&self, cur: &Bss) -> Option<String> {
        if cur.fast() || self.band == Band::Slow {
            return None;
        }
        let fast = || self.scan.iter().filter(|b| b.fast());
        // Sicherheit hier nicht prüfen: genau die kann der Grund sein
        let own = fast().filter(|b| b.ssid == cur.ssid || family(&b.ssid) == family(&cur.ssid)).max_by_key(|b| b.signal);
        Some(match own {
            _ if self.moving.is_some() => "Wechsel auf 5 GHz läuft".into(),
            None if self.land == "00" => "VitreOS konnte die Funkregeln für Deutschland nicht laden. Deshalb bleiben viele 5-GHz-Kanäle stumm".into(),
            None if fast().next().is_none() => "Die Karte empfängt gar kein 5 GHz. Sitzen beide Antennen fest am PC?".into(),
            None => format!("Dein Router sendet „{}“ hier nicht auf 5 GHz. {} andere Netze mit 5 GHz sind da", ssid_text(&cur.ssid), fast().count()),
            Some(b) => {
                let at = format!("5 GHz ist da ({} dBm)", b.signal).replace('-', "−");
                match (&b.sec, &self.move_error) {
                    (Sec::Unsupported(_), _) => format!("{at}, aber mit einer Verschlüsselung, die VitreOS nicht kann"),
                    (_, Some(e)) => format!("{at}, der Wechsel klappte aber nicht: {e}"),
                    _ if b.signal < self.move_min() => format!("{at}, aber zu schwach"),
                    _ => format!("{at}, Wechsel folgt"),
                }
            }
        })
    }

    fn move_min(&self) -> i32 {
        // Etwas strenger als bei der ersten Wahl, damit es nicht hin und her geht
        if self.band == Band::Fast { -88 } else { FAST_MIN + 3 }
    }

    /// Ohne Land gelten die Weltregeln: weniger Sendeleistung und nur passives Suchen auf 5 GHz.
    /// Das Land gehört zur eingestellten Zeitzone (das Image ist fest auf Berlin gestellt).
    fn set_country(&mut self) {
        let mut m = Msg::genl(self.nl.family, nl::CMD_REQ_SET_REG, nl::NLM_F_REQUEST);
        m.put(nl::ATTR_REG_ALPHA2, b"DE\0");
        if let Err(e) = self.nl.request(&m) {
            log(&format!("{}: Land setzen: {e}", self.ifc.name));
        }
    }

    // ------------------------------------------------------------- gespeicherte Netze

    fn load(&mut self) {
        let t = std::fs::read_to_string(&self.conf).unwrap_or_default();
        self.saved = t
            .lines()
            .filter_map(|l| {
                let mut it = l.split_whitespace();
                let ssid = unhex(it.next()?)?;
                let p = it.next()?;
                let psk = if p == "-" { None } else { Some(unhex(p)?.try_into().ok()?) };
                let pass = it.next().and_then(unhex).and_then(|b| String::from_utf8(b).ok());
                Some(Saved { ssid, psk, pass })
            })
            .collect();
    }

    fn store(&self) {
        let t: String = self
            .saved
            .iter()
            .map(|s| {
                let pass = s.pass.as_ref().map(|p| format!(" {}", hex(p.as_bytes()))).unwrap_or_default();
                format!("{} {}{pass}\n", hex(&s.ssid), s.psk.map(|p| hex(&p)).unwrap_or_else(|| "-".into()))
            })
            .collect();
        let tmp = format!("{}.neu", self.conf);
        if let Some(dir) = std::path::Path::new(&self.conf).parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // Nur root darf lesen (die Schlüssel sind gleichwertig zum Passwort)
        if let Ok(f) = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&tmp) {
            use std::io::Write;
            use std::os::unix::fs::PermissionsExt;
            let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
            let mut f = f;
            if f.write_all(t.as_bytes()).is_ok() {
                let _ = std::fs::rename(&tmp, &self.conf);
            }
        }
    }

    pub fn forget(&mut self, ssid: &[u8]) {
        self.saved.retain(|s| s.ssid != ssid);
        self.store();
        if self.current_ssid().as_deref() == Some(ssid) {
            self.disconnect();
        }
    }

    // ------------------------------------------------------------- Zustand

    /// Verbunden und Schlüssel gesetzt: DHCP darf starten
    pub fn ready(&self) -> bool {
        matches!(self.state, State::Connected { .. })
    }

    pub fn current_ssid(&self) -> Option<Vec<u8>> {
        match &self.state {
            State::Connecting { bss, .. } | State::Auth { bss, .. } | State::Handshake { bss, .. } | State::Connected { bss, .. } => Some(bss.ssid.clone()),
            State::Idle => None,
        }
    }

    pub fn status(&self) -> String {
        let mut s = String::new();
        let (state, bss) = match &self.state {
            State::Idle => ("disconnected", None),
            State::Connecting { bss, .. } | State::Auth { bss, .. } | State::Handshake { bss, .. } => ("connecting", Some(bss)),
            State::Connected { bss, .. } => ("connected", Some(bss)),
        };
        s.push_str(&format!("state={state}\niface={}\n", self.ifc.name));
        if let Some(b) = bss {
            let sig = self.scan.iter().find(|x| x.bssid == b.bssid).map(|x| x.signal).unwrap_or(b.signal);
            s.push_str(&format!("ssid={}\nsignal={sig}\nfreq={}\n", ssid_text(&b.ssid), b.freq));
            if let Some(h) = self.band_hint(b).filter(|_| state == "connected") {
                s.push_str(&format!("hint={h}\n"));
            }
        }
        s.push_str(&format!("band={}\n", self.band.key()));
        s.push_str(&format!("drops={}\n", self.dropped));
        if let Some(e) = &self.error {
            s.push_str(&format!("error={e}\n"));
        }
        if self.scanning {
            s.push_str("scanning=1\n");
        }
        // Netzliste: je SSID das stärkste Signal
        let mut seen: Vec<&Bss> = Vec::new();
        let mut list: Vec<&Bss> = self.scan.iter().filter(|b| !b.ssid.is_empty() && b.ssid.iter().any(|&c| c != 0)).collect();
        list.sort_by(|a, b| b.signal.cmp(&a.signal));
        for b in list {
            if seen.iter().any(|x| x.ssid == b.ssid) {
                continue;
            }
            seen.push(b);
            let sec = match &b.sec {
                Sec::Open => "offen",
                Sec::Wpa2(_) => "wpa2",
                Sec::Sae(_) => "wpa3",
                Sec::Unsupported(r) => r,
            };
            let saved = self.saved.iter().any(|x| x.ssid == b.ssid) as u8;
            s.push_str(&format!("net={}\t{sec}\t{saved}\t{}\n", b.signal, ssid_text(&b.ssid)));
            // Bänder dieses Netzes mit dem jeweils besten Signal
            let best = |f: &dyn Fn(u32) -> bool| self.scan.iter().filter(|x| x.ssid == b.ssid && f(x.freq)).map(|x| x.signal).max();
            let bands: Vec<String> = [("2,4 GHz", best(&|f| f <= 4000)), ("5 GHz", best(&|f| (4001..=5924).contains(&f))), ("6 GHz", best(&|f| f > 5924))].iter().filter_map(|(n, s)| s.map(|s| format!("{n} {s} dBm"))).collect();
            s.push_str(&format!("bands={}\t{}\n", bands.join(" · "), ssid_text(&b.ssid)));
        }
        s
    }

    /// So lange darf ein Verbindungsversuch dauern. Beim Umzug steht solange das Netz: kürzer
    fn limit(&self) -> Duration {
        Duration::from_secs(if self.moving.is_some() { 8 } else { 15 })
    }

    /// Nächster Zeitpunkt, zu dem `tick` etwas zu tun hat
    pub fn deadline(&self) -> Option<Instant> {
        let t = match &self.state {
            State::Connecting { since, .. } | State::Auth { since, .. } | State::Handshake { since, .. } => Some(*since + self.limit()),
            _ => None,
        };
        [t, self.next_scan, self.better.first().copied()].into_iter().flatten().min()
    }

    pub fn fds(&self) -> Vec<i32> {
        let mut v = vec![self.ev.fd];
        if let Some(e) = self.eapol {
            v.push(e);
        }
        v
    }

    // ------------------------------------------------------------- Suchen

    pub fn request_scan(&mut self) {
        if self.scanning {
            return;
        }
        let mut m = Msg::genl(self.nl.family, nl::CMD_TRIGGER_SCAN, nl::NLM_F_REQUEST);
        m.u32(nl::ATTR_IFINDEX, self.ifc.index as u32);
        m.begin(nl::ATTR_SCAN_SSIDS).put(1, b"").end();
        match self.nl.request(&m) {
            Ok(_) => self.scanning = true,
            Err(e) => {
                log(&format!("{}: Suche: {e}", self.ifc.name));
                self.next_scan = Some(Instant::now() + Duration::from_secs(5));
            }
        }
    }

    fn fetch_scan(&mut self) {
        let mut m = Msg::genl(self.nl.family, nl::CMD_GET_SCAN, nl::NLM_F_REQUEST | nl::NLM_F_DUMP);
        m.u32(nl::ATTR_IFINDEX, self.ifc.index as u32);
        let Ok(replies) = self.nl.request(&m) else { return };
        let mut out = Vec::new();
        for r in replies {
            let a = r.attrs();
            let Some(bss) = nl::get(&a, nl::ATTR_BSS) else { continue };
            let b = nl::attrs(bss);
            let Some(bssid) = nl::get(&b, nl::BSS_BSSID).and_then(|x| <[u8; 6]>::try_from(x).ok()) else { continue };
            let freq = nl::get_u32(&b, nl::BSS_FREQUENCY).unwrap_or(0);
            let signal = nl::get_u32(&b, nl::BSS_SIGNAL_MBM).map(|v| v as i32 / 100).unwrap_or(-90);
            let cap = nl::get_u16(&b, nl::BSS_CAPABILITY).unwrap_or(0);
            let ies = nl::get(&b, nl::BSS_IES).or(nl::get(&b, nl::BSS_BEACON_IES)).unwrap_or(&[]);
            let mut ssid = Vec::new();
            let mut rsn = None;
            let mut wpa1 = false;
            for (id, d) in wpa::ies(ies) {
                match id {
                    0 => ssid = d.to_vec(),
                    48 => rsn = Rsn::parse(d),
                    221 if d.len() >= 4 && d[..4] == [0x00, 0x50, 0xf2, 0x01] => wpa1 = true,
                    _ => {}
                }
            }
            let sec = match rsn {
                Some(r) if r.supported() => Sec::Wpa2(r),
                Some(r) if r.sae_supported() => Sec::Sae(r),
                Some(r) if r.is_sae_only() => Sec::Unsupported("nicht unterstützt"),
                Some(_) => Sec::Unsupported("nicht unterstützt"),
                None if wpa1 || cap & 0x10 != 0 => Sec::Unsupported("veraltet"),
                None => Sec::Open,
            };
            out.push(Bss { bssid, freq, signal, ssid, sec });
        }
        self.scan = out;
        self.land = self.read_land();
    }

    fn read_land(&mut self) -> String {
        let r = self.nl.request(&Msg::genl(self.nl.family, nl::CMD_GET_REG, nl::NLM_F_REQUEST)).ok();
        r.and_then(|r| nl::get(&r.first()?.attrs(), nl::ATTR_REG_ALPHA2).map(|c| String::from_utf8_lossy(c).trim_end_matches('\0').to_string())).unwrap_or_default()
    }

    // ------------------------------------------------------------- Verbinden

    /// Verbindung auf Wunsch (aus den Einstellungen). Passwort leer = offenes Netz.
    pub fn connect_to(&mut self, ssid: &[u8], pass: &str) -> Result<(), String> {
        let psk = if pass.is_empty() {
            self.saved.iter().find(|s| s.ssid == ssid).and_then(|s| s.psk)
        } else if pass.len() == 64 && pass.chars().all(|c| c.is_ascii_hexdigit()) {
            Some(unhex(pass).unwrap().try_into().unwrap())
        } else if (8..=63).contains(&pass.len()) {
            Some(lucent_crypto::sha1::wpa_psk(pass, ssid))
        } else {
            return Err("Das Passwort muss 8 bis 63 Zeichen lang sein".into());
        };
        self.blocked.retain(|b| b.0 != ssid);
        let pass = if pass.is_empty() {
            self.saved.iter().find(|s| s.ssid == ssid).and_then(|s| s.pass.clone())
        } else if pass.len() == 64 && pass.chars().all(|c| c.is_ascii_hexdigit()) {
            None
        } else {
            Some(pass.to_string())
        };
        self.pending = Some(Saved { ssid: ssid.to_vec(), psk, pass });
        self.error = None;
        if !matches!(self.state, State::Idle) {
            self.disconnect();
        }
        self.try_connect();
        if matches!(self.state, State::Idle) && self.pending.is_some() {
            // Netz noch nicht in der Liste: erst suchen
            self.request_scan();
        }
        Ok(())
    }

    /// Bestes bekanntes Netz in Reichweite wählen
    fn try_connect(&mut self) {
        if !matches!(self.state, State::Idle) {
            return;
        }
        let now = Instant::now();
        self.blocked.retain(|b| b.1 > now);
        let mut cands: Vec<(&Bss, Saved)> = Vec::new();
        for b in &self.scan {
            let want = self.pending.clone().filter(|p| p.ssid == b.ssid).or_else(|| self.saved.iter().find(|s| s.ssid == b.ssid).cloned());
            let Some(want) = want else { continue };
            if self.blocked.iter().any(|x| x.0 == b.ssid) && self.pending.as_ref().is_none_or(|p| p.ssid != b.ssid) {
                continue;
            }
            let ok = matches!((&b.sec, want.psk), (Sec::Open, None) | (Sec::Wpa2(_), Some(_))) || matches!(&b.sec, Sec::Sae(_)) && want.pass.is_some();
            if ok {
                cands.push((b, want));
            } else if self.pending.as_ref().is_some_and(|p| p.ssid == b.ssid) {
                self.error = Some(match &b.sec {
                    Sec::Sae(_) => "Für dieses WPA3-Netz bitte das Passwort eingeben".into(),
                    Sec::Unsupported(_) => "Diese Verschlüsselung wird nicht unterstützt".into(),
                    Sec::Wpa2(_) => "Für dieses Netz ist ein Passwort nötig".into(),
                    Sec::Open => "Dieses Netz ist offen – ohne Passwort verbinden".into(),
                });
                self.pending = None;
            }
        }
        // Gewünschtes Netz zuerst, sonst das beste
        self.weak.retain(|w| w.1 > now);
        cands.sort_by_key(|(b, w)| {
            // Klappte es dort zuletzt nicht, zählt der Bandwunsch nicht: lieber 2,4 GHz als gar nichts
            let weak = self.weak.iter().any(|x| x.0 == b.bssid);
            (self.pending.as_ref().is_none_or(|p| p.ssid != w.ssid), weak || self.band.unwanted(b), -b.rank(weak))
        });
        if let Some((b, w)) = cands.first().map(|(b, w)| ((*b).clone(), w.clone())) {
            // Beim Start gilt das Funkland oft erst nach der ersten Suche, 5 GHz fehlt darin noch.
            // Einmal nachsehen kostet ein paar Sekunden und erspart den Umzug.
            if !b.fast() && self.pending.is_none() && self.band != Band::Slow && !std::mem::replace(&mut self.second_look, true) {
                log(&format!("{}: bisher nur 2,4 GHz gefunden, suche noch einmal", self.ifc.name));
                self.request_scan();
                return;
            }
            self.connect(b, w);
        }
    }

    fn connect(&mut self, bss: Bss, want: Saved) {
        self.last = bss.bssid;
        log(&format!("{}: verbinde mit „{}“ ({} MHz, {} dBm)", self.ifc.name, ssid_text(&bss.ssid), bss.freq, bss.signal));
        if let (Sec::Sae(_), Some(pass)) = (&bss.sec, want.pass.as_ref()) {
            return self.sae_start(bss, pass.clone());
        }
        let psk = want.psk;
        let mut m = Msg::genl(self.nl.family, nl::CMD_CONNECT, nl::NLM_F_REQUEST);
        m.u32(nl::ATTR_IFINDEX, self.ifc.index as u32);
        m.put(nl::ATTR_SSID, &bss.ssid);
        m.put(nl::ATTR_MAC, &bss.bssid);
        m.u32(nl::ATTR_WIPHY_FREQ, bss.freq);
        m.u32(nl::ATTR_AUTH_TYPE, 0);
        let mut hs = None;
        if let (Sec::Wpa2(rsn), Some(pmk)) = (&bss.sec, psk) {
            let group = if rsn.group == wpa::CIPHER_TKIP { wpa::CIPHER_TKIP } else { wpa::CIPHER_CCMP };
            let ie = Rsn::ours(group);
            m.flag(nl::ATTR_PRIVACY);
            m.u32(nl::ATTR_WPA_VERSIONS, 2);
            m.put(nl::ATTR_CIPHER_SUITES_PAIRWISE, &wpa::CIPHER_CCMP.to_ne_bytes());
            m.u32(nl::ATTR_CIPHER_SUITE_GROUP, group);
            m.put(nl::ATTR_AKM_SUITES, &wpa::AKM_PSK.to_ne_bytes());
            m.put(nl::ATTR_IE, &ie);
            m.flag(nl::ATTR_CONTROL_PORT);
            let mut snonce = [0u8; 32];
            lucent_crypto::random(&mut snonce);
            hs = Some(Box::new(Handshake::new(pmk, bss.bssid, self.ifc.mac, ie, snonce)));
            if !self.open_eapol() {
                return;
            }
        }
        let since = Instant::now();
        match self.nl.request(&m) {
            Ok(_) => {
                self.state = match hs {
                    Some(hs) => State::Handshake { bss, hs, since },
                    None => State::Connecting { bss, since },
                };
            }
            Err(e) if e.contains("in progress") || e.contains("busy") => {
                // Kernel noch mit der vorigen Verbindung beschäftigt: gleich noch einmal
                log(&format!("{}: Verbinden: {e} – neuer Versuch", self.ifc.name));
                self.to_idle();
                self.next_scan = Some(Instant::now() + Duration::from_secs(2));
            }
            Err(e) => {
                log(&format!("{}: Verbinden: {e}", self.ifc.name));
                self.error = Some(format!("Verbinden fehlgeschlagen ({e})"));
                self.fail(&bss.ssid);
            }
        }
    }

    // ------------------------------------------------------------- WPA3 (SAE)

    fn open_eapol(&mut self) -> bool {
        if self.eapol.is_none() {
            match iface::eapol_socket(self.ifc.index) {
                Ok(fd) => self.eapol = Some(fd),
                Err(e) => {
                    self.error = Some(format!("EAPOL-Socket: {e}"));
                    return false;
                }
            }
        }
        true
    }

    /// Authentifizierungsrahmen (SAE) über den Kernel senden: Sequenz, Status 0, Inhalt
    fn sae_send(&mut self, bss: &Bss, seq: u16, body: &[u8]) -> Result<(), String> {
        let mut m = Msg::genl(self.nl.family, nl::CMD_AUTHENTICATE, nl::NLM_F_REQUEST);
        m.u32(nl::ATTR_IFINDEX, self.ifc.index as u32);
        m.put(nl::ATTR_MAC, &bss.bssid);
        m.put(nl::ATTR_SSID, &bss.ssid);
        m.u32(nl::ATTR_WIPHY_FREQ, bss.freq);
        m.u32(nl::ATTR_AUTH_TYPE, 4); // SAE
        let mut d = seq.to_le_bytes().to_vec();
        d.extend_from_slice(&[0, 0]);
        d.extend_from_slice(body);
        m.put(nl::ATTR_AUTH_DATA, &d);
        self.nl.request(&m).map(|_| ())
    }

    fn sae_start(&mut self, bss: Bss, pass: String) {
        let Some(sae) = Sae::new(pass.as_bytes(), self.ifc.mac, bss.bssid) else {
            self.error = Some("WPA3: Passwort-Element nicht gefunden".into());
            return self.fail(&bss.ssid);
        };
        match self.sae_send(&bss, 1, &sae.commit()) {
            Ok(()) => self.state = State::Auth { bss, sae: Box::new(sae), since: Instant::now() },
            Err(e) if e.contains("in progress") || e.contains("busy") => {
                log(&format!("{}: Anmelden: {e} – neuer Versuch", self.ifc.name));
                self.to_idle();
                self.next_scan = Some(Instant::now() + Duration::from_secs(2));
            }
            Err(e) => {
                log(&format!("{}: SAE-Commit: {e}", self.ifc.name));
                self.error = Some(format!("Anmelden fehlgeschlagen ({e})"));
                self.fail(&bss.ssid);
            }
        }
    }

    /// Authentifizierungsrahmen vom Zugangspunkt
    fn sae_frame(&mut self, f: &[u8]) {
        let State::Auth { bss, sae, .. } = &mut self.state else { return };
        if f.len() < 30 || f[10..16] != bss.bssid || u16::from_le_bytes([f[24], f[25]]) != 3 {
            return;
        }
        let (seq, status, body) = (u16::from_le_bytes([f[26], f[27]]), u16::from_le_bytes([f[28], f[29]]), &f[30..]);
        let bss = bss.clone();
        let mut send = None;
        let mut done = false;
        let mut err = None;
        match (seq, status) {
            (1, 0) => match sae.take_commit(body) {
                Ok(()) => send = Some((2, sae.confirm())),
                Err(e) => err = Some(format!("WPA3: {e}")),
            },
            (1, 76) => {
                if sae.set_token(body) {
                    send = Some((1, sae.commit()));
                }
            }
            (2, 0) => {
                if sae.check_confirm(body) {
                    done = true;
                } else {
                    err = Some("Passwort falsch".into());
                }
            }
            // Confirm abgelehnt: das Passwort stimmt nicht
            (2, _) => err = Some("Passwort falsch".into()),
            (_, 77) => err = Some("WPA3: Gruppe vom Zugangspunkt nicht unterstützt".into()),
            (_, st) => err = Some(format!("WPA3-Anmeldung abgelehnt (Status {st})")),
        }
        let pmk = sae.pmk;
        if let Some((seq, b)) = send {
            if let Err(e) = self.sae_send(&bss, seq, &b) {
                err = Some(format!("Anmelden fehlgeschlagen ({e})"));
            }
        }
        if let Some(e) = err {
            log(&format!("{}: {e}", self.ifc.name));
            self.error = Some(e);
            self.disconnect();
            return self.fail(&bss.ssid);
        }
        if done {
            log(&format!("{}: SAE fertig, verbinde", self.ifc.name));
            self.associate(bss, pmk);
        }
    }

    /// Nach SAE: Zuordnung mit RSN-Element (AKM SAE, PMF), dann 4-Wege-Handshake
    fn associate(&mut self, bss: Bss, pmk: [u8; 32]) {
        let Sec::Sae(rsn) = &bss.sec else { return };
        let caps = wpa::CAP_MFPC | (rsn.caps & wpa::CAP_MFPR);
        let ie = Rsn::ours_with(wpa::CIPHER_CCMP, wpa::AKM_SAE, caps);
        if !self.open_eapol() {
            return self.fail(&bss.ssid);
        }
        let mut m = Msg::genl(self.nl.family, nl::CMD_ASSOCIATE, nl::NLM_F_REQUEST);
        m.u32(nl::ATTR_IFINDEX, self.ifc.index as u32);
        m.put(nl::ATTR_MAC, &bss.bssid);
        m.put(nl::ATTR_SSID, &bss.ssid);
        m.u32(nl::ATTR_WIPHY_FREQ, bss.freq);
        m.put(nl::ATTR_IE, &ie);
        m.u32(nl::ATTR_USE_MFP, 1);
        m.flag(nl::ATTR_PRIVACY);
        m.u32(nl::ATTR_WPA_VERSIONS, 2);
        m.put(nl::ATTR_CIPHER_SUITES_PAIRWISE, &wpa::CIPHER_CCMP.to_ne_bytes());
        m.u32(nl::ATTR_CIPHER_SUITE_GROUP, wpa::CIPHER_CCMP);
        m.put(nl::ATTR_AKM_SUITES, &wpa::AKM_SAE.to_ne_bytes());
        m.flag(nl::ATTR_CONTROL_PORT);
        // Der Kernel schließt die Authentifizierung eben erst ab: kurz wiederholen
        let mut res = Err(String::new());
        for _ in 0..5 {
            res = self.nl.request(&m).map(|_| ());
            if res.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        match res {
            Ok(()) => {
                let mut snonce = [0u8; 32];
                lucent_crypto::random(&mut snonce);
                let hs = Box::new(Handshake::new_sae(pmk, bss.bssid, self.ifc.mac, ie, snonce));
                self.state = State::Handshake { bss, hs, since: Instant::now() };
            }
            Err(e) => {
                log(&format!("{}: Zuordnen: {e}", self.ifc.name));
                self.error = Some(format!("Verbinden fehlgeschlagen ({e})"));
                self.disconnect();
                self.fail(&bss.ssid);
            }
        }
    }

    pub fn disconnect(&mut self) {
        if matches!(self.state, State::Idle) {
            return;
        }
        let sae_bss = match &self.state {
            State::Auth { bss, .. } | State::Handshake { bss, .. } | State::Connected { bss, .. } if matches!(bss.sec, Sec::Sae(_)) => Some(bss.bssid),
            _ => None,
        };
        let mut m = Msg::genl(self.nl.family, if sae_bss.is_some() { nl::CMD_DEAUTHENTICATE } else { nl::CMD_DISCONNECT }, nl::NLM_F_REQUEST);
        m.u32(nl::ATTR_IFINDEX, self.ifc.index as u32);
        if let Some(mac) = sae_bss {
            m.put(nl::ATTR_MAC, &mac);
        }
        m.u16(nl::ATTR_REASON_CODE, 3);
        let ok = self.nl.request(&m).is_ok();
        self.to_idle();
        if ok {
            self.wait_disconnect();
        }
    }

    /// Trennen geschieht im Kernel nebenläufig: auf die Bestätigung warten (höchstens 1,5 s),
    /// sonst scheitert ein sofortiges neues Verbinden.
    fn wait_disconnect(&mut self) {
        let until = Instant::now() + Duration::from_millis(1500);
        loop {
            let left = until.saturating_duration_since(Instant::now()).as_millis() as i32;
            if left <= 0 {
                return;
            }
            let mut p = [lsys::PollFd::new(self.ev.fd)];
            let _ = lsys::poll(&mut p, left);
            for ev in self.ev.events() {
                let a = ev.attrs();
                if nl::get_u32(&a, nl::ATTR_IFINDEX) != Some(self.ifc.index as u32) {
                    continue;
                }
                match ev.cmd {
                    nl::CMD_DISCONNECT | nl::CMD_DEAUTHENTICATE => return,
                    nl::CMD_NEW_SCAN_RESULTS => {
                        self.scanning = false;
                        self.fetch_scan();
                    }
                    _ => {}
                }
            }
        }
    }

    /// Manuell getrennt: nicht sofort automatisch neu verbinden
    pub fn disconnect_user(&mut self) {
        if let Some(s) = self.current_ssid() {
            self.blocked.push((s, Instant::now() + Duration::from_secs(600)));
        }
        self.pending = None;
        self.disconnect();
    }

    fn to_idle(&mut self) {
        self.state = State::Idle;
        self.better.clear();
        self.looked = false;
        if let Some(fd) = self.eapol.take() {
            lsys::close(fd);
        }
    }

    /// Den letzten Zugangspunkt eine Weile nur nehmen, wenn es keinen anderen gibt
    fn avoid_last(&mut self, ssid: &[u8]) -> bool {
        let now = Instant::now();
        let (block, secs) = setback(self.held.take().as_ref(), ssid, self.last, now);
        self.weak.push((self.last, now + Duration::from_secs(secs)));
        block
    }

    /// Gibt es für dieses Netz noch einen Zugangspunkt, der uns nicht gerade abgewiesen hat?
    fn other_way(&self, ssid: &[u8]) -> bool {
        let now = Instant::now();
        self.scan.iter().any(|b| b.ssid == ssid && b.bssid != self.last && !self.weak.iter().any(|w| w.0 == b.bssid && w.1 > now))
    }

    /// Grund für einen gescheiterten Schlüsselaustausch, genauer als nur „Passwort falsch“
    fn why_refused(&self) -> String {
        match &self.state {
            State::Handshake { bss, hs, .. } => refused(hs.proven(), bss.fast(), self.other_way(&bss.ssid)),
            State::Auth { bss, .. } => refused(false, bss.fast(), false),
            _ => "Der Zugangspunkt antwortet nicht".into(),
        }
    }

    fn hold(&mut self) {
        if let State::Connected { bss, .. } = &self.state {
            self.held = Some(Held { ssid: bss.ssid.clone(), bssid: bss.bssid, until: Instant::now() + Duration::from_secs(60) });
        }
    }

    fn fail(&mut self, ssid: &[u8]) {
        // Auch die erste Wahl nach dem Start kann ein 5-GHz-Zugangspunkt sein, der uns abweist
        let other = self.other_way(ssid);
        let fast = self.scan.iter().any(|b| b.bssid == self.last && b.fast());
        let moved = self.moving.take() == Some(self.last) || fast && other;
        if moved {
            self.moves += 1;
            self.move_error = self.error.clone();
            log(&format!("{}: Wechsel auf 5 GHz gescheitert (Versuch {}): {}", self.ifc.name, self.moves, self.error.as_deref().unwrap_or("ohne Grund")));
            if self.guess.take().is_some() {
                self.strangers.push(ssid.to_vec());
            }
        }
        // Dasselbe Netz ist noch über einen anderen Zugangspunkt zu haben: nicht sperren, dorthin
        let block = self.avoid_last(ssid) && !other;
        if let Some(w) = self.weak.last_mut().filter(|_| moved) {
            w.1 = Instant::now() + Duration::from_secs(move_wait(self.moves));
        }
        self.to_idle();
        if !block {
            self.next_scan = Some(Instant::now() + Duration::from_millis(300));
            return;
        }
        self.blocked.push((ssid.to_vec(), Instant::now() + Duration::from_secs(30)));
        if self.pending.as_ref().is_some_and(|p| p.ssid == ssid) {
            self.pending = None;
        }
        self.next_scan = Some(Instant::now() + Duration::from_secs(5));
    }

    fn connected(&mut self) {
        let (bss, hs) = match std::mem::replace(&mut self.state, State::Idle) {
            State::Connecting { bss, .. } => (bss, None),
            State::Handshake { bss, hs, .. } | State::Connected { bss, hs: Some(hs) } => (bss, Some(hs)),
            State::Connected { bss, hs: None } => (bss, None),
            s @ (State::Idle | State::Auth { .. }) => {
                self.state = s;
                return;
            }
        };
        log(&format!("{}: verbunden mit „{}“", self.ifc.name, ssid_text(&bss.ssid)));
        self.error = None;
        self.held = None;
        self.moving = None;
        if bss.fast() {
            self.move_error = None;
            self.moves = 0;
        }
        if let Some(g) = self.guess.take().filter(|g| g.ssid == bss.ssid) {
            self.saved.retain(|s| s.ssid != g.ssid);
            self.saved.insert(0, g);
            self.store();
        }
        if let Some(p) = self.pending.take().filter(|p| p.ssid == bss.ssid) {
            self.saved.retain(|s| s.ssid != p.ssid);
            self.saved.insert(0, p);
            self.store();
        }
        let now = Instant::now();
        // Auch ein Schlüsselwechsel führt hierher: die Fristen laufen dann weiter
        if self.better.is_empty() && !bss.fast() && !self.looked && self.band != Band::Slow {
            self.better = BETTER.iter().map(|s| now + Duration::from_secs(*s)).collect();
        }
        self.looked = true;
        self.state = State::Connected { bss, hs };
        self.next_scan = None;
        // Manche Treiber sparen von sich aus Strom: das kostet in Spielen Reaktionszeit
        let mut m = Msg::genl(self.nl.family, nl::CMD_SET_POWER_SAVE, nl::NLM_F_REQUEST);
        m.u32(nl::ATTR_IFINDEX, self.ifc.index as u32);
        m.u32(nl::ATTR_PS_STATE, 0);
        if let Err(e) = self.nl.request(&m) {
            log(&format!("{}: Stromsparen abschalten: {e}", self.ifc.name));
        }
    }

    /// Auf 2,4 GHz verbunden, dasselbe Netz gibt es aber gut auf 5 oder 6 GHz: umziehen
    fn move_up(&mut self) {
        let State::Connected { bss, .. } = &self.state else { return };
        let now = Instant::now();
        self.weak.retain(|w| w.1 > now);
        let weak: Vec<[u8; 6]> = self.weak.iter().map(|w| w.0).collect();
        if self.band == Band::Slow {
            return;
        }
        let near: Vec<Bss> = self.scan.iter().filter(|b| !self.strangers.contains(&b.ssid)).cloned().collect();
        let Some(new) = better_band(bss, &near, &weak, self.move_min()) else { return };
        let want = match self.saved.iter().find(|s| s.ssid == new.ssid) {
            Some(s) => s.clone(),
            // Gleicher Router, anderer Name: dort gilt fast immer dasselbe Passwort
            None => {
                let Some(pass) = self.saved.iter().find(|s| s.ssid == bss.ssid).and_then(|s| s.pass.clone()) else { return };
                let s = Saved { ssid: new.ssid.clone(), psk: Some(lucent_crypto::sha1::wpa_psk(&pass, &new.ssid)), pass: Some(pass) };
                self.guess = Some(s.clone());
                s
            }
        };
        if matches!(new.sec, Sec::Sae(_)) && want.pass.is_none() {
            return;
        }
        log(&format!("{}: wechsle von {} auf {} MHz", self.ifc.name, bss.freq, new.freq));
        self.better.clear();
        // Klappt es dort nicht, gleich zurück auf das bisherige Band
        self.hold();
        self.disconnect();
        self.moving = Some(new.bssid);
        self.connect(new, want);
    }

    /// Fürs Protokoll (und den Bericht): warum es 2,4 GHz bleibt, nur bei Änderungen
    fn tell(&mut self) {
        let State::Connected { bss, .. } = &self.state else { return };
        let why = self.band_hint(bss);
        if why != self.told {
            if let Some(w) = &why {
                log(&format!("{}: bleibt auf {} MHz: {w}", self.ifc.name, bss.freq));
            }
            self.told = why;
        }
    }

    /// Eine stehende Verbindung ist abgerissen. Ein einzelner Abbruch sagt nichts über den
    /// Zugangspunkt: erst wenn es sich häuft, kommt vorübergehend ein anderer dran.
    fn lost(&mut self) {
        let now = Instant::now();
        self.dropped += 1;
        self.hold();
        self.drops.retain(|t| now.duration_since(*t) < Duration::from_secs(120));
        self.drops.push(now);
        if self.drops.len() >= 3 {
            self.drops.clear();
            self.weak.push((self.last, now + Duration::from_secs(120)));
        }
    }

    // ------------------------------------------------------------- Schlüssel

    fn new_key(&mut self, pairwise: Option<[u8; 6]>, idx: u8, cipher: u32, key: &[u8], seq: Option<&[u8]>) -> Result<(), String> {
        let mut m = Msg::genl(self.nl.family, nl::CMD_NEW_KEY, nl::NLM_F_REQUEST);
        m.u32(nl::ATTR_IFINDEX, self.ifc.index as u32);
        if let Some(mac) = pairwise {
            m.put(nl::ATTR_MAC, &mac);
        }
        m.put(nl::ATTR_KEY_DATA, key);
        m.u8(nl::ATTR_KEY_IDX, idx);
        m.u32(nl::ATTR_KEY_CIPHER, cipher);
        if let Some(s) = seq {
            m.put(nl::ATTR_KEY_SEQ, s);
        }
        m.u32(nl::ATTR_KEY_TYPE, if pairwise.is_some() { KEY_TYPE_PAIRWISE } else { KEY_TYPE_GROUP });
        self.nl.request(&m).map(|_| ())
    }

    /// PMF: Schlüssel zum Prüfen geschützter Verwaltungsrahmen (z. B. Abmeldungen)
    fn set_igtk(&mut self, igtk: wpa::Igtk) {
        if let Some((key, idx, ipn)) = igtk {
            if let Err(e) = self.new_key(None, idx, wpa::CIPHER_BIP_CMAC, &key, Some(&ipn)) {
                log(&format!("{}: IGTK: {e}", self.ifc.name));
            }
        }
    }

    fn authorize(&mut self, mac: [u8; 6]) -> Result<(), String> {
        let mut m = Msg::genl(self.nl.family, nl::CMD_SET_STATION, nl::NLM_F_REQUEST);
        m.u32(nl::ATTR_IFINDEX, self.ifc.index as u32);
        m.put(nl::ATTR_MAC, &mac);
        let mut f = STA_FLAG_AUTHORIZED.to_ne_bytes().to_vec();
        f.extend_from_slice(&STA_FLAG_AUTHORIZED.to_ne_bytes());
        m.put(nl::ATTR_STA_FLAGS2, &f);
        self.nl.request(&m).map(|_| ())
    }

    fn group_cipher(bss: &Bss) -> u32 {
        match &bss.sec {
            Sec::Wpa2(r) if r.group == wpa::CIPHER_TKIP => wpa::CIPHER_TKIP,
            _ => wpa::CIPHER_CCMP,
        }
    }

    fn handle_eapol(&mut self) {
        let Some(fd) = self.eapol else { return };
        let mut buf = [0u8; 2048];
        while let Ok(n) = lsys::read(fd, &mut buf) {
            let frame = buf[..n].to_vec();
            let (step, aa, gc) = match &mut self.state {
                State::Handshake { hs, bss, .. } => (hs.input(&frame), bss.bssid, Self::group_cipher(bss)),
                State::Connected { bss, hs: Some(hs) } => (hs.input(&frame), bss.bssid, Self::group_cipher(bss)),
                _ => (Step::Ignore, [0; 6], 0),
            };
            match step {
                Step::Send(f) => {
                    let _ = iface::send_eapol(fd, self.ifc.index, aa, &f);
                }
                Step::SendAndInstall(f, tk, gtk, idx, rsc, igtk) => {
                    let _ = iface::send_eapol(fd, self.ifc.index, aa, &f);
                    // Nachricht 4 muss unverschlüsselt hinaus, bevor der Schlüssel gilt
                    std::thread::sleep(Duration::from_millis(20));
                    let r = self
                        .new_key(Some(aa), 0, wpa::CIPHER_CCMP, &tk, None)
                        .and_then(|_| self.new_key(None, idx, gc, &gtk, Some(&rsc)))
                        .and_then(|_| self.authorize(aa));
                    self.set_igtk(igtk);
                    match r {
                        Ok(()) => self.connected(),
                        Err(e) => {
                            self.error = Some(format!("Schlüssel setzen fehlgeschlagen ({e})"));
                            let ssid = self.current_ssid().unwrap_or_default();
                            self.disconnect();
                            self.fail(&ssid);
                        }
                    }
                }
                Step::SendAndGroup(f, gtk, idx, rsc, igtk) => {
                    let _ = iface::send_eapol(fd, self.ifc.index, aa, &f);
                    let _ = self.new_key(None, idx, gc, &gtk, Some(&rsc));
                    self.set_igtk(igtk);
                }
                Step::BadMic => {
                    self.error = Some("Passwort falsch".into());
                }
                Step::Ignore => {}
            }
        }
    }

    // ------------------------------------------------------------- Ereignisse

    /// Ereignisse und EAPOL verarbeiten; true, wenn sich etwas Sichtbares geändert hat
    pub fn process(&mut self) -> bool {
        let before = self.status();
        let was_ready = self.ready();
        for ev in self.ev.events() {
            let a = ev.attrs();
            if nl::get_u32(&a, nl::ATTR_IFINDEX) != Some(self.ifc.index as u32) {
                continue;
            }
            match ev.cmd {
                nl::CMD_NEW_SCAN_RESULTS => {
                    self.scanning = false;
                    self.fetch_scan();
                    self.next_scan = if self.ready() { None } else { Some(Instant::now() + Duration::from_secs(60)) };
                    self.try_connect();
                    self.move_up();
                    self.tell();
                }
                nl::CMD_SCAN_ABORTED => {
                    self.scanning = false;
                    self.next_scan = Some(Instant::now() + Duration::from_secs(5));
                }
                nl::CMD_AUTHENTICATE => {
                    if nl::get(&a, nl::ATTR_TIMED_OUT).is_some() {
                        if let State::Auth { bss, .. } = &self.state {
                            let ssid = bss.ssid.clone();
                            log(&format!("{}: SAE: keine Antwort", self.ifc.name));
                            self.error = Some(self.why_refused());
                            self.fail(&ssid);
                        }
                    } else if let Some(f) = nl::get(&a, nl::ATTR_FRAME) {
                        let f = f.to_vec();
                        self.sae_frame(&f);
                    }
                }
                nl::CMD_ASSOCIATE => {
                    let st = nl::get(&a, nl::ATTR_FRAME).filter(|f| f.len() >= 30).map(|f| u16::from_le_bytes([f[26], f[27]]));
                    let timed_out = nl::get(&a, nl::ATTR_TIMED_OUT).is_some();
                    if (timed_out || st.is_some_and(|s| s != 0)) && matches!(self.state, State::Handshake { .. }) {
                        let ssid = self.current_ssid().unwrap_or_default();
                        log(&format!("{}: Zuordnung abgelehnt ({st:?})", self.ifc.name));
                        self.error = Some("Verbindung abgelehnt".into());
                        self.fail(&ssid);
                    }
                }
                nl::CMD_CONNECT => {
                    let status = nl::get_u16(&a, nl::ATTR_STATUS_CODE).unwrap_or(1);
                    let timed_out = nl::get(&a, nl::ATTR_TIMED_OUT).is_some();
                    let ssid = self.current_ssid().unwrap_or_default();
                    if status == 0 && !timed_out {
                        if let State::Connecting { .. } = self.state {
                            self.connected();
                        }
                        // WPA2: weiter mit dem Handshake (Nachricht 1 kommt gleich)
                    } else {
                        log(&format!("{}: Verbindung abgelehnt (Status {status})", self.ifc.name));
                        self.error = Some(if timed_out { "Zugangspunkt antwortet nicht".into() } else { format!("Verbindung abgelehnt (Status {status})") });
                        self.fail(&ssid);
                    }
                }
                nl::CMD_DISCONNECT => {
                    let ssid = self.current_ssid().unwrap_or_default();
                    let reason = nl::get_u16(&a, nl::ATTR_REASON_CODE).unwrap_or(0);
                    match &self.state {
                        State::Handshake { .. } => {
                            log(&format!("{}: Handshake abgebrochen (Grund {reason})", self.ifc.name));
                            self.error = Some(self.why_refused());
                            self.fail(&ssid);
                        }
                        State::Connected { .. } | State::Connecting { .. } | State::Auth { .. } => {
                            log(&format!("{}: getrennt (Grund {reason})", self.ifc.name));
                            if self.ready() {
                                self.lost();
                            } else {
                                self.avoid_last(&ssid);
                            }
                            self.to_idle();
                            self.next_scan = Some(Instant::now() + Duration::from_millis(300));
                        }
                        State::Idle => {}
                    }
                }
                _ => {}
            }
        }
        self.handle_eapol();
        was_ready != self.ready() || before != self.status()
    }

    /// Zeitgesteuertes: Zeitüberschreitung beim Verbinden, regelmäßige Suche
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        let mut changed = false;
        let limit = self.limit();
        let timeout = match &self.state {
            State::Connecting { since, .. } | State::Auth { since, .. } | State::Handshake { since, .. } => now >= *since + limit,
            _ => false,
        };
        if timeout {
            let ssid = self.current_ssid().unwrap_or_default();
            self.error = Some(self.why_refused());
            log(&format!("{}: Zeit abgelaufen: {}", self.ifc.name, self.error.as_deref().unwrap_or("")));
            self.disconnect();
            self.fail(&ssid);
            changed = true;
        }
        if self.better.first().is_some_and(|t| *t <= now) {
            self.better.remove(0);
            if self.better.is_empty() {
                self.better.push(now + Duration::from_secs(BETTER_LATER));
            }
            self.request_scan();
        }
        if self.next_scan.is_some_and(|t| t <= now) {
            self.next_scan = None;
            self.request_scan();
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zurueck_auf_5_ghz() {
        let b = |id: u8, freq, signal, name: &str| Bss { bssid: [id; 6], freq, signal, ssid: name.into(), sec: Sec::Open };
        let cur = b(1, 2437, -40, "Heim");
        let all = [cur.clone(), b(2, 5180, -60, "Heim"), b(3, 5180, -30, "Nachbar"), b(4, 5500, -75, "Heim")];
        assert_eq!(better_band(&cur, &all, &[], -75).map(|x| x.bssid), Some([2; 6]));
        // Dort klappte es eben nicht, und der andere ist zu schwach
        assert!(better_band(&cur, &all, &[[2; 6]], -70).is_none());
        assert_eq!(better_band(&cur, &all, &[[2; 6]], -75).map(|x| x.bssid), Some([4; 6]));
        // Schon auf dem schnellen Band: bleiben
        assert!(better_band(&all[1], &all, &[], -75).is_none());
    }

    #[test]
    fn name_mit_zusatz() {
        for n in ["Heim-5G", "Heim 5GHz", "heim_5G", "Heim", "Heim-2.4GHz"] {
            assert_eq!(family(n.as_bytes()), "heim", "{n}");
        }
        assert_ne!(family(b"Heim15G"), "heim");
        let rsn = || Rsn { group: wpa::CIPHER_CCMP, ..Rsn::parse(&[1, 0, 0, 15, 172, 4, 1, 0, 0, 15, 172, 4, 1, 0, 0, 15, 172, 2, 0, 0]).unwrap() };
        let b = |freq, name: &str, sec| Bss { bssid: [freq as u8; 6], freq, signal: -60, ssid: name.into(), sec };
        let cur = b(2437, "Heim", Sec::Wpa2(rsn()));
        assert!(better_band(&cur, &[b(5180, "Heim-5G", Sec::Wpa2(rsn()))], &[], -75).is_some());
        // Offen oder nicht unterstützt: nein. Und zu offenen Netzen nur bei gleichem Namen
        assert!(better_band(&cur, &[b(5180, "Heim-5G", Sec::Open)], &[], -75).is_none());
        assert!(better_band(&cur, &[b(5180, "Heim", Sec::Unsupported("x"))], &[], -75).is_none());
        assert!(better_band(&b(2437, "Gast", Sec::Open), &[b(5180, "Gast-5G", Sec::Open)], &[], -75).is_none());
        assert!(Band::Fast.unwanted(&cur) && !Band::Auto.unwanted(&cur) && Band::parse("2") == Band::Slow);
    }

    #[test]
    fn ausfall_ist_kein_falsches_passwort() {
        let now = Instant::now();
        let h = Held { ssid: b"Heim".to_vec(), bssid: [2; 6], until: now + Duration::from_secs(60) };
        // Der Zugangspunkt fiel aus: Netz nicht sperren, und vor der zweiten Suche wieder frei
        let (block, secs) = setback(Some(&h), b"Heim", [2; 6], now);
        assert!(!block && secs > BETTER[0] && secs < BETTER[1]);
        // Umzug auf 5 GHz misslungen: gleich zurück, aber nicht alle zwei Minuten neu versuchen
        assert_eq!(setback(Some(&h), b"Heim", [3; 6], now), (false, 600));
        // Anderes Netz, zu lange her oder nie verbunden: wie bisher
        assert_eq!(setback(Some(&h), b"Nachbar", [2; 6], now), (true, 600));
        assert_eq!(setback(Some(&h), b"Heim", [2; 6], now + Duration::from_secs(61)), (true, 600));
        assert_eq!(setback(None, b"Heim", [2; 6], now), (true, 600));
    }

    #[test]
    fn umzug_bald_noch_einmal() {
        // Der zweite und dritte Versuch fallen in die nächsten Suchen, danach nur noch selten
        assert!(move_wait(1) < BETTER[0] && move_wait(2) < BETTER[1] && move_wait(2) > BETTER[0]);
        assert!(move_wait(3) > BETTER_LATER && move_wait(9) == move_wait(3));
        // Nur wenn die Passwort-Probe hinaus war, liegt es am Passwort
        assert_eq!(refused(true, false, true), "Passwort falsch");
        assert!(refused(true, true, true).contains("Passwort auf 5 GHz") && !refused(false, true, true).contains("Passwort"));
    }

    #[test]
    fn schnelles_band_zuerst() {
        let b = |freq, signal| Bss { bssid: [0; 6], freq, signal, ssid: Vec::new(), sec: Sec::Open };
        // Üblicher Router: 2,4 GHz ist stärker, 5 GHz trotzdem die bessere Wahl
        assert!(b(5180, -65).rank(false) > b(2437, -45).rank(false));
        // Zu schwach: lieber das stabile Netz
        assert!(b(5180, -80).rank(false) < b(2437, -70).rank(false));
        // Eben gescheitert: erst der andere, aber besser als keiner
        assert!(b(5180, -50).rank(true) < b(2437, -85).rank(false));
    }
}
