//! X.509-Zertifikate lesen und Ketten bis zu einer vertrauenswürdigen Wurzel prüfen.

use crate::der::{self, Tlv, BITS, BOOL, INT, OCTETS, OID, SEQ};
use crate::ec::Curve;
use crate::rsa::{HashAlg, PublicKey};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SigAlg {
    RsaPkcs1(HashAlg),
    RsaPss(HashAlg),
    Ecdsa(HashAlg),
}

#[derive(Clone, Debug)]
pub enum Key {
    Rsa { n: Vec<u8>, e: Vec<u8> },
    Ec { curve: &'static str, point: Vec<u8> },
    Other,
}

pub struct Cert<'a> {
    pub raw: &'a [u8],
    pub tbs: &'a [u8],
    pub sig_alg: Option<SigAlg>,
    pub sig: Vec<u8>,
    pub issuer: &'a [u8],
    pub subject: &'a [u8],
    pub not_before: i64,
    pub not_after: i64,
    pub key: Key,
    pub ca: bool,
    pub dns: Vec<String>,
}

fn hash_oid(o: &str) -> Option<HashAlg> {
    Some(match o {
        "2.16.840.1.101.3.4.2.1" => HashAlg::Sha256,
        "2.16.840.1.101.3.4.2.2" => HashAlg::Sha384,
        "2.16.840.1.101.3.4.2.3" => HashAlg::Sha512,
        _ => return None,
    })
}

fn sig_alg(t: &Tlv) -> Option<SigAlg> {
    let it = der::items(t.body)?;
    let first = it.first()?;
    if first.tag != OID {
        return None;
    }
    Some(match der::oid(first).as_str() {
        "1.2.840.113549.1.1.11" => SigAlg::RsaPkcs1(HashAlg::Sha256),
        "1.2.840.113549.1.1.12" => SigAlg::RsaPkcs1(HashAlg::Sha384),
        "1.2.840.113549.1.1.13" => SigAlg::RsaPkcs1(HashAlg::Sha512),
        "1.2.840.10045.4.3.2" => SigAlg::Ecdsa(HashAlg::Sha256),
        "1.2.840.10045.4.3.3" => SigAlg::Ecdsa(HashAlg::Sha384),
        "1.2.840.10045.4.3.4" => SigAlg::Ecdsa(HashAlg::Sha512),
        "1.2.840.113549.1.1.10" => {
            // RSASSA-PSS-params { [0] hashAlgorithm, … }
            let p = der::items(it.get(1)?.body)?;
            let h0 = p.iter().find(|x| x.tag == 0xa0)?;
            let (alg, _) = der::expect(h0.body, SEQ)?;
            let ai = der::items(alg.body)?;
            SigAlg::RsaPss(hash_oid(&der::oid(ai.first()?))?)
        }
        _ => return None,
    })
}

/// UTCTime bzw. GeneralizedTime in Unix-Sekunden
fn time(t: &Tlv) -> Option<i64> {
    let s = std::str::from_utf8(t.body).ok()?;
    let s = s.strip_suffix('Z')?;
    let (year, rest) = match t.tag {
        0x17 => {
            let y: i64 = s.get(..2)?.parse().ok()?;
            (if y >= 50 { 1900 + y } else { 2000 + y }, s.get(2..)?)
        }
        0x18 => (s.get(..4)?.parse().ok()?, s.get(4..)?),
        _ => return None,
    };
    let n = |i: usize| -> Option<i64> { rest.get(i..i + 2)?.parse().ok() };
    let (mo, d, h, mi) = (n(0)?, n(2)?, n(4)?, n(6)?);
    let sec = n(8).unwrap_or(0);
    Some(days_from_civil(year, mo, d) * 86400 + h * 3600 + mi * 60 + sec)
}

/// Tage seit 1970-01-01 (Algorithmus von Howard Hinnant)
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn parse(raw: &[u8]) -> Option<Cert<'_>> {
    let (cert, _) = der::expect(raw, SEQ)?;
    let parts = der::items(cert.body)?;
    if parts.len() != 3 {
        return None;
    }
    let tbs = parts[0];
    let sig = der::bits(&parts[2])?;
    let outer_alg = sig_alg(&parts[1]);
    let mut f = der::items(tbs.body)?.into_iter().peekable();
    if f.peek()?.tag == 0xa0 {
        f.next();
    }
    let serial = f.next()?;
    if serial.tag != INT {
        return None;
    }
    let _inner_alg = f.next()?;
    let issuer = f.next()?;
    let validity = der::items(f.next()?.body)?;
    let subject = f.next()?;
    let spki = f.next()?;
    let mut c = Cert {
        raw: cert.raw,
        tbs: tbs.raw,
        sig_alg: outer_alg,
        sig,
        issuer: issuer.raw,
        subject: subject.raw,
        not_before: time(validity.first()?)?,
        not_after: time(validity.get(1)?)?,
        key: Key::Other,
        ca: false,
        dns: Vec::new(),
    };
    // Öffentlicher Schlüssel
    let sp = der::items(spki.body)?;
    let alg = der::items(sp.first()?.body)?;
    let key_bits = der::bits(sp.get(1)?)?;
    c.key = match der::oid(alg.first()?).as_str() {
        "1.2.840.113549.1.1.1" => {
            let (seq, _) = der::expect(&key_bits, SEQ)?;
            let ne = der::items(seq.body)?;
            Key::Rsa { n: der::uint(ne.first()?)?, e: der::uint(ne.get(1)?)? }
        }
        "1.2.840.10045.2.1" => match alg.get(1).filter(|t| t.tag == OID).map(der::oid).as_deref() {
            Some("1.2.840.10045.3.1.7") => Key::Ec { curve: "P-256", point: key_bits },
            Some("1.3.132.0.34") => Key::Ec { curve: "P-384", point: key_bits },
            _ => Key::Other,
        },
        _ => Key::Other,
    };
    // Erweiterungen
    for t in f {
        if t.tag != 0xa3 {
            continue;
        }
        let (exts, _) = der::expect(t.body, SEQ)?;
        for e in der::items(exts.body)? {
            let ei = der::items(e.body)?;
            let id = der::oid(ei.first()?);
            let val = ei.iter().find(|x| x.tag == OCTETS)?.body;
            match id.as_str() {
                "2.5.29.19" => {
                    let (bc, _) = der::expect(val, SEQ)?;
                    c.ca = der::items(bc.body)?.first().is_some_and(|b| b.tag == BOOL && b.body == [0xff]);
                }
                "2.5.29.17" => {
                    let (san, _) = der::expect(val, SEQ)?;
                    for n in der::items(san.body)? {
                        if n.tag == 0x82 {
                            c.dns.push(String::from_utf8_lossy(n.body).to_ascii_lowercase());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let _ = BITS;
    Some(c)
}

/// Signatur `sig` über `msg` mit dem Schlüssel `key` prüfen
pub fn verify_sig(key: &Key, alg: SigAlg, msg: &[u8], sig: &[u8]) -> bool {
    match (key, alg) {
        (Key::Rsa { n, e }, SigAlg::RsaPkcs1(h)) => PublicKey::new(n, e).is_some_and(|k| k.bits() >= 2048 && k.verify_pkcs1(h, &h.digest(&[msg]), sig)),
        (Key::Rsa { n, e }, SigAlg::RsaPss(h)) => PublicKey::new(n, e).is_some_and(|k| k.bits() >= 2048 && k.verify_pss(h, &h.digest(&[msg]), sig)),
        (Key::Ec { curve, point }, SigAlg::Ecdsa(h)) => {
            let c = if *curve == "P-256" { Curve::p256() } else { Curve::p384() };
            der::ecdsa_sig(sig).is_some_and(|(r, s)| c.verify(point, &h.digest(&[msg]), &r, &s))
        }
        _ => false,
    }
}

fn signed_by(cert: &Cert, issuer: &Cert) -> bool {
    cert.sig_alg.is_some_and(|a| verify_sig(&issuer.key, a, cert.tbs, &cert.sig))
}

/// Passt der Name zum Zertifikat? Platzhalter nur ganz links und für genau eine Stufe.
pub fn host_matches(cert: &Cert, host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    cert.dns.iter().any(|n| {
        if let Some(rest) = n.strip_prefix("*.") {
            host.split_once('.').is_some_and(|(first, tail)| !first.is_empty() && tail == rest)
        } else {
            *n == host
        }
    })
}

/// Vertrauenswürdige Wurzelzertifikate (DER)
pub struct Roots {
    pub certs: Vec<Vec<u8>>,
}

impl Roots {
    pub fn from_pem(text: &str) -> Roots {
        let mut certs = Vec::new();
        let mut cur: Option<String> = None;
        for line in text.lines() {
            let l = line.trim();
            if l == "-----BEGIN CERTIFICATE-----" {
                cur = Some(String::new());
            } else if l == "-----END CERTIFICATE-----" {
                if let Some(b) = cur.take().and_then(|s| base64(&s)) {
                    if parse(&b).is_some() {
                        certs.push(b);
                    }
                }
            } else if let Some(c) = cur.as_mut() {
                c.push_str(l);
            }
        }
        Roots { certs }
    }

    pub fn load(path: &str) -> Roots {
        Roots::from_pem(&std::fs::read_to_string(path).unwrap_or_default())
    }
}

/// Base64 schreiben (Gegenstück: [`base64`])
pub fn b64(d: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(d.len().div_ceil(3) * 4);
    for c in d.chunks(3) {
        let v = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= c.len() { T[(v >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

pub fn base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut n) = (0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((acc >> n) as u8);
        }
    }
    Some(out)
}

/// Kette prüfen: Blatt passt zum Namen, alle Glieder gültig, endet bei einer Wurzel.
pub fn verify_chain(chain: &[Vec<u8>], roots: &Roots, host: &str, now: i64) -> Result<(), String> {
    let leaf = chain.first().and_then(|c| parse(c)).ok_or("Zertifikat des Servers ist unlesbar")?;
    if !host_matches(&leaf, host) {
        let mut names = leaf.dns.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
        if leaf.dns.len() > 3 {
            names.push_str(", …");
        }
        return Err(format!("Zertifikat gilt nicht für {host} (sondern für {names})"));
    }
    let valid = |c: &Cert| c.not_before <= now && now <= c.not_after;
    if !valid(&leaf) {
        return Err("Zertifikat des Servers ist abgelaufen oder noch nicht gültig (Uhrzeit prüfen)".into());
    }
    let inter: Vec<Cert> = chain[1..].iter().filter_map(|c| parse(c)).collect();
    let mut cur = leaf;
    for _ in 0..8 {
        if roots.certs.iter().any(|r| r.as_slice() == cur.raw) {
            return Ok(());
        }
        for r in &roots.certs {
            if let Some(rc) = parse(r) {
                if rc.subject == cur.issuer && valid(&rc) && signed_by(&cur, &rc) {
                    return Ok(());
                }
            }
        }
        let next = inter.iter().position(|c| c.subject == cur.issuer && c.ca && valid(c) && signed_by(&cur, c));
        match next {
            Some(i) => cur = parse(inter[i].raw).unwrap(),
            None => return Err("Zertifikatskette endet nicht bei einer vertrauenswürdigen Stelle".into()),
        }
    }
    Err("Zertifikatskette zu lang".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datum_und_namen() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2026, 12, 16), 20803);
        assert_eq!(base64("aGFsbG8=").unwrap(), b"hallo");
        let c = Cert {
            raw: &[], tbs: &[], sig_alg: None, sig: vec![], issuer: &[], subject: &[], not_before: 0, not_after: 0,
            key: Key::Other, ca: false, dns: vec!["*.archlinux.org".into(), "archlinux.org".into()],
        };
        assert!(host_matches(&c, "aur.archlinux.org"));
        assert!(host_matches(&c, "ArchLinux.org"));
        assert!(!host_matches(&c, "a.b.archlinux.org"));
        assert!(!host_matches(&c, "evilarchlinux.org"));
    }
}
