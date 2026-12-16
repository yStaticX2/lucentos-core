//! Uhrzeit aus dem Netz: eigener DNS-Auflöser (nur A-Einträge) und SNTP-Client (RFC 4330).
//!
//! Gestellt wird nur die Systemuhr, nicht die Hardware-Uhr – Windows erwartet dort bei
//! Dual-Boot die Ortszeit.

use std::time::{Duration, Instant};

pub const SERVER: &str = "pool.ntp.org";
const NTP_UNIX_OFFSET: u64 = 2_208_988_800;

#[repr(C)]
struct SockaddrIn {
    family: u16,
    port: u16,
    addr: [u8; 4],
    zero: [u8; 8],
}

/// Ein UDP-Datagramm senden und auf eine Antwort warten.
fn udp_exchange(ip: [u8; 4], port: u16, req: &[u8], timeout: Duration) -> Result<Vec<u8>, String> {
    let fd = lsys::socket(lsys::AF_INET, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC | lsys::SOCK_NONBLOCK, 0).map_err(|e| e.to_string())?;
    let r = (|| {
        let to = SockaddrIn { family: lsys::AF_INET as u16, port: port.to_be(), addr: ip, zero: [0; 8] };
        lsys::sendto_raw(fd, req, &to).map_err(|e| e.to_string())?;
        let until = Instant::now() + timeout;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("keine Antwort".to_string());
            }
            let mut p = [lsys::PollFd::new(fd)];
            let _ = lsys::poll(&mut p, left.as_millis() as i32);
            let mut buf = vec![0u8; 1500];
            if let Ok(n) = lsys::read(fd, &mut buf) {
                buf.truncate(n);
                return Ok(buf);
            }
        }
    })();
    lsys::close(fd);
    r
}

pub fn dns_query(name: &str, id: u16) -> Vec<u8> {
    let mut q = Vec::with_capacity(32);
    q.extend_from_slice(&id.to_be_bytes());
    q.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]); // Rekursion erwünscht, 1 Frage
    for label in name.split('.').filter(|l| !l.is_empty()) {
        q.push(label.len().min(63) as u8);
        q.extend_from_slice(&label.as_bytes()[..label.len().min(63)]);
    }
    q.extend_from_slice(&[0, 0, 1, 0, 1]); // Typ A, Klasse IN
    q
}

/// Name im DNS-Format überspringen (auch komprimierte Verweise).
fn skip_name(p: &[u8], mut i: usize) -> Option<usize> {
    loop {
        let len = *p.get(i)? as usize;
        if len == 0 {
            return Some(i + 1);
        }
        if len & 0xC0 == 0xC0 {
            return Some(i + 2);
        }
        i += 1 + len;
    }
}

/// Alle A-Einträge aus einer Antwort.
pub fn dns_parse(p: &[u8], id: u16) -> Result<Vec<[u8; 4]>, String> {
    if p.len() < 12 || u16::from_be_bytes([p[0], p[1]]) != id {
        return Err("falsche Antwort".into());
    }
    if p[3] & 0x0f != 0 {
        return Err(format!("DNS-Fehler {}", p[3] & 0x0f));
    }
    let qd = u16::from_be_bytes([p[4], p[5]]) as usize;
    let an = u16::from_be_bytes([p[6], p[7]]) as usize;
    let mut i = 12;
    for _ in 0..qd {
        i = skip_name(p, i).ok_or("kaputte Antwort")? + 4;
    }
    let mut out = Vec::new();
    for _ in 0..an {
        i = skip_name(p, i).ok_or("kaputte Antwort")?;
        let h = p.get(i..i + 10).ok_or("kaputte Antwort")?;
        let ty = u16::from_be_bytes([h[0], h[1]]);
        let len = u16::from_be_bytes([h[8], h[9]]) as usize;
        let data = p.get(i + 10..i + 10 + len).ok_or("kaputte Antwort")?;
        if ty == 1 && len == 4 {
            out.push([data[0], data[1], data[2], data[3]]);
        }
        i += 10 + len;
    }
    if out.is_empty() {
        return Err("keine Adresse".into());
    }
    Ok(out)
}

pub fn resolve(name: &str, dns: &[[u8; 4]]) -> Result<Vec<[u8; 4]>, String> {
    let mut last = "kein DNS-Server".to_string();
    for &server in dns {
        let id = (Instant::now().elapsed().subsec_nanos() as u16) ^ 0x4c55;
        match udp_exchange(server, 53, &dns_query(name, id), Duration::from_secs(3)).and_then(|r| dns_parse(&r, id)) {
            Ok(a) => return Ok(a),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Zeit aus einer SNTP-Antwort (Unix-Sekunden mit Bruchteil). `sent` = eigene Sendezeit.
pub fn parse_reply(p: &[u8]) -> Result<f64, String> {
    if p.len() < 48 {
        return Err("zu kurz".into());
    }
    let mode = p[0] & 7;
    let stratum = p[1];
    if mode != 4 || stratum == 0 || stratum > 15 {
        return Err("Server lehnt ab".into());
    }
    let secs = u32::from_be_bytes(p[40..44].try_into().unwrap()) as u64;
    let frac = u32::from_be_bytes(p[44..48].try_into().unwrap()) as f64 / 4_294_967_296.0;
    if secs < NTP_UNIX_OFFSET {
        return Err("ungültige Zeit".into());
    }
    Ok((secs - NTP_UNIX_OFFSET) as f64 + frac)
}

/// Uhr stellen. Gibt die Abweichung in Sekunden zurück.
pub fn sync(dns: &[[u8; 4]]) -> Result<f64, String> {
    let servers = resolve(SERVER, dns)?;
    let mut last = String::new();
    for ip in servers.into_iter().take(3) {
        let mut req = [0u8; 48];
        req[0] = 0x23; // Version 4, Client
        let t0 = Instant::now();
        let reply = match udp_exchange(ip, 123, &req, Duration::from_secs(3)) {
            Ok(r) => r,
            Err(e) => {
                last = e;
                continue;
            }
        };
        let rtt = t0.elapsed().as_secs_f64();
        let server_time = match parse_reply(&reply) {
            Ok(t) => t + rtt / 2.0,
            Err(e) => {
                last = e;
                continue;
            }
        };
        let now = lsys::clock_gettime(lsys::CLOCK_REALTIME);
        let local = now.sec as f64 + now.nsec as f64 / 1e9;
        let ts = lsys::Timespec { sec: server_time.floor() as i64, nsec: ((server_time.fract()) * 1e9) as i64 };
        lsys::clock_settime(lsys::CLOCK_REALTIME, &ts).map_err(|e| format!("Uhr stellen: {e}"))?;
        return Ok(server_time - local);
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dns_antwort_lesen() {
        let q = dns_query("pool.ntp.org", 0x1234);
        assert_eq!(&q[12..17], b"\x04pool");
        // Antwort: Frage wiederholen, zwei A-Einträge mit komprimiertem Namen
        let mut r = q.clone();
        r[2] = 0x81;
        r[3] = 0x80;
        r[7] = 2;
        for ip in [[1, 2, 3, 4], [5, 6, 7, 8]] {
            r.extend_from_slice(&[0xC0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
            r.extend_from_slice(&ip);
        }
        assert_eq!(dns_parse(&r, 0x1234).unwrap(), vec![[1, 2, 3, 4], [5, 6, 7, 8]]);
        assert!(dns_parse(&r, 0x9999).is_err());
    }

    #[test]
    fn ntp_zeit() {
        let mut p = [0u8; 48];
        p[0] = 0x24; // Server
        p[1] = 2;
        // 16.12.2026 00:00:00 UTC = 1797379200 Unix
        let ntp = 1_797_379_200u64 + NTP_UNIX_OFFSET;
        p[40..44].copy_from_slice(&(ntp as u32).to_be_bytes());
        p[44..48].copy_from_slice(&0x8000_0000u32.to_be_bytes());
        assert_eq!(parse_reply(&p).unwrap(), 1_797_379_200.5);
        p[1] = 0;
        assert!(parse_reply(&p).is_err(), "Kiss-o'-Death wird abgelehnt");
    }
}
