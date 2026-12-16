//! tar-Archive (ustar, pax, GNU-Langnamen) sicher entpacken.
//!
//! Sicher heißt: keine Pfade mit „..“, absolute Pfade werden relativ, und es wird nie
//! durch einen Symlink hindurch geschrieben (sonst könnte ein Archiv außerhalb des
//! Zielordners landen).

use std::collections::HashSet;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

fn bad(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("tar: {msg}"))
}

fn num(f: &[u8]) -> io::Result<u64> {
    if f.first().is_some_and(|b| b & 0x80 != 0) {
        // Base-256 (GNU) für große Werte
        let mut v = (f[0] & 0x7f) as u64;
        for b in &f[1..] {
            v = (v << 8) | *b as u64;
        }
        return Ok(v);
    }
    let s: String = f.iter().take_while(|b| **b != 0).map(|b| *b as char).collect();
    let s = s.trim();
    if s.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(s, 8).map_err(|_| bad(format!("ungültige Zahl {s:?}")))
}

fn text(f: &[u8]) -> String {
    let end = f.iter().position(|b| *b == 0).unwrap_or(f.len());
    String::from_utf8_lossy(&f[..end]).into_owned()
}

#[derive(Default, Debug)]
pub struct Stats {
    pub files: u64,
    pub dirs: u64,
    pub links: u64,
    pub bytes: u64,
    pub skipped: Vec<String>,
}

/// Pfad im Archiv in einen sicheren relativen Pfad wandeln (ohne die ersten `strip` Teile)
fn clean(p: &str, strip: usize) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    let mut n = 0;
    for c in Path::new(p).components() {
        match c {
            Component::Normal(x) => {
                if n >= strip {
                    out.push(x);
                }
                n += 1;
            }
            Component::ParentDir => return None,
            _ => {}
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

struct Safe {
    dest: PathBuf,
    ok: HashSet<PathBuf>,
}

impl Safe {
    /// Alle Elternordner anlegen und prüfen, dass keiner ein Symlink ist
    fn parent(&mut self, rel: &Path) -> io::Result<PathBuf> {
        let mut cur = self.dest.clone();
        let mut relp = PathBuf::new();
        if let Some(par) = rel.parent() {
            for c in par.components() {
                cur.push(c);
                relp.push(c);
                if self.ok.contains(&relp) {
                    continue;
                }
                match std::fs::symlink_metadata(&cur) {
                    Ok(m) if m.file_type().is_symlink() => return Err(bad(format!("{} führt durch einen Symlink", rel.display()))),
                    Ok(m) if m.is_dir() => {}
                    Ok(_) => return Err(bad(format!("{} ist keine Ordner", relp.display()))),
                    Err(_) => std::fs::create_dir(&cur)?,
                }
                self.ok.insert(relp.clone());
            }
        }
        Ok(self.dest.join(rel))
    }
}

/// Vorhandenes (außer Ordnern) entfernen, damit nichts durch alte Symlinks geschrieben wird
fn clear(p: &Path) {
    if let Ok(m) = std::fs::symlink_metadata(p) {
        if !m.is_dir() {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(unix)]
fn owner(p: &Path, uid: u64, gid: u64) {
    let _ = std::os::unix::fs::lchown(p, Some(uid as u32), Some(gid as u32));
}

#[cfg(unix)]
fn mode(p: &Path, m: u64) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode((m & 0o7777) as u32))
}

/// Archiv aus `r` nach `dest` entpacken. `owners`: Besitzer übernehmen (nur als root sinnvoll).
pub fn extract<R: Read>(mut r: R, dest: &Path, strip: usize, owners: bool, mut progress: impl FnMut(&Stats, &Path)) -> io::Result<Stats> {
    std::fs::create_dir_all(dest)?;
    let mut st = Stats::default();
    let mut safe = Safe { dest: dest.to_path_buf(), ok: HashSet::new() };
    let mut hdr = [0u8; 512];
    let (mut long_name, mut long_link): (Option<String>, Option<String>) = (None, None);
    let mut dirs: Vec<(PathBuf, u64)> = Vec::new();
    let mut zeros = 0;
    loop {
        if read_block(&mut r, &mut hdr)?.is_none() {
            break;
        }
        if hdr.iter().all(|b| *b == 0) {
            zeros += 1;
            if zeros == 2 {
                break;
            }
            continue;
        }
        zeros = 0;
        let sum: u64 = hdr.iter().enumerate().map(|(i, b)| if (148..156).contains(&i) { 32 } else { *b as u64 }).sum();
        if num(&hdr[148..156])? != sum {
            return Err(bad("Kopf-Prüfsumme falsch".into()));
        }
        let size = num(&hdr[124..136])?;
        let typ = hdr[156];
        let read_data = |r: &mut R| -> io::Result<Vec<u8>> {
            let mut d = vec![0u8; size as usize];
            r.read_exact(&mut d)?;
            skip(r, pad(size))?;
            Ok(d)
        };
        match typ {
            b'L' => {
                long_name = Some(text(&read_data(&mut r)?));
                continue;
            }
            b'K' => {
                long_link = Some(text(&read_data(&mut r)?));
                continue;
            }
            b'x' => {
                let d = read_data(&mut r)?;
                for (k, v) in pax(&d) {
                    match k.as_str() {
                        "path" => long_name = Some(v),
                        "linkpath" => long_link = Some(v),
                        _ => {}
                    }
                }
                continue;
            }
            b'g' => {
                read_data(&mut r)?;
                continue;
            }
            _ => {}
        }
        let name = long_name.take().unwrap_or_else(|| {
            let n = text(&hdr[0..100]);
            let prefix = if &hdr[257..262] == b"ustar" { text(&hdr[345..500]) } else { String::new() };
            if prefix.is_empty() { n } else { format!("{prefix}/{n}") }
        });
        let link = long_link.take().unwrap_or_else(|| text(&hdr[157..257]));
        let (m, uid, gid, mtime) = (num(&hdr[100..108])?, num(&hdr[108..116])?, num(&hdr[116..124])?, num(&hdr[136..148])?);
        let Some(rel) = clean(&name, strip) else {
            skip(&mut r, size + pad(size))?;
            continue;
        };
        let path = safe.parent(&rel)?;
        let ctx = |e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", rel.display()));
        match typ {
            b'0' | 0 | b'7' => {
                clear(&path);
                let mut f = std::fs::File::create(&path).map_err(ctx)?;
                let mut left = size;
                let mut buf = vec![0u8; 64 * 1024];
                while left > 0 {
                    let n = (left as usize).min(buf.len());
                    r.read_exact(&mut buf[..n])?;
                    io::Write::write_all(&mut f, &buf[..n])?;
                    left -= n as u64;
                }
                skip(&mut r, pad(size))?;
                let _ = f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime));
                drop(f);
                if owners {
                    owner(&path, uid, gid);
                }
                mode(&path, m).map_err(ctx)?;
                st.files += 1;
                st.bytes += size;
            }
            b'5' => {
                if !path.is_dir() {
                    clear(&path);
                    std::fs::create_dir(&path).map_err(ctx)?;
                }
                safe.ok.insert(rel.clone());
                if owners {
                    owner(&path, uid, gid);
                }
                dirs.push((path.clone(), m));
                st.dirs += 1;
                skip(&mut r, size + pad(size))?;
            }
            b'2' => {
                clear(&path);
                std::os::unix::fs::symlink(&link, &path).map_err(ctx)?;
                if owners {
                    owner(&path, uid, gid);
                }
                st.links += 1;
                skip(&mut r, size + pad(size))?;
            }
            b'1' => {
                let target = clean(&link, strip).ok_or_else(|| bad(format!("ungültiges Ziel {link}")))?;
                clear(&path);
                std::fs::hard_link(safe.parent(&target)?, &path).map_err(ctx)?;
                st.links += 1;
                skip(&mut r, size + pad(size))?;
            }
            _ => {
                st.skipped.push(format!("{} (Typ {})", rel.display(), typ as char));
                skip(&mut r, size + pad(size))?;
            }
        }
        progress(&st, &rel);
    }
    // Ordnerrechte zuletzt (ein schreibgeschützter Ordner würde sonst das Füllen verhindern)
    for (p, m) in dirs.iter().rev() {
        mode(p, *m)?;
    }
    Ok(st)
}

fn pad(size: u64) -> u64 {
    (512 - size % 512) % 512
}

fn skip<R: Read>(r: &mut R, n: u64) -> io::Result<()> {
    let got = io::copy(&mut r.take(n), &mut io::sink())?;
    if got != n {
        return Err(bad("Archiv endet mitten in einer Datei".into()));
    }
    Ok(())
}

fn read_block<R: Read>(r: &mut R, b: &mut [u8; 512]) -> io::Result<Option<()>> {
    let mut got = 0;
    while got < 512 {
        let n = r.read(&mut b[got..])?;
        if n == 0 {
            return if got == 0 { Ok(None) } else { Err(bad("Archiv endet mitten im Kopf".into())) };
        }
        got += n;
    }
    Ok(Some(()))
}

/// pax-Datensätze „LEN key=value\n“
fn pax(d: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < d.len() {
        let Some(sp) = d[i..].iter().position(|b| *b == b' ') else { break };
        let Ok(len) = std::str::from_utf8(&d[i..i + sp]).unwrap_or("").parse::<usize>() else { break };
        if len == 0 || i + len > d.len() {
            break;
        }
        let rec = &d[i + sp + 1..i + len];
        let rec = rec.strip_suffix(b"\n").unwrap_or(rec);
        if let Some(eq) = rec.iter().position(|b| *b == b'=') {
            out.push((String::from_utf8_lossy(&rec[..eq]).into_owned(), String::from_utf8_lossy(&rec[eq + 1..]).into_owned()));
        }
        i += len;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pfade() {
        assert_eq!(clean("root.x86_64/usr/bin", 1), Some(PathBuf::from("usr/bin")));
        assert_eq!(clean("/etc/passwd", 0), Some(PathBuf::from("etc/passwd")));
        assert_eq!(clean("a/../../x", 0), None);
        assert_eq!(clean("root.x86_64/", 1), None);
        assert_eq!(pax(b"20 path=abc/def.txt\n"), vec![("path".into(), "abc/def.txt".into())]);
    }
}
