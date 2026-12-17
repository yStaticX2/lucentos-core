//! SAE („Simultaneous Authentication of Equals“, WPA3-Personal) nach IEEE 802.11-2020 12.4,
//! Gruppe 19 (P-256), Passwort-Element per „Hunting and Pecking“.
//!
//! Ablauf: beide Seiten schicken ein Commit (Skalar + Element), daraus folgen KCK und PMK;
//! dann bestätigen beide mit einem Confirm (HMAC über beide Commits). Der PMK geht danach
//! in den gewohnten 4-Wege-Handshake.

use lucent_crypto::ec::Curve;
use lucent_crypto::sha2::{hmac, Sha256};

pub const GROUP: u16 = 19;

/// KDF-Hash-Length mit SHA-256 (IEEE 802.11 12.7.1.7.2)
pub fn kdf_sha256(key: &[u8], label: &[u8], context: &[u8], bits: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 1u16;
    while out.len() * 8 < bits {
        out.extend(hmac::<Sha256>(key, &[&i.to_le_bytes(), label, context, &(bits as u16).to_le_bytes()]));
        i += 1;
    }
    out.truncate(bits.div_ceil(8));
    out
}

type Point = (Vec<u8>, Vec<u8>);

pub struct Sae {
    c: Curve,
    pwe: Point,
    rand: Vec<u8>,
    pub scalar: Vec<u8>,
    pub element: Point,
    token: Option<Vec<u8>>,
    peer: Option<(Vec<u8>, Point)>,
    kck: Vec<u8>,
    pub pmk: [u8; 32],
    send_confirm: u16,
}

/// Zufallszahl in [2, n − 1]
fn rand_below(n: &[u8]) -> Vec<u8> {
    loop {
        let mut r = vec![0u8; n.len()];
        lucent_crypto::random(&mut r);
        let small = r[..r.len() - 1].iter().all(|&b| b == 0) && r[r.len() - 1] < 2;
        if r.as_slice() < n && !small {
            return r;
        }
    }
}

fn in_range(s: &[u8], n: &[u8]) -> bool {
    let one = s[..s.len() - 1].iter().all(|&b| b == 0) && s[s.len() - 1] <= 1;
    s < n && !one
}

impl Sae {
    /// Passwort-Element aus Passwort und beiden Adressen
    fn pwe(c: &Curve, pass: &[u8], a: [u8; 6], b: [u8; 6]) -> Option<Point> {
        let (hi, lo) = if a > b { (a, b) } else { (b, a) };
        let key = [hi, lo].concat();
        let p = c.prime();
        let mut found = None;
        // Immer alle 40 Runden rechnen, damit die Dauer nichts über das Passwort verrät
        for counter in 1..=40u8 {
            let seed = hmac::<Sha256>(&key, &[pass, &[counter]]);
            let x = kdf_sha256(&seed, b"SAE Hunting and Pecking", &p, 256);
            if x.as_slice() >= p.as_slice() {
                continue;
            }
            if let Some(y) = c.lift_x(&x) {
                if found.is_none() {
                    let odd = seed[31] & 1 == y[31] & 1;
                    found = Some((x, if odd { y } else { c.neg_y(&y) }));
                }
            }
        }
        found
    }

    pub fn new(pass: &[u8], own: [u8; 6], peer: [u8; 6]) -> Option<Sae> {
        let c = Curve::p256();
        let pwe = Self::pwe(&c, pass, own, peer)?;
        let n = c.order();
        loop {
            let rand = rand_below(&n);
            let mask = rand_below(&n);
            let scalar = c.scalar_add(&rand, &mask);
            if !in_range(&scalar, &n) {
                continue;
            }
            let (ex, ey) = c.scalar_mul(&mask, &pwe.0, &pwe.1)?;
            let element = (ex, c.neg_y(&ey));
            return Some(Sae { c, pwe, rand, scalar, element, token: None, peer: None, kck: Vec::new(), pmk: [0; 32], send_confirm: 0 });
        }
    }

    /// Inhalt des Commits (ohne Sequenznummer und Status)
    pub fn commit(&self) -> Vec<u8> {
        let mut b = GROUP.to_le_bytes().to_vec();
        if let Some(t) = &self.token {
            b.extend_from_slice(t);
        }
        b.extend_from_slice(&self.scalar);
        b.extend_from_slice(&self.element.0);
        b.extend_from_slice(&self.element.1);
        b
    }

    /// Zugangspunkt verlangt ein Anti-Clogging-Token (Status 76)
    pub fn set_token(&mut self, body: &[u8]) -> bool {
        if body.len() < 3 || u16::from_le_bytes([body[0], body[1]]) != GROUP {
            return false;
        }
        self.token = Some(body[2..].to_vec());
        true
    }

    /// Commit der Gegenseite: Schlüssel ableiten
    pub fn take_commit(&mut self, body: &[u8]) -> Result<(), &'static str> {
        if body.len() < 2 || u16::from_le_bytes([body[0], body[1]]) != GROUP {
            return Err("Gruppe nicht unterstützt");
        }
        if body.len() != 2 + 96 {
            return Err("Commit hat falsche Länge");
        }
        let s = body[2..34].to_vec();
        let e = (body[34..66].to_vec(), body[66..98].to_vec());
        let n = self.c.order();
        if !in_range(&s, &n) || !self.c.is_point(&e.0, &e.1) {
            return Err("ungültiges Commit");
        }
        if s == self.scalar && e == self.element {
            return Err("gespiegeltes Commit");
        }
        let t = self.c.scalar_mul(&s, &self.pwe.0, &self.pwe.1).ok_or("ungültiges Commit")?;
        let t = self.c.point_add((&t.0, &t.1), (&e.0, &e.1)).ok_or("ungültiges Commit")?;
        let k = self.c.scalar_mul(&self.rand, &t.0, &t.1).ok_or("ungültiges Commit")?;
        let keyseed = hmac::<Sha256>(&[0u8; 32], &[&k.0]);
        let ctx = self.c.scalar_add(&self.scalar, &s);
        let keys = kdf_sha256(&keyseed, b"SAE KCK and PMK", &ctx, 512);
        self.kck = keys[..32].to_vec();
        self.pmk.copy_from_slice(&keys[32..64]);
        self.peer = Some((s, e));
        Ok(())
    }

    fn cn(&self, sc: u16, s1: &[u8], e1: &Point, s2: &[u8], e2: &Point) -> Vec<u8> {
        hmac::<Sha256>(&self.kck, &[&sc.to_le_bytes(), s1, &e1.0, &e1.1, s2, &e2.0, &e2.1])
    }

    /// Unser Confirm (Inhalt ohne Sequenznummer und Status)
    pub fn confirm(&mut self) -> Vec<u8> {
        let Some((ps, pe)) = &self.peer else { return Vec::new() };
        self.send_confirm = self.send_confirm.saturating_add(1);
        let mut b = self.send_confirm.to_le_bytes().to_vec();
        b.extend(self.cn(self.send_confirm, &self.scalar, &self.element, ps, pe));
        b
    }

    /// Confirm der Gegenseite prüfen
    pub fn check_confirm(&self, body: &[u8]) -> bool {
        let Some((ps, pe)) = &self.peer else { return false };
        if body.len() != 34 {
            return false;
        }
        let sc = u16::from_le_bytes([body[0], body[1]]);
        lucent_crypto::ct_eq(&self.cn(sc, ps, pe, &self.scalar, &self.element), &body[2..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beide_seiten_einig() {
        let (a, b) = ([2, 0, 0, 0, 0, 1], [2, 0, 0, 0, 1, 0]);
        let mut sta = Sae::new(b"geheimes-passwort", a, b).unwrap();
        let mut ap = Sae::new(b"geheimes-passwort", b, a).unwrap();
        assert_eq!(sta.pwe, ap.pwe);
        sta.take_commit(&ap.commit()).unwrap();
        ap.take_commit(&sta.commit()).unwrap();
        assert_eq!(sta.pmk, ap.pmk);
        assert!(ap.check_confirm(&sta.confirm()));
        assert!(sta.check_confirm(&ap.confirm()));

        // Falsches Passwort: anderes Element, Confirm passt nicht
        let mut bad = Sae::new(b"falsch", b, a).unwrap();
        let mut sta = Sae::new(b"geheimes-passwort", a, b).unwrap();
        sta.take_commit(&bad.commit()).unwrap();
        bad.take_commit(&sta.commit()).unwrap();
        assert!(!sta.check_confirm(&bad.confirm()));
    }

    #[test]
    fn kdf_laenge() {
        assert_eq!(kdf_sha256(b"k", b"l", b"c", 384).len(), 48);
    }
}
