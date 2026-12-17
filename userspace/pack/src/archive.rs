//! Archive für den Dateimanager entpacken: zip, gzip, tar (auch .tar.gz/.tgz/.tar.zst).
//!
//! Wie beim tar-Leser gilt: nichts landet außerhalb des Zielordners (keine „..“,
//! absolute Pfade werden relativ, nie durch einen Symlink hindurch schreiben).

use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

/// Höchstens so viel wird aus einem einzelnen Eintrag entpackt (Schutz vor „Zip-Bomben“).
const MAX_ENTRY: usize = 4 << 30;

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// Art eines Archivs nach dem Dateinamen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Zip,
    Tar,
    TarGz,
    TarZst,
    Gz,
}

pub fn kind(name: &str) -> Option<Kind> {
    let n = name.to_ascii_lowercase();
    Some(if n.ends_with(".zip") {
        Kind::Zip
    } else if n.ends_with(".tar.gz") || n.ends_with(".tgz") {
        Kind::TarGz
    } else if n.ends_with(".tar.zst") || n.ends_with(".tzst") {
        Kind::TarZst
    } else if n.ends_with(".tar") {
        Kind::Tar
    } else if n.ends_with(".gz") {
        Kind::Gz
    } else {
        return None;
    })
}

/// Formate, die erkannt, aber (noch) nicht entpackt werden
pub fn unsupported(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [".7z", ".rar", ".xz", ".bz2", ".lz", ".lzma"].iter().any(|e| n.ends_with(e))
}

/// Archiv `src` in einen neuen Ordner neben der Datei entpacken. Gibt den Ordner zurück.
pub fn unpack(src: &Path) -> io::Result<PathBuf> {
    let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("archiv").to_string();
    let k = kind(&name).ok_or_else(|| bad(format!("„{name}“ ist kein bekanntes Archiv")))?;
    let stem = strip_ext(&name);
    let parent = src.parent().unwrap_or(Path::new("."));
    let dest = free_name(parent, &stem);
    std::fs::create_dir_all(&dest)?;
    let r = (|| -> io::Result<()> {
        match k {
            Kind::Zip => unzip(&std::fs::read(src)?, &dest).map(|_| ()),
            Kind::Tar => crate::tar::extract(std::fs::File::open(src)?, &dest, 0, false, |_, _| {}).map(|_| ()),
            Kind::TarGz => {
                let data = gunzip(&std::fs::read(src)?)?;
                crate::tar::extract(&data[..], &dest, 0, false, |_, _| {}).map(|_| ())
            }
            Kind::TarZst => crate::tar::extract(crate::zstd::Decoder::new(std::fs::File::open(src)?), &dest, 0, false, |_, _| {}).map(|_| ()),
            Kind::Gz => {
                let data = gunzip(&std::fs::read(src)?)?;
                std::fs::write(dest.join(&stem), data)
            }
        }
    })();
    if let Err(e) = r {
        let _ = std::fs::remove_dir_all(&dest);
        return Err(e);
    }
    // Enthält das Archiv genau einen Ordner, diesen statt des Hüllordners verwenden
    let items: Vec<_> = std::fs::read_dir(&dest)?.flatten().collect();
    if items.len() == 1 && items[0].file_type().map(|t| t.is_dir()).unwrap_or(false) {
        let inner = items[0].path();
        let target = free_name(parent, &items[0].file_name().to_string_lossy());
        let tmp = parent.join(format!(".entpacken-{}", std::process::id()));
        std::fs::rename(&inner, &tmp)?;
        std::fs::remove_dir(&dest)?;
        std::fs::rename(&tmp, &target)?;
        return Ok(target);
    }
    Ok(dest)
}

fn strip_ext(name: &str) -> String {
    let l = name.to_ascii_lowercase();
    for e in [".tar.gz", ".tar.zst", ".tgz", ".tzst", ".tar", ".zip", ".gz"] {
        if l.ends_with(e) {
            return name[..name.len() - e.len()].to_string();
        }
    }
    name.to_string()
}

/// „name“, sonst „name 2“, „name 3“ …
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    (2..).map(|i| dir.join(format!("{name} {i}"))).find(|p| !p.exists()).unwrap()
}

/// Pfad aus dem Archiv sicher unter `dest` einordnen
fn safe_join(dest: &Path, name: &str) -> Option<PathBuf> {
    let mut out = dest.to_path_buf();
    let mut any = false;
    for c in Path::new(&name.replace('\\', "/")).components() {
        match c {
            Component::Normal(s) => {
                out.push(s);
                any = true;
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
            Component::ParentDir => return None,
        }
    }
    any.then_some(out)
}

/// Kein Teil des Weges unterhalb von `dest` darf ein Symlink sein
fn no_symlink(dest: &Path, p: &Path) -> bool {
    let mut cur = dest.to_path_buf();
    if let Ok(rest) = p.strip_prefix(dest) {
        for c in rest.components() {
            cur.push(c);
            if std::fs::symlink_metadata(&cur).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
                return false;
            }
        }
    }
    true
}

fn u16le(d: &[u8], o: usize) -> io::Result<usize> {
    d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).ok_or_else(|| bad("zip: abgeschnitten"))
}
fn u32le(d: &[u8], o: usize) -> io::Result<usize> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or_else(|| bad("zip: abgeschnitten"))
}

/// zip über das zentrale Verzeichnis entpacken (Methoden „stored“ und „deflate“)
pub fn unzip(d: &[u8], dest: &Path) -> io::Result<usize> {
    // Ende des zentralen Verzeichnisses suchen (Kommentar bis 64 KiB)
    let start = d.len().saturating_sub(22 + 65535);
    let eocd = (start..d.len().saturating_sub(21)).rev().find(|&i| d[i..i + 4] == [0x50, 0x4b, 0x05, 0x06]).ok_or_else(|| bad("zip: kein zentrales Verzeichnis"))?;
    let count = u16le(d, eocd + 10)?;
    let mut p = u32le(d, eocd + 16)?;
    let mut n = 0;
    for _ in 0..count {
        if d.get(p..p + 4) != Some(&[0x50, 0x4b, 0x01, 0x02]) {
            return Err(bad("zip: Verzeichnis beschädigt"));
        }
        let flags = u16le(d, p + 8)?;
        let method = u16le(d, p + 10)?;
        let csize = u32le(d, p + 20)?;
        let usize_ = u32le(d, p + 24)?;
        let (nl, el, cl) = (u16le(d, p + 28)?, u16le(d, p + 30)?, u16le(d, p + 32)?);
        let attr = u32le(d, p + 38)?;
        let local = u32le(d, p + 42)?;
        let raw = d.get(p + 46..p + 46 + nl).ok_or_else(|| bad("zip: Name fehlt"))?;
        let name = String::from_utf8_lossy(raw).into_owned();
        p += 46 + nl + el + cl;
        if flags & 1 != 0 {
            return Err(bad("verschlüsselte zip-Dateien werden nicht unterstützt"));
        }
        if csize == 0xffff_ffff || usize_ == 0xffff_ffff {
            return Err(bad("zip64 (Dateien über 4 GB) wird nicht unterstützt"));
        }
        let Some(out) = safe_join(dest, &name) else { continue };
        if !no_symlink(dest, &out) {
            return Err(bad(format!("zip: „{name}“ zeigt durch einen Symlink")));
        }
        if name.ends_with('/') {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        let (lnl, lel) = (u16le(d, local + 26)?, u16le(d, local + 28)?);
        let at = local + 30 + lnl + lel;
        let comp = d.get(at..at + csize).ok_or_else(|| bad("zip: Daten abgeschnitten"))?;
        let data = match method {
            0 => comp.to_vec(),
            8 => lucent_ui::inflate::inflate(comp, usize_.min(MAX_ENTRY)).ok_or_else(|| bad(format!("zip: „{name}“ ist beschädigt")))?,
            m => return Err(bad(format!("zip: Kompressionsart {m} wird nicht unterstützt"))),
        };
        if let Some(dir) = out.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&out, &data)?;
        // Ausführbar-Bit aus Unix-Rechten übernehmen
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = (attr >> 16) as u32 & 0o777;
            if mode & 0o111 != 0 {
                let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o755));
            }
        }
        n += 1;
    }
    Ok(n)
}

/// gzip-Hülle (RFC 1952) entfernen und entpacken
pub fn gunzip(d: &[u8]) -> io::Result<Vec<u8>> {
    if d.len() < 18 || d[0] != 0x1f || d[1] != 0x8b || d[2] != 8 {
        return Err(bad("keine gzip-Datei"));
    }
    let flg = d[3];
    let mut p = 10;
    if flg & 4 != 0 {
        p += 2 + u16le(d, p)?;
    }
    for bit in [8u8, 16] {
        if flg & bit != 0 {
            p += d.get(p..).and_then(|r| r.iter().position(|&b| b == 0)).ok_or_else(|| bad("gzip: Kopf beschädigt"))? + 1;
        }
    }
    if flg & 2 != 0 {
        p += 2;
    }
    let size = u32le(d, d.len() - 4)?;
    let body = d.get(p..d.len() - 8).ok_or_else(|| bad("gzip: abgeschnitten"))?;
    // ISIZE ist nur modulo 4 GiB: als Obergrenze großzügig nehmen
    let limit = if size == 0 { MAX_ENTRY } else { size.max(body.len() * 4).min(MAX_ENTRY) };
    lucent_ui::inflate::inflate(body, limit).ok_or_else(|| bad("gzip: Daten beschädigt"))
}

/// Für Leser, die keinen Slice haben
pub fn read_all(mut r: impl Read) -> io::Result<Vec<u8>> {
    let mut v = Vec::new();
    r.read_to_end(&mut v)?;
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pfade_bleiben_drin() {
        let d = Path::new("/ziel");
        assert_eq!(safe_join(d, "a/b.txt"), Some(PathBuf::from("/ziel/a/b.txt")));
        assert_eq!(safe_join(d, "/etc/passwd"), Some(PathBuf::from("/ziel/etc/passwd")));
        assert_eq!(safe_join(d, "../x"), None);
        assert_eq!(safe_join(d, "a/../../x"), None);
    }

    #[test]
    fn namen() {
        assert_eq!(kind("A.TAR.GZ"), Some(Kind::TarGz));
        assert_eq!(strip_ext("bilder.zip"), "bilder");
        assert_eq!(strip_ext("src.tar.zst"), "src");
        assert!(unsupported("x.7z"));
    }

    /// Echte Archive (mit zip/gzip vom System erzeugt) entpacken
    #[test]
    fn zip_und_gzip() {
        let base = std::env::temp_dir().join(format!("lucent-pack-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("q/ordner")).unwrap();
        let text = "Hallo LucentOS ".repeat(500);
        std::fs::write(base.join("q/ordner/a.txt"), &text).unwrap();
        std::fs::write(base.join("q/b.txt"), "klein").unwrap();
        let ok = std::process::Command::new("zip").current_dir(base.join("q")).args(["-qr", "../t.zip", "."]).status().map(|s| s.success()).unwrap_or(false);
        if ok {
            let out = unpack(&base.join("t.zip")).unwrap();
            assert_eq!(std::fs::read_to_string(out.join("ordner/a.txt")).unwrap(), text);
            assert_eq!(std::fs::read_to_string(out.join("b.txt")).unwrap(), "klein");
        }
        let ok = std::process::Command::new("tar").env("COPYFILE_DISABLE", "1").current_dir(&base).args(["czf", "t.tar.gz", "q"]).status().map(|s| s.success()).unwrap_or(false);
        if ok {
            // genau ein Ordner im Archiv → er selbst, ohne Hüllordner
            let out = unpack(&base.join("t.tar.gz")).unwrap();
            assert!(out.ends_with("q 2"), "{out:?}");
            assert_eq!(std::fs::read_to_string(out.join("ordner/a.txt")).unwrap(), text);
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}
