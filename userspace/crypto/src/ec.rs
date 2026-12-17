//! ECDSA-Prüfung auf den NIST-Kurven P-256 und P-384 (FIPS 186-4).
//!
//! Punkte in Jacobi-Koordinaten, Feldelemente in Montgomery-Darstellung; a = -3.

use crate::bn::{self, Mont};
use crate::unhex;

pub struct Curve {
    pub name: &'static str,
    pub bytes: usize,
    p: Mont,
    n: Mont,
    b: Vec<u64>,
    g: (Vec<u64>, Vec<u64>),
}

#[derive(Clone)]
struct Pt {
    x: Vec<u64>,
    y: Vec<u64>,
    z: Vec<u64>,
}

impl Curve {
    fn make(name: &'static str, p: &str, b: &str, gx: &str, gy: &str, n: &str) -> Curve {
        let bytes = p.len() / 2;
        let pm = Mont::new(&unhex(p));
        let l = pm.len();
        let b = pm.to(&bn::from_be(&unhex(b), l));
        let g = (pm.to(&bn::from_be(&unhex(gx), l)), pm.to(&bn::from_be(&unhex(gy), l)));
        Curve { name, bytes, n: Mont::new(&unhex(n)), p: pm, b, g }
    }

    pub fn p256() -> Curve {
        Curve::make(
            "P-256",
            "ffffffff00000001000000000000000000000000ffffffffffffffffffffffff",
            "5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b",
            "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296",
            "4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5",
            "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551",
        )
    }

    pub fn p384() -> Curve {
        Curve::make(
            "P-384",
            "fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff0000000000000000ffffffff",
            "b3312fa7e23ee7e4988e056be3f82d19181d9c6efe8141120314088f5013875ac656398d8a2ed19d2a85c8edd3ec2aef",
            "aa87ca22be8b05378eb1c71ef320ad746e1d3b628ba79b9859f741e082542a385502f25dbf55296c3a545e3872760ab7",
            "3617de4a96262c6f5d9e98bf9292dc29f8f41dbd289a147ce9da3113b5f0b8c00a60b1ce1d7e819d7a431d7c90ea0e5f",
            "ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52973",
        )
    }

    fn on_curve(&self, x: &[u64], y: &[u64]) -> bool {
        let f = &self.p;
        let y2 = f.sqr(y);
        let x3 = f.mul(&f.sqr(x), x);
        let three_x = f.add(&f.add(x, x), x);
        let rhs = f.add(&f.sub(&x3, &three_x), &self.b);
        y2 == rhs
    }

    fn inf(&self) -> Pt {
        Pt { x: self.p.one.clone(), y: self.p.one.clone(), z: vec![0; self.p.len()] }
    }

    fn dbl(&self, a: &Pt) -> Pt {
        if bn::is_zero(&a.z) {
            return a.clone();
        }
        let f = &self.p;
        let delta = f.sqr(&a.z);
        let gamma = f.sqr(&a.y);
        let beta = f.mul(&a.x, &gamma);
        let t = f.mul(&f.sub(&a.x, &delta), &f.add(&a.x, &delta));
        let alpha = f.add(&f.add(&t, &t), &t);
        let beta4 = f.add(&f.add(&beta, &beta), &f.add(&beta, &beta));
        let beta8 = f.add(&beta4, &beta4);
        let x3 = f.sub(&f.sqr(&alpha), &beta8);
        let yz = f.add(&a.y, &a.z);
        let z3 = f.sub(&f.sub(&f.sqr(&yz), &gamma), &delta);
        let g2 = f.sqr(&gamma);
        let g4 = f.add(&g2, &g2);
        let g8 = f.add(&f.add(&g4, &g4), &f.add(&g4, &g4));
        let y3 = f.sub(&f.mul(&alpha, &f.sub(&beta4, &x3)), &g8);
        Pt { x: x3, y: y3, z: z3 }
    }

    fn add(&self, a: &Pt, b: &Pt) -> Pt {
        if bn::is_zero(&a.z) {
            return b.clone();
        }
        if bn::is_zero(&b.z) {
            return a.clone();
        }
        let f = &self.p;
        let z1z1 = f.sqr(&a.z);
        let z2z2 = f.sqr(&b.z);
        let u1 = f.mul(&a.x, &z2z2);
        let u2 = f.mul(&b.x, &z1z1);
        let s1 = f.mul(&f.mul(&a.y, &b.z), &z2z2);
        let s2 = f.mul(&f.mul(&b.y, &a.z), &z1z1);
        let h = f.sub(&u2, &u1);
        let rr = f.sub(&s2, &s1);
        if bn::is_zero(&h) {
            return if bn::is_zero(&rr) { self.dbl(a) } else { self.inf() };
        }
        let h2 = f.add(&h, &h);
        let i = f.sqr(&h2);
        let j = f.mul(&h, &i);
        let r = f.add(&rr, &rr);
        let v = f.mul(&u1, &i);
        let x3 = f.sub(&f.sub(&f.sqr(&r), &j), &f.add(&v, &v));
        let s1j = f.mul(&s1, &j);
        let y3 = f.sub(&f.mul(&r, &f.sub(&v, &x3)), &f.add(&s1j, &s1j));
        let zz = f.add(&a.z, &b.z);
        let z3 = f.mul(&f.sub(&f.sub(&f.sqr(&zz), &z1z1), &z2z2), &h);
        Pt { x: x3, y: y3, z: z3 }
    }

    /// u1·G + u2·Q (Shamirs Trick)
    fn mul2(&self, u1: &[u64], u2: &[u64], q: &Pt) -> Pt {
        let g = Pt { x: self.g.0.clone(), y: self.g.1.clone(), z: self.p.one.clone() };
        let gq = self.add(&g, q);
        let nb = bn::bits(u1).max(bn::bits(u2));
        let mut r = self.inf();
        for i in (0..nb).rev() {
            r = self.dbl(&r);
            let b1 = (u1[i / 64] >> (i % 64)) & 1 == 1;
            let b2 = (u2[i / 64] >> (i % 64)) & 1 == 1;
            r = match (b1, b2) {
                (true, true) => self.add(&r, &gq),
                (true, false) => self.add(&r, &g),
                (false, true) => self.add(&r, q),
                _ => r,
            };
        }
        r
    }

    // ------------------------------------------------ Punktrechnung für SAE (WPA3)
    // Werte als Big-Endian-Bytes in voller Länge (32 bei P-256). Nicht in konstanter Zeit.

    fn fe(&self, b: &[u8]) -> Vec<u64> {
        self.p.to(&bn::from_be(b, self.p.len()))
    }

    fn affine(&self, a: &Pt) -> Option<(Vec<u8>, Vec<u8>)> {
        if bn::is_zero(&a.z) {
            return None;
        }
        let f = &self.p;
        let zi = f.inv(&a.z);
        let zi2 = f.sqr(&zi);
        let x = f.mul(&a.x, &zi2);
        let y = f.mul(&a.y, &f.mul(&zi2, &zi));
        Some((bn::to_be(&f.from(&x), self.bytes), bn::to_be(&f.from(&y), self.bytes)))
    }

    fn pt(&self, x: &[u8], y: &[u8]) -> Option<Pt> {
        let (xr, yr) = (bn::from_be(x, self.p.len()), bn::from_be(y, self.p.len()));
        if bn::cmp(&xr, &self.p.m).is_ge() || bn::cmp(&yr, &self.p.m).is_ge() {
            return None;
        }
        let (x, y) = (self.p.to(&xr), self.p.to(&yr));
        self.on_curve(&x, &y).then(|| Pt { x, y, z: self.p.one.clone() })
    }

    fn mul_pt(&self, k: &[u64], a: &Pt) -> Pt {
        let mut r = self.inf();
        for i in (0..bn::bits(k)).rev() {
            r = self.dbl(&r);
            if (k[i / 64] >> (i % 64)) & 1 == 1 {
                r = self.add(&r, a);
            }
        }
        r
    }

    /// Liegt (x, y) auf der Kurve?
    pub fn is_point(&self, x: &[u8], y: &[u8]) -> bool {
        self.pt(x, y).is_some()
    }

    /// k·P (None für den unendlich fernen Punkt oder ungültige Punkte)
    pub fn scalar_mul(&self, k: &[u8], x: &[u8], y: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
        let p = self.pt(x, y)?;
        self.affine(&self.mul_pt(&bn::from_be(k, self.n.len()), &p))
    }

    /// P + Q
    pub fn point_add(&self, a: (&[u8], &[u8]), b: (&[u8], &[u8])) -> Option<(Vec<u8>, Vec<u8>)> {
        let (p, q) = (self.pt(a.0, a.1)?, self.pt(b.0, b.1)?);
        self.affine(&self.add(&p, &q))
    }

    /// y zu x mit y² = x³ − 3x + b, falls es eins gibt (p ≡ 3 mod 4: y = r^((p+1)/4))
    pub fn lift_x(&self, x: &[u8]) -> Option<Vec<u8>> {
        let xr = bn::from_be(x, self.p.len());
        if bn::cmp(&xr, &self.p.m).is_ge() {
            return None;
        }
        let f = &self.p;
        let xm = self.fe(x);
        let rhs = f.add(&f.sub(&f.mul(&f.sqr(&xm), &xm), &f.add(&f.add(&xm, &xm), &xm)), &self.b);
        // (p + 1) / 4
        let mut e = self.p.m.clone();
        let mut carry = 1u128;
        for w in e.iter_mut() {
            let v = *w as u128 + carry;
            *w = v as u64;
            carry = v >> 64;
        }
        for _ in 0..2 {
            let mut c = 0u64;
            for w in e.iter_mut().rev() {
                let nc = *w & 1;
                *w = (*w >> 1) | (c << 63);
                c = nc;
            }
        }
        let y = f.pow(&rhs, &e);
        (f.sqr(&y) == rhs).then(|| bn::to_be(&f.from(&y), self.bytes))
    }

    /// p − y (Spiegelung an der x-Achse)
    pub fn neg_y(&self, y: &[u8]) -> Vec<u8> {
        let f = &self.p;
        let z = vec![0u64; f.len()];
        bn::to_be(&f.from(&f.sub(&z, &self.fe(y))), self.bytes)
    }

    /// Primzahl p und Gruppenordnung n (Big-Endian)
    pub fn prime(&self) -> Vec<u8> {
        bn::to_be(&self.p.m, self.bytes)
    }
    pub fn order(&self) -> Vec<u8> {
        bn::to_be(&self.n.m, self.bytes)
    }

    /// (a + b) mod n
    pub fn scalar_add(&self, a: &[u8], b: &[u8]) -> Vec<u8> {
        let l = self.n.len();
        bn::to_be(&self.n.add(&bn::from_be(a, l), &bn::from_be(b, l)), self.bytes)
    }

    /// (a · b) mod n
    pub fn scalar_mul_mod(&self, a: &[u8], b: &[u8]) -> Vec<u8> {
        let n = &self.n;
        let l = n.len();
        let r = n.mul(&n.to(&bn::from_be(a, l)), &n.to(&bn::from_be(b, l)));
        bn::to_be(&n.from(&r), self.bytes)
    }

    /// Öffentlicher Schlüssel im unkomprimierten Format 04‖x‖y
    fn point(&self, key: &[u8]) -> Option<Pt> {
        let n = self.bytes;
        if key.len() != 1 + 2 * n || key[0] != 4 {
            return None;
        }
        let l = self.p.len();
        let xr = bn::from_be(&key[1..1 + n], l);
        let yr = bn::from_be(&key[1 + n..], l);
        if bn::cmp(&xr, &self.p.m).is_ge() || bn::cmp(&yr, &self.p.m).is_ge() {
            return None;
        }
        let (x, y) = (self.p.to(&xr), self.p.to(&yr));
        if !self.on_curve(&x, &y) {
            return None;
        }
        Some(Pt { x, y, z: self.p.one.clone() })
    }

    /// Prüft eine Signatur (r, s als Big-Endian-Bytes) über den Hash `hash`.
    pub fn verify(&self, key: &[u8], hash: &[u8], r: &[u8], s: &[u8]) -> bool {
        let Some(q) = self.point(key) else { return false };
        let nm = &self.n;
        let l = nm.len();
        let (r, s) = (bn::from_be(r, l), bn::from_be(s, l));
        if r.len() > l || s.len() > l || bn::is_zero(&r) || bn::is_zero(&s) || bn::cmp(&r, &nm.m).is_ge() || bn::cmp(&s, &nm.m).is_ge() {
            return false;
        }
        // Hash auf die Bitlänge von n kürzen
        let nbits = bn::bits(&nm.m);
        let mut e = bn::from_be(hash, l);
        let hbits = hash.len() * 8;
        if hbits > nbits {
            let shift = hbits - nbits;
            let mut out = vec![0u64; e.len()];
            for i in 0..hbits - shift {
                let src = i + shift;
                if (e[src / 64] >> (src % 64)) & 1 == 1 {
                    out[i / 64] |= 1 << (i % 64);
                }
            }
            e = out;
        }
        let w = nm.inv(&nm.to(&s));
        let u1 = nm.from(&nm.mul(&nm.to(&e), &w));
        let u2 = nm.from(&nm.mul(&nm.to(&r), &w));
        let x = self.mul2(&u1, &u2, &q);
        if bn::is_zero(&x.z) {
            return false;
        }
        let f = &self.p;
        let zi = f.inv(&x.z);
        let ax = f.from(&f.mul(&x.x, &f.sqr(&zi)));
        let v = nm.reduce(&ax);
        v == r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kurven_stimmen() {
        for c in [Curve::p256(), Curve::p384()] {
            assert!(c.on_curve(&c.g.0, &c.g.1), "{}: G liegt nicht auf der Kurve", c.name);
            // n·G = unendlich  ⇔  (n-1)·G = -G
            let mut nm1 = c.n.m.clone();
            nm1[0] -= 1;
            let zero = vec![0u64; nm1.len()];
            let inf = c.inf();
            let p = c.mul2(&nm1, &zero, &inf);
            let f = &c.p;
            let zi = f.inv(&p.z);
            let ax = f.mul(&p.x, &f.sqr(&zi));
            let ay = f.mul(&p.y, &f.mul(&f.sqr(&zi), &zi));
            assert_eq!(ax, c.g.0, "{}", c.name);
            assert_eq!(f.add(&ay, &c.g.1), vec![0u64; f.len()], "{}", c.name);
        }
    }
}
