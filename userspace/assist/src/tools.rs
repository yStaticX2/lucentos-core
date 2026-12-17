//! Werkzeuge, mit denen Claude das System bedienen darf (bewusst wenige und harmlose).

use lucent_ui::json::Json;
use lucent_ui::settings::{Settings, DEFAULTS};

/// Einstellungen, die Claude nicht anfassen soll (Bildschirmmodus kann das Bild schwarz machen)
const LOCKED: &[&str] = &["display.mode", "display.mode_prev", "display.confirm", "term.shell", "windows.layout"];

fn tool(name: &str, desc: &str, props: Vec<(&str, Json)>, required: &[&str]) -> Json {
    Json::obj(vec![
        ("name", Json::s(name)),
        ("description", Json::s(desc)),
        (
            "input_schema",
            Json::obj(vec![
                ("type", Json::s("object")),
                ("properties", Json::Obj(props.into_iter().map(|(k, v)| (k.to_string(), v)).collect())),
                ("required", Json::Arr(required.iter().map(|r| Json::s(r)).collect())),
            ]),
        ),
        ("eager_input_streaming", Json::Bool(true)),
    ])
}

fn string_prop(desc: &str) -> Json {
    Json::obj(vec![("type", Json::s("string")), ("description", Json::s(desc))])
}

pub fn definitions() -> Json {
    Json::Arr(vec![
        tool("systeminfo", "Zeigt Version von LucentOS, Speicher, Akku, Laufzeit und die aktuellen Einstellungen.", vec![], &[]),
        tool(
            "einstellung_aendern",
            "Ändert eine Systemeinstellung von LucentOS (wirkt sofort). Nur Schlüssel aus der Liste im Systemprompt.",
            vec![("schluessel", string_prop("Schlüssel, z. B. appearance.scheme")), ("wert", string_prop("Neuer Wert als Text, z. B. light"))],
            &["schluessel", "wert"],
        ),
        tool(
            "app_oeffnen",
            "Öffnet eine App: terminal, einstellungen, dateien oder eine im Arch-Container installierte App (z. B. firefox).",
            vec![("name", string_prop("Name der App"))],
            &["name"],
        ),
        tool("ordner_oeffnen", "Öffnet einen Ordner im Dateimanager.", vec![("pfad", string_prop("Absoluter Pfad oder ~/…"))], &["pfad"]),
    ])
}

/// Systemprompt mit den aktuellen Einstellungen
pub fn system_prompt() -> String {
    let s = Settings::load();
    let keys: Vec<String> = DEFAULTS.iter().filter(|(k, _)| !LOCKED.contains(k)).map(|(k, _)| format!("{k} = {}", s.get(k))).collect();
    format!(
        "Du bist Claude, der eingebaute Assistent von LucentOS Core – einem eigenständigen, schlanken Betriebssystem auf dem Linux-Kernel mit eigener Oberfläche (Glas-Design, Leiste oben, Fenster mit abgerundeten Ecken). \
Antworte auf Deutsch, freundlich und knapp. Die Antwort wird als schlichter Text angezeigt: nutze höchstens Absätze, Aufzählungen mit „- “, **fett** und Codeblöcke mit ```; keine Tabellen.\n\n\
Fremde Linux-Programme laufen in einem Arch-Linux-Container: im Terminal mit `lucent-box run <befehl>`, Pakete mit `lucent-box install <paket>`. \
Tastenkürzel: Super+Leertaste Suche, Super+Enter Terminal, Super+, Einstellungen, Super+C dieser Assistent, Super+Q Fenster schließen, Super+Pfeile Fenster andocken, Super+1…4 Arbeitsflächen, Super+L sperren.\n\n\
Mit den Werkzeugen kannst du das System bedienen. Ändere Einstellungen nur, wenn die Person es möchte. Erlaubte Einstellungen (aktueller Wert):\n{}\n\
Werte: Farben als #RRGGBB, Schalter als true/false, appearance.scheme dark|light, glass.mode liquid|frosted|tinted|solid, bar.position top|bottom, cursor.style hell|dunkel|akzent.",
        keys.join("\n")
    )
}

fn home() -> String {
    std::env::var("HOME").unwrap_or_else(|_| "/home/lucent".into())
}

fn spawn(prog: &str, args: &[&str]) -> Result<(), String> {
    std::process::Command::new(prog).args(args).spawn().map(|_| ()).map_err(|e| format!("{prog}: {e}"))
}

/// Werkzeug ausführen: (Ergebnistext, Fehler?, kurze Notiz für den Chat)
pub fn run(name: &str, input: &Json) -> (String, bool, Option<String>) {
    if *input == Json::Null {
        return ("INVALID_JSON: Die Eingabe war kein gültiges JSON. Bitte erneut aufrufen.".into(), true, None);
    }
    let arg = |k: &str| input.str(k).unwrap_or("").trim().to_string();
    match name {
        "systeminfo" => (systeminfo(), false, None),
        "einstellung_aendern" => {
            let (k, v) = (arg("schluessel"), arg("wert"));
            if !DEFAULTS.iter().any(|(d, _)| *d == k) || LOCKED.contains(&k.as_str()) {
                return (format!("Unbekannte oder gesperrte Einstellung: {k}"), true, None);
            }
            if v.is_empty() || v.len() > 64 || v.contains('\n') {
                return ("Ungültiger Wert".into(), true, None);
            }
            let mut s = Settings::load();
            let old = s.get(&k).to_string();
            s.set(&k, &v);
            match s.save() {
                Ok(()) => (format!("{k}: {old} → {v}"), false, Some(format!("Einstellung geändert: {k} = {v}"))),
                Err(e) => (format!("Speichern fehlgeschlagen: {e}"), true, None),
            }
        }
        "app_oeffnen" => {
            let n = arg("name").to_lowercase();
            let r = match n.as_str() {
                "terminal" | "konsole" => spawn("/bin/lucent-term", &[]),
                "einstellungen" | "settings" => spawn("/bin/lucent-settings", &[]),
                "dateien" | "dateimanager" | "files" => spawn("/bin/lucent-files", &[]),
                "" => Err("Kein Name".into()),
                _ if n.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) => spawn("/bin/lucent-box", &["run", &n]),
                _ => Err("Ungültiger Name".into()),
            };
            match r {
                Ok(()) => (format!("{n} wird geöffnet"), false, Some(format!("App geöffnet: {n}"))),
                Err(e) => (e, true, None),
            }
        }
        "ordner_oeffnen" => {
            let p = arg("pfad");
            let p = if let Some(rest) = p.strip_prefix("~") { format!("{}{rest}", home()) } else { p };
            if !std::path::Path::new(&p).is_dir() {
                return (format!("Kein Ordner: {p}"), true, None);
            }
            match spawn("/bin/lucent-files", &[&p]) {
                Ok(()) => (format!("{p} geöffnet"), false, Some(format!("Ordner geöffnet: {p}"))),
                Err(e) => (e, true, None),
            }
        }
        _ => (format!("Unbekanntes Werkzeug: {name}"), true, None),
    }
}

fn read(p: &str) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

fn systeminfo() -> String {
    let mut out = Vec::new();
    for l in read("/etc/os-release").lines() {
        if let Some(v) = l.strip_prefix("VERSION=") {
            out.push(format!("LucentOS Core {}", v.trim_matches('"')));
        }
    }
    let mem = read("/proc/meminfo");
    let kb = |key: &str| mem.lines().find(|l| l.starts_with(key)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    out.push(format!("Arbeitsspeicher: {} MB frei von {} MB", kb("MemAvailable:") / 1024, kb("MemTotal:") / 1024));
    if let Some(up) = read("/proc/uptime").split_whitespace().next().and_then(|v| v.parse::<f64>().ok()) {
        out.push(format!("Laufzeit: {} h {} min", up as u64 / 3600, up as u64 % 3600 / 60));
    }
    if let Ok(dir) = std::fs::read_dir("/sys/class/power_supply") {
        for e in dir.flatten() {
            let p = e.path();
            if read(&p.join("type").to_string_lossy()).trim() == "Battery" {
                out.push(format!("Akku: {} % ({})", read(&p.join("capacity").to_string_lossy()).trim(), read(&p.join("status").to_string_lossy()).trim()));
            }
        }
    }
    out.push(format!("Prozessorkerne: {}", std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)));
    let s = Settings::load();
    out.push(format!("Design: {}, Akzent {}, Glas {}", s.get("appearance.scheme"), s.get("appearance.accent"), s.get("glass.mode")));
    out.join("\n")
}
