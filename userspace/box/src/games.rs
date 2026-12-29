//! Installierte Spiele der Launcher für das Startmenü: Steam, Heroic (Epic, GOG, Amazon,
//! eigene) und Prism Launcher aus deren eigenen Listen, alle anderen Launcher über die
//! Verknüpfungen, die sie in `~/.local/share/applications` ablegen.
//!
//! Die Dateien gehören dem Benutzer, gelesen werden sie mit Rechten: nur einfache Dateien
//! begrenzter Größe, Kennungen nur aus harmlosen Zeichen.

use lucent_crypto::sha2::{Hash, Sha256};
use lucent_ui::json::Json;
use std::path::{Path, PathBuf};

const HEROIC: &str = "com.heroicgameslauncher.hgl";
const STEAM: &str = "com.valvesoftware.Steam";

#[derive(Debug, Default, PartialEq)]
pub struct Game {
    /// Name der Datei im Startmenü („box-…“)
    pub id: String,
    pub name: String,
    pub exec: Vec<String>,
    /// Name des Symbols, wie ihn Symbolthemen führen
    pub icon: String,
    /// Titelbilder, falls es kein eigenes Symbol gibt; das erste brauchbare zählt
    pub art: Vec<PathBuf>,
    /// Symbol des Launchers als letzter Ausweg
    pub launcher: &'static str,
    pub class: String,
    pub keywords: String,
    pub category: String,
}

/// Einfache Datei bis `max` Bytes lesen (keine Leitungen oder Geräte: Die blieben hängen)
pub fn read(p: &Path, max: u64) -> Option<Vec<u8>> {
    let m = std::fs::metadata(p).ok()?;
    (m.is_file() && m.len() <= max).then(|| std::fs::read(p).ok()).flatten()
}

fn text(p: &Path) -> Option<String> {
    read(p, 32 << 20).map(|d| String::from_utf8_lossy(&d).into_owned())
}

fn json(p: &Path) -> Option<Json> {
    Json::parse(&text(p)?).ok()
}

/// Kennung, die gefahrlos in Pfade und Startbefehle darf
fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && !id.starts_with(['.', '-']) && id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// Name fürs Menü: einzeilig, ohne Markenzeichen
fn clean(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).filter(|c| !"®™©".contains(*c)).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect()
}

/// Dateiname für einen Eintrag (Punkte raus: Die Shell liest das Ende als App-Namen)
fn file_id(s: &str) -> String {
    s.chars().take(80).map(|c| if c.is_ascii_alphanumeric() || "_-".contains(c) { c } else { '_' }).collect()
}

fn dirs(p: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect();
    v.sort();
    v
}

/// So startet man den Launcher: als Flatpak oder aus Arch. None = nicht (mehr) installiert.
fn starter(root: &Path, home: &Path, flatpak: Option<&str>, bin: &str) -> Option<Vec<String>> {
    let v: Vec<&str> = match flatpak {
        Some(id) => {
            let there = [home.join(".local/share/flatpak/app"), root.join("var/lib/flatpak/app")].iter().any(|d| d.join(id).is_dir());
            there.then(|| vec!["/bin/lucent-box", "flathub", "starten", id])?
        }
        None => {
            root.join("usr/bin").join(bin).exists().then(|| if bin == "steam" { vec!["/bin/lucent-box", "steam"] } else { vec!["/bin/lucent-box", "run", bin] })?
        }
    };
    Some(v.into_iter().map(String::from).collect())
}

fn with(start: &[String], more: &[&str]) -> Vec<String> {
    start.iter().cloned().chain(more.iter().map(|s| s.to_string())).collect()
}

/// Alle Spiele eines Benutzers. `root` ist der Container (dort selbst also „/“).
pub fn find(root: &Path, home: &Path) -> Vec<Game> {
    let mut v = Vec::new();
    let data = home.join(".local/share");
    let flat = home.join(".var/app");
    for (dir, id) in [(data.join("Steam"), None), (flat.join(STEAM).join(".local/share/Steam"), Some(STEAM))] {
        if let Some(s) = starter(root, home, id, "steam") {
            steam(&dir, &s, &mut v);
        }
    }
    for (dir, id) in [(home.join(".config/heroic"), None), (flat.join(HEROIC).join("config/heroic"), Some(HEROIC))] {
        if let Some(s) = starter(root, home, id, "heroic") {
            heroic(&dir, &s, &mut v);
        }
    }
    for (dir, id) in [(data.join("PrismLauncher"), None), (flat.join(super::PRISM).join("data/PrismLauncher"), Some(super::PRISM))] {
        if let Some(s) = starter(root, home, id, "prismlauncher") {
            prism(&dir, &s, &mut v);
        }
    }
    shortcuts(root, &data.join("applications"), &mut v);
    // Dasselbe Spiel in zwei Fassungen eines Launchers: Die erste gewinnt
    let mut had = std::collections::HashSet::new();
    v.retain(|g| had.insert(g.id.clone()));
    v
}

/// Alle Werte zu einem Schlüssel in Valves Textformat (`"key"  "wert"` je Zeile)
fn vdf(t: &str, key: &str) -> Vec<String> {
    let key = format!("\"{key}\"");
    t.lines()
        .filter_map(|l| {
            let v = l.trim().strip_prefix(&key)?.trim().strip_prefix('"')?.strip_suffix('"')?;
            Some(v.replace("\\\"", "\"").replace("\\\\", "\\"))
        })
        .collect()
}

fn steam(dir: &Path, start: &[String], out: &mut Vec<Game>) {
    let mut libs = vec![dir.to_path_buf()];
    for f in ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"] {
        let more = text(&dir.join(f)).map(|t| vdf(&t, "path")).unwrap_or_default();
        libs.extend(more.into_iter().map(PathBuf::from).filter(|p| p.is_absolute()));
    }
    for f in libs.iter().flat_map(|l| dirs(&l.join("steamapps"))) {
        let name = f.file_name().unwrap_or_default().to_string_lossy();
        if !name.starts_with("appmanifest_") || !name.ends_with(".acf") {
            continue;
        }
        let Some(t) = text(&f) else { continue };
        let get = |k: &str| vdf(&t, k).into_iter().next().unwrap_or_default();
        let (id, name) = (get("appid"), clean(&get("name")));
        // Bit 4: vollständig installiert (auch wenn gerade ein Update wartet)
        let ready = get("StateFlags").parse::<u32>().is_ok_and(|s| s & 4 != 0);
        // Proton, Laufzeitumgebungen und Steamworks sind Werkzeuge, keine Spiele
        let common = f.with_file_name("common").join(get("installdir"));
        let tool = common.join("toolmanifest.vdf").exists() || id == "228980" || name.starts_with("Steam Linux Runtime") || name.starts_with("Proton ") && name.ends_with(" Runtime");
        if !ready || tool || name.is_empty() || id.parse::<u32>().is_err() {
            continue;
        }
        let cache = dir.join("appcache/librarycache").join(&id);
        // Neuere Steam-Fassungen legen die Bilder in Unterordner mit Prüfsummen
        let art = std::iter::once(cache.clone()).chain(dirs(&cache)).flat_map(|d| ["library_600x900.jpg", "library_capsule.jpg"].map(|n| d.join(n))).filter(|p| p.is_file()).collect();
        out.push(Game {
            id: format!("spiel-steam-{id}"),
            exec: with(start, &[&format!("steam://rungameid/{id}")]),
            icon: format!("steam_icon_{id}"),
            class: format!("steam_app_{id}"),
            name,
            art,
            launcher: "steam",
            keywords: "spiel steam".into(),
            category: "game".into(),
        });
    }
}

/// Einträge einer Heroic-Liste: je nach Laden ein Feld, ein Objekt je Kennung oder ein Feld in
/// einem Objekt
fn entries(j: &Json) -> Vec<&Json> {
    match j {
        Json::Arr(v) => v.iter().collect(),
        Json::Obj(v) => match v.iter().find_map(|(_, x)| matches!(x, Json::Arr(_)).then(|| x.arr())) {
            Some(list) => list.iter().collect(),
            None => v.iter().map(|(_, x)| x).filter(|x| matches!(x, Json::Obj(_))).collect(),
        },
        _ => Vec::new(),
    }
}

fn heroic(dir: &Path, start: &[String], out: &mut Vec<Game>) {
    for (runner, file) in [
        ("legendary", "legendaryConfig/legendary/installed.json"),
        ("gog", "gog_store/installed.json"),
        ("nile", "nile_config/nile/installed.json"),
        ("zoom", "zoom_store/installed.json"),
        ("sideload", "sideload_apps/library.json"),
    ] {
        let Some(list) = json(&dir.join(file)) else { continue };
        let key = |g: &Json| ["app_name", "appName", "id"].iter().find_map(|k| g.str(k)).unwrap_or_default().to_string();
        let library = json(&dir.join(format!("store_cache/{runner}_library.json"))).unwrap_or(Json::Null);
        for g in entries(&list) {
            let id = key(g);
            if !plain(&id) || g.get("is_dlc") == Some(&Json::Bool(true)) || g.get("is_installed") == Some(&Json::Bool(false)) {
                continue;
            }
            let info = entries(&library).into_iter().find(|e| key(e) == id);
            let field = |k: &str| g.str(k).or_else(|| info.and_then(|i| i.str(k))).unwrap_or_default().to_string();
            let name = clean(&field("title"));
            let mut art = vec![dir.join(format!("icons/{id}.jpg")), dir.join(format!("icons/{id}.png"))];
            // Heroic legt Bilder unter der Prüfsumme ihrer Adresse ab
            for url in ["art_square", "art_cover"].map(field).iter().filter(|u| !u.is_empty()) {
                art.push(dir.join("images-cache").join(lucent_crypto::hex(&Sha256::digest(url.as_bytes()))));
            }
            out.push(Game {
                id: format!("spiel-heroic-{}", file_id(&id)),
                name: if name.is_empty() { id.clone() } else { name },
                exec: with(start, &["--no-gui", &format!("heroic://launch?appName={id}&runner={runner}")]),
                icon: format!("heroic-{id}"),
                art: art.into_iter().filter(|p| p.is_file()).collect(),
                launcher: HEROIC,
                class: String::new(),
                keywords: "spiel heroic".into(),
                category: "game".into(),
            });
        }
    }
}

fn prism(dir: &Path, start: &[String], out: &mut Vec<Game>) {
    for d in dirs(&dir.join("instances")) {
        let folder = d.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let Some(t) = text(&d.join("instance.cfg")) else { continue };
        if folder.starts_with(['.', '-']) || folder.chars().any(char::is_control) {
            continue;
        }
        let get = |k: &str| t.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or_default().trim().trim_matches('"');
        let name = clean(Some(get("name")).filter(|n| !n.is_empty()).unwrap_or(&folder));
        let key = get("iconKey");
        let art = if plain(key) { ["png", "jpg"].map(|e| dir.join(format!("icons/{key}.{e}"))).into_iter().filter(|p| p.is_file()).collect() } else { Vec::new() };
        out.push(Game {
            id: format!("spiel-prism-{}", file_id(&folder)),
            // „1.21.10 Fabric“ allein sagt im Startmenü niemandem etwas
            name: if name.to_lowercase().contains("minecraft") { name } else { format!("Minecraft {name}") },
            exec: with(start, &["--launch", &folder]),
            icon: format!("prism-{}", file_id(&folder)),
            art,
            launcher: super::PRISM,
            class: String::new(),
            keywords: "spiel prism".into(),
            category: "game".into(),
        });
    }
}

/// Verknüpfungen, die Launcher (Lutris, Bottles, itch …) und Installationen selbst anlegen
fn shortcuts(root: &Path, dir: &Path, out: &mut Vec<Game>) {
    for f in dirs(dir) {
        let stem = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        // Gibt es den Eintrag schon systemweit, steht er längst im Startmenü
        if f.extension().is_none_or(|x| x != "desktop") || root.join("usr/share/applications").join(format!("{stem}.desktop")).exists() {
            continue;
        }
        let Some(t) = text(&f) else { continue };
        let category = super::desktop_categories(&t).unwrap_or_default();
        if !category.split_whitespace().any(|c| c == "game") {
            continue;
        }
        let Some((name, exec, icon, keywords, class)) = super::desktop_entry(&t) else { continue };
        let argv = lucent_ui::argv::split(&exec);
        // Schon oben aus den Listen gelesen, oder das Spiel ist inzwischen weg. Große Nummern
        // gehören zu fremden Spielen, die in Steam nur eingetragen sind.
        let steam_id = argv.iter().find_map(|a| a.strip_prefix("steam://rungameid/"));
        let listed = steam_id.is_some_and(|i| i.parse::<u32>().is_ok()) || argv.iter().any(|a| a.starts_with("heroic://launch")) || exec.to_lowercase().contains("prismlauncher") && argv.iter().any(|a| a == "--launch" || a == "-l");
        if listed || argv.iter().any(|a| a.chars().any(char::is_control)) {
            continue;
        }
        let start: &[&str] = if argv[0].rsplit('/').next() == Some("steam") { &["/bin/lucent-box", "steam"] } else { &["/bin/lucent-box", "run", &argv[0]] };
        out.push(Game {
            id: file_id(&stem),
            name: clean(&name),
            exec: start.iter().map(|s| s.to_string()).chain(argv[1..].iter().cloned()).collect(),
            icon,
            art: Vec::new(),
            launcher: "",
            class: clean(&class),
            keywords: clean(&keywords),
            category,
        });
    }
}

/// Titelbild als Symbol: Quadrat aus der Mitte mit runden Ecken. Rechnet `rsvg-convert` ohne
/// Rechte; `None`, wenn es kein lesbares Bild ist.
pub fn cover(p: &Path) -> Option<Vec<u8>> {
    // rsvg-convert nimmt höchstens 10 MB in einem Attribut; Base64 braucht ein Drittel mehr
    let d = read(p, 7 << 20)?;
    let kind = match &d[..] {
        [0xFF, 0xD8, ..] => "jpeg",
        [0x89, b'P', b'N', b'G', ..] => "png",
        _ if d.get(8..12) == Some(b"WEBP") => "webp",
        _ => return None,
    };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128"><clipPath id="r"><rect x="4" y="4" width="120" height="120" rx="27"/></clipPath><image clip-path="url(#r)" x="4" y="4" width="120" height="120" preserveAspectRatio="xMidYMid slice" href="data:image/{kind};base64,{}"/></svg>"#,
        lucent_crypto::x509::b64(&d)
    );
    super::rsvg(svg.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(base: &Path, file: &str, text: &str) {
        let p = base.join(file);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn acf(id: &str, name: &str, state: &str, dir: &str) -> String {
        format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"name\"\t\t\"{name}\"\n\t\"StateFlags\"\t\t\"{state}\"\n\t\"installdir\"\t\t\"{dir}\"\n}}\n")
    }

    #[test]
    fn spiele_aller_launcher() {
        let base = std::env::temp_dir().join(format!("spiele-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (root, home, disk) = (base.join("root"), base.join("home"), base.join("platte"));
        for b in ["steam", "prismlauncher"] {
            put(&root, &format!("usr/bin/{b}"), "");
        }
        for id in [HEROIC, super::super::PRISM] {
            std::fs::create_dir_all(home.join(".local/share/flatpak/app").join(id)).unwrap();
        }
        // Steam mit einer zweiten Platte, Werkzeugen, halb Geladenem und Kaputtem
        let s = ".local/share/Steam/steamapps";
        put(&home, &format!("{s}/libraryfolders.vdf"), &format!("\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n", disk.display()));
        put(&home, &format!("{s}/appmanifest_10.acf"), &acf("10", "Das \\\"Spiel\\\"™", "6", "Spiel"));
        put(&disk, "steamapps/appmanifest_20.acf", &acf("20", "Proton Pulse", "4", "Pulse"));
        put(&home, &format!("{s}/appmanifest_30.acf"), &acf("30", "Proton 9.0", "4", "Proton 9.0"));
        put(&home, &format!("{s}/common/Proton 9.0/toolmanifest.vdf"), "");
        put(&home, &format!("{s}/appmanifest_40.acf"), &acf("40", "Lädt noch", "1026", "Neu"));
        put(&home, &format!("{s}/appmanifest_50.acf"), &acf("50; rm -rf", "Böse", "4", "x"));
        put(&home, &format!("{s}/appmanifest_60.acf"), "\"AppState\" { \"appid\"");
        put(&home, ".local/share/Steam/appcache/librarycache/10/abc/library_capsule.jpg", "kein Bild");
        // Heroic: Epic mit Zusatzinhalt, GOG mit Titel aus der Bibliothek, Amazon kaputt
        let h = ".var/app/com.heroicgameslauncher.hgl/config/heroic";
        put(&home, &format!("{h}/legendaryConfig/legendary/installed.json"), r#"{"Sugar":{"app_name":"Sugar","title":"Rocket League®","is_dlc":false},"Extra":{"app_name":"Extra","title":"Zusatz","is_dlc":true},"X":{"app_name":"a&b=c","title":"Böse"}}"#);
        put(&home, &format!("{h}/gog_store/installed.json"), r#"{"installed":[{"appName":"1207","platform":"windows"}]}"#);
        put(&home, &format!("{h}/store_cache/gog_library.json"), r#"{"games":[{"app_name":"1207","title":"Altes\nSpiel","art_square":"https://example.org/a"}]}"#);
        put(&home, &format!("{h}/nile_config/nile/installed.json"), "[{");
        // Prism in beiden Fassungen
        put(&home, ".local/share/PrismLauncher/instances/1.21.10 Fabric/instance.cfg", "[General]\niconKey=default\nname=1.21.10 Fabric\n");
        put(&home, ".local/share/PrismLauncher/instances/.tmp/instance.cfg", "name=halb\n");
        put(&home, ".var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher/instances/Fabulously Optimized/instance.cfg", "");
        // Verknüpfungen: nur Spiele, keine doppelten
        let entry = |name: &str, exec: &str, more: &str| format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n{more}\n");
        let d = ".local/share/applications";
        put(&home, &format!("{d}/net.lutris.x.desktop"), &entry("Altes Spiel", "env LUTRIS_SKIP_INIT=1 lutris \"lutris:rungameid/1 2\" %U", "Categories=Game;\nIcon=lutris_x"));
        put(&home, &format!("{d}/Das Spiel.desktop"), &entry("Das Spiel", "steam steam://rungameid/10", "Categories=Game;"));
        put(&home, &format!("{d}/Fremd.desktop"), &entry("Fremd", "steam steam://rungameid/12345678901234567890", "Categories=Game;"));
        put(&home, &format!("{d}/doppelt.desktop"), &entry("Doppelt", "doppelt", "Categories=Game;"));
        put(&root, "usr/share/applications/doppelt.desktop", "");
        put(&home, &format!("{d}/editor.desktop"), &entry("Editor", "editor", "Categories=Utility;"));

        let g = find(&root, &home);
        let line = |g: &Game| format!("{} | {} | {}", g.id, g.name, lucent_ui::argv::join(&g.exec));
        assert_eq!(
            g.iter().map(line).collect::<Vec<_>>(),
            [
                r#"spiel-steam-10 | Das "Spiel" | /bin/lucent-box steam steam://rungameid/10"#,
                "spiel-steam-20 | Proton Pulse | /bin/lucent-box steam steam://rungameid/20",
                r#"spiel-heroic-Sugar | Rocket League | /bin/lucent-box flathub starten com.heroicgameslauncher.hgl --no-gui heroic://launch?appName=Sugar&runner=legendary"#,
                "spiel-heroic-1207 | Altes Spiel | /bin/lucent-box flathub starten com.heroicgameslauncher.hgl --no-gui heroic://launch?appName=1207&runner=gog",
                r#"spiel-prism-1_21_10_Fabric | Minecraft 1.21.10 Fabric | /bin/lucent-box run prismlauncher --launch "1.21.10 Fabric""#,
                r#"spiel-prism-Fabulously_Optimized | Minecraft Fabulously Optimized | /bin/lucent-box flathub starten org.prismlauncher.PrismLauncher --launch "Fabulously Optimized""#,
                "Fremd | Fremd | /bin/lucent-box steam steam://rungameid/12345678901234567890",
                r#"net_lutris_x | Altes Spiel | /bin/lucent-box run env LUTRIS_SKIP_INIT=1 lutris "lutris:rungameid/1 2""#,
            ]
        );
        assert!(g[0].art.len() == 1 && cover(&g[0].art[0]).is_none(), "kaputtes Bild");
        // Launcher weg: Seine Spiele lassen sich nicht mehr starten
        std::fs::remove_file(root.join("usr/bin/steam")).unwrap();
        assert!(!find(&root, &home).iter().any(|g| g.id.starts_with("spiel-steam")));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Echte Launcher auf diesem PC ansehen: LUCENT_SPIELE=/home/NAME schreibt Liste und Symbole
    #[test]
    fn echte_spiele() {
        let Ok(home) = std::env::var("LUCENT_SPIELE") else { return };
        let out = std::env::temp_dir().join("spiele-echt");
        std::fs::create_dir_all(&out).unwrap();
        for g in find(Path::new("/"), Path::new(&home)) {
            println!("{g:?}");
            if let Some(d) = g.art.iter().find_map(|a| cover(a)) {
                std::fs::write(out.join(format!("{}.png", g.id)), d).unwrap();
            }
        }
    }
}
