//! HTTP/1.1-Client über eigenes TLS 1.3: Weiterleitungen, chunked, Längenprüfung.

use lucent_crypto::tls::Tls;
use lucent_crypto::x509::Roots;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

pub const ROOTS: &str = "/etc/ssl/certs.pem";

#[derive(Debug, Clone, PartialEq)]
pub struct Url {
    pub https: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl Url {
    pub fn parse(s: &str) -> Result<Url, String> {
        let (https, rest) = if let Some(r) = s.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = s.strip_prefix("http://") {
            (false, r)
        } else {
            return Err(format!("„{s}“ ist keine http(s)-Adresse"));
        };
        let (hostport, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let (host, port) = match hostport.rsplit_once(':') {
            Some((h, p)) if !h.contains(']') || p.chars().all(|c| c.is_ascii_digit()) => (h, p.parse().map_err(|_| format!("ungültiger Port in {s}"))?),
            _ => (hostport, if https { 443 } else { 80 }),
        };
        if host.is_empty() {
            return Err(format!("kein Rechnername in {s}"));
        }
        Ok(Url { https, host: host.to_ascii_lowercase(), port, path: path.to_string() })
    }

    /// Weiterleitungsziel (absolut oder relativ) auflösen
    pub fn join(&self, loc: &str) -> Result<Url, String> {
        if loc.starts_with("http://") || loc.starts_with("https://") {
            return Url::parse(loc);
        }
        let mut u = self.clone();
        if let Some(p) = loc.strip_prefix("//") {
            return Url::parse(&format!("{}://{p}", if self.https { "https" } else { "http" }));
        }
        u.path = if loc.starts_with('/') {
            loc.to_string()
        } else {
            let base = &self.path[..self.path.rfind('/').map(|i| i + 1).unwrap_or(0)];
            format!("{base}{loc}")
        };
        Ok(u)
    }
}

enum Conn {
    Plain(TcpStream),
    Tls(Box<Tls<TcpStream>>),
}

impl Read for Conn {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        match self {
            Conn::Plain(s) => s.read(b),
            Conn::Tls(t) => t.read(b),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        match self {
            Conn::Plain(s) => s.write(b),
            Conn::Tls(t) => t.write(b),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Conn::Plain(s) => s.flush(),
            Conn::Tls(t) => t.flush(),
        }
    }
}

fn connect(u: &Url, roots: &Roots) -> Result<Conn, String> {
    let mut addrs: Vec<_> = (u.host.as_str(), u.port).to_socket_addrs().map_err(|e| format!("{}: Name nicht gefunden ({e})", u.host))?.collect();
    addrs.sort_by_key(|a| !a.is_ipv4()); // erst IPv4 (lucent-net spricht noch kein IPv6)
    let mut last = String::from("keine Adresse");
    for a in addrs {
        match TcpStream::connect_timeout(&a, Duration::from_secs(10)) {
            Ok(s) => {
                let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
                let _ = s.set_nodelay(true);
                if !u.https {
                    return Ok(Conn::Plain(s));
                }
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
                return Tls::connect(s, &u.host, roots, now).map(|t| Conn::Tls(Box::new(t))).map_err(|e| format!("{}: {e}", u.host));
            }
            Err(e) => last = format!("{a}: {e}"),
        }
    }
    Err(format!("{}: keine Verbindung ({last})", u.host))
}

/// Antwortkörper: liest genau so viel, wie der Server angekündigt hat
pub struct Body {
    r: BufReader<Conn>,
    mode: Mode,
    pub len: Option<u64>,
}

enum Mode {
    Len(u64),
    Chunked(u64, bool),
    Eof,
}

impl Read for Body {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        match &mut self.mode {
            Mode::Len(0) => Ok(0),
            Mode::Len(left) => {
                let n = (*left).min(out.len() as u64) as usize;
                let got = self.r.read(&mut out[..n])?;
                if got == 0 {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "Verbindung vorzeitig beendet"));
                }
                *left -= got as u64;
                Ok(got)
            }
            Mode::Eof => self.r.read(out),
            Mode::Chunked(left, done) => {
                if *done {
                    return Ok(0);
                }
                if *left == 0 {
                    let mut line = String::new();
                    self.r.read_line(&mut line)?;
                    let size = line.trim().split(';').next().unwrap_or("");
                    let size = u64::from_str_radix(size, 16).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "kaputte Blocklänge"))?;
                    if size == 0 {
                        loop {
                            line.clear();
                            if self.r.read_line(&mut line)? == 0 || line.trim().is_empty() {
                                break;
                            }
                        }
                        *done = true;
                        return Ok(0);
                    }
                    *left = size;
                }
                let n = (*left).min(out.len() as u64) as usize;
                let got = self.r.read(&mut out[..n])?;
                if got == 0 {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "Verbindung vorzeitig beendet"));
                }
                *left -= got as u64;
                if *left == 0 {
                    let mut crlf = [0u8; 2];
                    self.r.read_exact(&mut crlf)?;
                }
                Ok(got)
            }
        }
    }
}

/// GET mit bis zu 10 Weiterleitungen. Liefert die endgültige Adresse und den Körper.
pub fn get(url: &str, roots: &Roots) -> Result<(Url, Body), String> {
    get_with(url, roots, &[])
}

/// GET mit eigenen Kopfzeilen (z. B. Zugangsschlüssel). Sie gehen nur an den ersten Rechner:
/// bei einer Weiterleitung auf einen anderen Rechner werden sie weggelassen.
pub fn get_with(url: &str, roots: &Roots, headers: &[(&str, &str)]) -> Result<(Url, Body), String> {
    let mut u = Url::parse(url)?;
    let first = (u.host.clone(), u.port, u.https);
    for _ in 0..10 {
        let mut c = connect(&u, roots)?;
        let host = if (u.https && u.port == 443) || (!u.https && u.port == 80) { u.host.clone() } else { format!("{}:{}", u.host, u.port) };
        let mut extra = String::new();
        let mut accept = "*/*";
        let mut agent = "lucent-fetch/0.1";
        // Programmkennung gilt auch nach Weiterleitungen (enthält nichts Geheimes)
        for (k, v) in headers {
            if k.eq_ignore_ascii_case("user-agent") {
                agent = v;
            }
        }
        if (u.host.clone(), u.port, u.https) == first {
            for (k, v) in headers {
                if k.eq_ignore_ascii_case("user-agent") {
                    continue;
                }
                if k.eq_ignore_ascii_case("accept") {
                    accept = v;
                } else {
                    extra.push_str(&format!("{k}: {v}\r\n"));
                }
            }
        }
        write!(c, "GET {} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: {agent}\r\nAccept: {accept}\r\n{extra}Connection: close\r\n\r\n", u.path).map_err(|e| e.to_string())?;
        let mut r = BufReader::with_capacity(64 * 1024, c);
        let mut line = String::new();
        r.read_line(&mut line).map_err(|e| format!("{}: {e}", u.host))?;
        let status: u16 = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).ok_or_else(|| format!("{}: keine HTTP-Antwort", u.host))?;
        let (mut len, mut chunked, mut location) = (None, false, None);
        loop {
            line.clear();
            if r.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
                return Err("Antwort endet in den Kopfzeilen".into());
            }
            let l = line.trim_end();
            if l.is_empty() {
                break;
            }
            if let Some((k, v)) = l.split_once(':') {
                let v = v.trim();
                match k.to_ascii_lowercase().as_str() {
                    "content-length" => len = v.parse::<u64>().ok(),
                    "transfer-encoding" => chunked = v.to_ascii_lowercase().contains("chunked"),
                    "location" => location = Some(v.to_string()),
                    _ => {}
                }
            }
        }
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = location.ok_or("Weiterleitung ohne Ziel")?;
            u = u.join(&loc)?;
            continue;
        }
        if !(200..300).contains(&status) {
            return Err(format!("Server antwortet mit {status} für {}{}", u.host, u.path));
        }
        let mode = if chunked {
            Mode::Chunked(0, false)
        } else if let Some(n) = len {
            Mode::Len(n)
        } else {
            Mode::Eof
        };
        return Ok((u, Body { r, mode, len: if chunked { None } else { len } }));
    }
    Err("zu viele Weiterleitungen".into())
}

/// POST ohne Weiterleitungen (für Programmschnittstellen). Bei einem Fehlerstatus kommt
/// `Err((status, Antworttext))` zurück, damit der Aufrufer die Meldung des Servers zeigen kann.
pub fn post(url: &str, roots: &Roots, headers: &[(&str, &str)], body: &[u8]) -> Result<Body, (u16, String)> {
    let u = Url::parse(url).map_err(|e| (0, e))?;
    let mut c = connect(&u, roots).map_err(|e| (0, e))?;
    let mut head = format!("POST {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: lucent-fetch/0.1\r\nContent-Length: {}\r\nConnection: close\r\n", u.path, u.host, body.len());
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    c.write_all(head.as_bytes()).and_then(|_| c.write_all(body)).and_then(|_| c.flush()).map_err(|e| (0, e.to_string()))?;
    let mut r = BufReader::with_capacity(16 * 1024, c);
    let mut line = String::new();
    r.read_line(&mut line).map_err(|e| (0, format!("{}: {e}", u.host)))?;
    let status: u16 = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).ok_or((0, format!("{}: keine HTTP-Antwort", u.host)))?;
    let (mut len, mut chunked) = (None, false);
    loop {
        line.clear();
        if r.read_line(&mut line).map_err(|e| (0, e.to_string()))? == 0 {
            return Err((0, "Antwort endet in den Kopfzeilen".into()));
        }
        let l = line.trim_end();
        if l.is_empty() {
            break;
        }
        if let Some((k, v)) = l.split_once(':') {
            let v = v.trim();
            match k.to_ascii_lowercase().as_str() {
                "content-length" => len = v.parse::<u64>().ok(),
                "transfer-encoding" => chunked = v.to_ascii_lowercase().contains("chunked"),
                _ => {}
            }
        }
    }
    let mode = if chunked {
        Mode::Chunked(0, false)
    } else if let Some(n) = len {
        Mode::Len(n)
    } else {
        Mode::Eof
    };
    let mut b = Body { r, mode, len: if chunked { None } else { len } };
    if !(200..300).contains(&status) {
        let mut text = String::new();
        let _ = b.by_ref().take(64 * 1024).read_to_string(&mut text);
        return Err((status, text));
    }
    Ok(b)
}

/// Eine Zeile aus dem Körper lesen (für Server-Sent Events). None am Ende.
impl Body {
    pub fn read_line(&mut self, out: &mut String) -> io::Result<bool> {
        out.clear();
        let mut bytes = Vec::new();
        let mut one = [0u8; 1];
        loop {
            match self.read(&mut one)? {
                0 => {
                    *out = String::from_utf8_lossy(&bytes).into_owned();
                    return Ok(!bytes.is_empty());
                }
                _ if one[0] == b'\n' => break,
                _ => bytes.push(one[0]),
            }
        }
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
        *out = String::from_utf8_lossy(&bytes).into_owned();
        Ok(true)
    }
}

/// Herunterladen in eine Datei (erst unter .part, dann umbenannt).
pub fn download(url: &str, path: &str, roots: &Roots, progress: impl FnMut(u64, Option<u64>)) -> Result<u64, String> {
    download_with(url, path, roots, &[], progress)
}

pub fn download_with(url: &str, path: &str, roots: &Roots, headers: &[(&str, &str)], mut progress: impl FnMut(u64, Option<u64>)) -> Result<u64, String> {
    let (_, mut body) = get_with(url, roots, headers)?;
    let part = format!("{path}.part");
    let mut f = std::fs::File::create(&part).map_err(|e| format!("{part}: {e}"))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = body.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n]).map_err(|e| format!("{part}: {e}"))?;
        total += n as u64;
        progress(total, body.len);
    }
    if let Some(l) = body.len {
        if l != total {
            return Err(format!("unvollständig: {total} von {l} Bytes"));
        }
    }
    f.sync_all().ok();
    std::fs::rename(&part, path).map_err(|e| e.to_string())?;
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adressen() {
        let u = Url::parse("https://geo.mirror.pkgbuild.com/iso/latest/").unwrap();
        assert_eq!((u.https, u.host.as_str(), u.port, u.path.as_str()), (true, "geo.mirror.pkgbuild.com", 443, "/iso/latest/"));
        assert_eq!(Url::parse("http://x:8080").unwrap().port, 8080);
        assert_eq!(u.join("archlinux.tar.zst").unwrap().path, "/iso/latest/archlinux.tar.zst");
        assert_eq!(u.join("/a").unwrap().path, "/a");
        assert_eq!(u.join("http://y/b").unwrap().host, "y");
        assert!(Url::parse("ftp://x").is_err());
    }
}
