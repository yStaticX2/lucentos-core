//! DER-Leser (ASN.1) für Zertifikate und Signaturen.

#[derive(Clone, Copy, Debug)]
pub struct Tlv<'a> {
    pub tag: u8,
    pub body: &'a [u8],
    /// Das ganze Element samt Kopf (für signierte Teile)
    pub raw: &'a [u8],
}

pub const SEQ: u8 = 0x30;
pub const SET: u8 = 0x31;
pub const INT: u8 = 0x02;
pub const BITS: u8 = 0x03;
pub const OCTETS: u8 = 0x04;
pub const NULL: u8 = 0x05;
pub const OID: u8 = 0x06;
pub const BOOL: u8 = 0x01;

/// Ein Element lesen; gibt es und den Rest zurück.
pub fn read(b: &[u8]) -> Option<(Tlv<'_>, &[u8])> {
    let tag = *b.first()?;
    if tag & 0x1f == 0x1f {
        return None; // mehrbytige Tags kommen in X.509 nicht vor
    }
    let first = *b.get(1)?;
    let (len, hdr) = if first < 0x80 {
        (first as usize, 2)
    } else {
        let n = (first & 0x7f) as usize;
        if n == 0 || n > 4 || b.len() < 2 + n {
            return None;
        }
        let mut l = 0usize;
        for x in &b[2..2 + n] {
            l = (l << 8) | *x as usize;
        }
        (l, 2 + n)
    };
    let end = hdr.checked_add(len)?;
    if end > b.len() {
        return None;
    }
    Some((Tlv { tag, body: &b[hdr..end], raw: &b[..end] }, &b[end..]))
}

/// Ein Element mit erwartetem Tag
pub fn expect(b: &[u8], tag: u8) -> Option<(Tlv<'_>, &[u8])> {
    let (t, rest) = read(b)?;
    (t.tag == tag).then_some((t, rest))
}

/// Alle Elemente in einem Körper
pub fn items(mut b: &[u8]) -> Option<Vec<Tlv<'_>>> {
    let mut v = Vec::new();
    while !b.is_empty() {
        let (t, rest) = read(b)?;
        v.push(t);
        b = rest;
    }
    Some(v)
}

/// Positive Ganzzahl ohne führende Nullen
pub fn uint(t: &Tlv) -> Option<Vec<u8>> {
    if t.tag != INT || t.body.is_empty() || t.body[0] & 0x80 != 0 {
        return None;
    }
    let mut b = t.body;
    while b.len() > 1 && b[0] == 0 {
        b = &b[1..];
    }
    Some(b.to_vec())
}

/// Bitfolge ohne ungenutzte Bits (Schlüssel, Signaturen)
pub fn bits(t: &Tlv) -> Option<Vec<u8>> {
    (t.tag == BITS && t.body.first() == Some(&0)).then(|| t.body[1..].to_vec())
}

/// ECDSA-Signatur SEQUENCE { r INTEGER, s INTEGER }
pub fn ecdsa_sig(b: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let (seq, rest) = expect(b, SEQ)?;
    if !rest.is_empty() {
        return None;
    }
    let it = items(seq.body)?;
    if it.len() != 2 {
        return None;
    }
    Some((uint(&it[0])?, uint(&it[1])?))
}

/// OID als Punkt-Text (z. B. "1.2.840.10045.2.1")
pub fn oid(t: &Tlv) -> String {
    let mut parts = Vec::new();
    let mut v = 0u64;
    for (i, b) in t.body.iter().enumerate() {
        v = (v << 7) | (*b & 0x7f) as u64;
        if b & 0x80 == 0 {
            if parts.is_empty() && i < t.body.len() {
                let first = (v / 40).min(2);
                parts.push(first);
                parts.push(v - first * 40);
            } else {
                parts.push(v);
            }
            v = 0;
        }
    }
    parts.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(".")
}
