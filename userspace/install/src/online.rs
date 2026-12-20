//! Online-Updates aus einer GitHub-Vorabversion – auch aus einem privaten Repo, dann mit
//! einem Lesezugang (fein eingeschränkter Token, nur „Contents: read“).
//!
//! Die Vorabversion enthält `lucentos-update.txt` (build=…, version=…), das signierte
//! `lucentos-update.efi` und dessen Signatur. Neu ist ein Update, wenn seine Build-Nummer
//! größer ist als BUILD_ID in /etc/os-release. Die Signatur prüft danach `update::apply`.

use crate::{die, read_trim, step};
use std::io::Read;
use std::path::Path;

/// Voreinstellung aus dem Image
const SOURCE: &str = "/etc/lucent/update-source";
/// Ergebnis der letzten Prüfung (für Desktop und Einstellungen lesbar)
pub const STATUS: &str = "/run/lucent/update";

fn store_dir() -> &'static str {
    if Path::new("/data/system").is_dir() { "/data/system" } else { "/run/lucent" }
}

fn token_file() -> String {
    format!("{}/update-token", store_dir())
}

fn source_file() -> String {
    format!("{}/update-source", store_dir())
}

pub fn source() -> String {
    let own = read_trim(&source_file());
    if own.is_empty() { read_trim(SOURCE) } else { own }
}

pub fn has_token() -> bool {
    !read_trim(&token_file()).is_empty()
}

fn headers(accept: &'static str) -> Vec<(String, String)> {
    let mut h = vec![("Accept".to_string(), accept.to_string()), ("X-GitHub-Api-Version".to_string(), "2022-11-28".to_string())];
    let t = read_trim(&token_file());
    if !t.is_empty() && !ANON.load(std::sync::atomic::Ordering::Relaxed) {
        h.push(("Authorization".to_string(), format!("Bearer {t}")));
    }
    h
}

fn roots() -> lucent_crypto::x509::Roots {
    lucent_crypto::x509::Roots::load(lucent_fetch::ROOTS)
}

/// Ohne Token anfragen (öffentliches Repo, Token abgelaufen oder zurückgezogen)
static ANON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn get_text(url: &str) -> Result<String, String> {
    match get_text_once(url) {
        // Abgelehnter Token: öffentliches Repo geht auch ohne – dann den alten Token löschen
        Err(e) if e.contains("Lesezugang prüfen") && e.contains(" 401 ") && !ANON.load(std::sync::atomic::Ordering::Relaxed) => {
            ANON.store(true, std::sync::atomic::Ordering::Relaxed);
            let r = get_text_once(url);
            if r.is_ok() {
                let _ = std::fs::remove_file(token_file());
            } else {
                ANON.store(false, std::sync::atomic::Ordering::Relaxed);
            }
            r.map_err(|_| e)
        }
        r => r,
    }
}

fn get_text_once(url: &str) -> Result<String, String> {
    let h = headers("application/vnd.github+json");
    let hr: Vec<(&str, &str)> = h.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let (_, body) = lucent_fetch::get_with(url, &roots(), &hr).map_err(|e| {
        if e.contains(" 404 ") || e.contains(" 401 ") || e.contains(" 403 ") {
            if has_token() { format!("kein Zugriff auf die Updates – Lesezugang prüfen ({e})") } else { "kein Zugriff auf die Updates – zuerst den Lesezugang eintragen".to_string() }
        } else {
            e
        }
    })?;
    let mut s = String::new();
    body.take(4 << 20).read_to_string(&mut s).map_err(|e| e.to_string())?;
    Ok(s)
}

fn get_asset(url: &str, path: &str) -> Result<u64, String> {
    let h = headers("application/octet-stream");
    let hr: Vec<(&str, &str)> = h.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    lucent_fetch::download_with(url, path, &roots(), &hr, crate::progress())
}

/// Dateien der Vorabversion: (Name, API-Adresse zum Herunterladen)
pub fn parse_assets(json: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = json;
    while let Some(i) = rest.find("\"url\"") {
        rest = &rest[i + 5..];
        let Some(q) = rest.find('"') else { break };
        let after = &rest[q + 1..];
        let Some(end) = after.find('"') else { break };
        let url = &after[..end];
        rest = &after[end..];
        if !url.contains("/releases/assets/") {
            continue;
        }
        let Some(n) = rest.find("\"name\"") else { break };
        let after = &rest[n + 6..];
        let Some(q) = after.find('"') else { break };
        let name_part = &after[q + 1..];
        let Some(end) = name_part.find('"') else { break };
        out.push((name_part[..end].to_string(), url.to_string()));
    }
    out
}

fn field(text: &str, key: &str) -> String {
    text.lines().find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix('='))).unwrap_or("").trim().trim_matches('"').to_string()
}

pub fn local_build() -> String {
    field(&std::fs::read_to_string("/etc/os-release").unwrap_or_default(), "BUILD_ID")
}

pub struct Offer {
    pub build: String,
    pub version: String,
    efi: String,
    sig: String,
}

impl Offer {
    pub fn is_newer(&self) -> bool {
        let l = local_build();
        self.build.len() == 12 && self.build.chars().all(|c| c.is_ascii_digit()) && (l.is_empty() || self.build > l)
    }
}

/// Was liegt online bereit?
pub fn offer() -> Result<Offer, String> {
    let src = source();
    if src.is_empty() {
        return Err("keine Update-Quelle eingestellt".into());
    }
    let assets = parse_assets(&get_text(&src)?);
    let find = |n: &str| assets.iter().find(|a| a.0 == n).map(|a| a.1.clone()).ok_or_else(|| format!("„{n}“ fehlt in der Vorabversion"));
    let (txt, efi, sig) = (find(crate::update::INFO)?, find(crate::update::FILE)?, find(&format!("{}.sig", crate::update::FILE))?);
    let tmp = format!("{}/update-info", crate::WORK);
    let _ = std::fs::create_dir_all(crate::WORK);
    get_asset(&txt, &tmp)?;
    let info = std::fs::read_to_string(&tmp).unwrap_or_default();
    let _ = std::fs::remove_file(&tmp);
    Ok(Offer { build: field(&info, "build"), version: field(&info, "version"), efi, sig })
}

/// Prüfen und das Ergebnis in /run/lucent/update ablegen
pub fn check(quiet: bool) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut t = format!("geprueft={now}\nlokal={}\n", local_build());
    let mut code = 0;
    match offer() {
        Ok(o) if o.is_newer() => {
            t.push_str(&format!("stand=neu\nbuild={}\nversion={}\n", o.build, o.version));
            if !quiet {
                println!("neu: {} ({})", o.version, o.build);
            }
        }
        Ok(o) => {
            t.push_str(&format!("stand=aktuell\nbuild={}\nversion={}\n", o.build, o.version));
            if !quiet {
                println!("aktuell ({})", o.build);
            }
        }
        Err(e) => {
            t.push_str(&format!("stand=fehler\nfehler={e}\n"));
            if !quiet {
                eprintln!("lucent-install: {e}");
            }
            code = 1;
        }
    }
    // Nach dem Lesezugang nur fragen, wenn es ohne ihn nicht geht
    if !has_token() && code != 0 {
        t.push_str("zugang=nein\n");
    }
    crate::klog(&format!("Update-Prüfung: {}", t.lines().filter(|l| l.starts_with("stand=") || l.starts_with("fehler=") || l.starts_with("build=")).collect::<Vec<_>>().join(" ")));
    let _ = std::fs::create_dir_all("/run/lucent");
    let tmp = format!("{STATUS}.neu");
    if std::fs::write(&tmp, t).is_ok() {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644));
        let _ = std::fs::rename(&tmp, STATUS);
    }
    std::process::exit(code);
}

/// Neues Update herunterladen: (Kernel, Signatur)
pub fn download() -> (Vec<u8>, Vec<u8>) {
    step("Nach Updates suchen");
    let o = offer().unwrap_or_else(|e| die(&e));
    if !o.is_newer() {
        die(&format!("VitreOS ist aktuell ({})", local_build()));
    }
    step(&format!("Update herunterladen ({})", o.version));
    let dir = format!("{}/laden", crate::WORK);
    let _ = std::fs::create_dir_all(&dir);
    let (f, s) = (format!("{dir}/u.efi"), format!("{dir}/u.sig"));
    get_asset(&o.efi, &f).unwrap_or_else(|e| die(&format!("Download: {e}")));
    get_asset(&o.sig, &s).unwrap_or_else(|e| die(&format!("Signatur: {e}")));
    let r = (std::fs::read(&f).unwrap_or_default(), std::fs::read(&s).unwrap_or_default());
    let _ = std::fs::remove_dir_all(&dir);
    r
}

/// Lesezugang speichern (leer = löschen); nur root kann ihn lesen
pub fn set_token(t: &str) {
    let t = t.trim();
    if !t.is_empty() && (t.len() < 20 || t.len() > 255 || !t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
        die("das sieht nicht nach einem GitHub-Token aus (github_pat_… oder ghp_…)");
    }
    write_private(&token_file(), t);
    crate::klog(if t.is_empty() { "Lesezugang gelöscht" } else { "Lesezugang gespeichert" });
}

/// Lesezugang von einem USB-Stick (Datei „lucentos-zugang.txt“ auf FAT32)
pub fn token_from_stick() -> String {
    step("Lesezugang auf USB-Sticks suchen");
    let src = format!("{}/stick", crate::WORK);
    let mut names: Vec<String> = std::fs::read_dir("/sys/class/block").into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    for n in names {
        if !Path::new(&format!("/sys/class/block/{n}/partition")).exists() || crate::is_mounted(&src) {
            continue;
        }
        let _ = std::fs::create_dir_all(&src);
        if lsys::mount(&format!("/dev/{n}"), &src, "vfat", lsys::MS_RDONLY, "").is_err() {
            continue;
        }
        let t = std::fs::read_to_string(format!("{src}/{TOKEN_FILE}")).ok();
        crate::umount(&src);
        if let Some(t) = t {
            // Nur die erste Zeile (Editoren hängen gern etwas an)
            return t.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
        }
    }
    die(&format!("kein „{TOKEN_FILE}“ auf einem USB-Stick (FAT32) gefunden"));
}

pub const TOKEN_FILE: &str = "lucentos-zugang.txt";

/// Eigene Update-Quelle (leer = Voreinstellung)
pub fn set_source(u: &str) {
    let u = u.trim();
    if !u.is_empty() && !(u.starts_with("https://") || u.starts_with("http://")) {
        die("Quelle muss mit https:// beginnen");
    }
    write_private(&source_file(), u);
}

fn write_private(path: &str, text: &str) {
    if text.is_empty() {
        let _ = std::fs::remove_file(path);
        return;
    }
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = format!("{path}.neu");
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp).unwrap_or_else(|e| die(&format!("{path}: {e}")));
    if f.write_all(format!("{text}\n").as_bytes()).is_err() || std::fs::rename(&tmp, path).is_err() {
        die(&format!("{path} lässt sich nicht schreiben"));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dateien_finden() {
        let j = r#"{"url":"https://api.github.com/repos/a/b/releases/1","assets":[{"url":"https://api.github.com/repos/a/b/releases/assets/11","id":11,"name":"lucentos-update.txt","label":""},{"url":"https://api.github.com/repos/a/b/releases/assets/12","id":12,"name":"lucentos-update.efi"}]}"#;
        let a = super::parse_assets(j);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0], ("lucentos-update.txt".into(), "https://api.github.com/repos/a/b/releases/assets/11".into()));
        assert_eq!(a[1].0, "lucentos-update.efi");
    }
}
