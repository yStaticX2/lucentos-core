//! Große Zahlen mit Montgomery-Multiplikation – nur zum Prüfen von Signaturen.
//!
//! Alles hier rechnet mit öffentlichen Daten (Schlüssel, Signaturen), daher genügt
//! einfacher, gut lesbarer Code ohne Konstantzeit-Anspruch.

use std::cmp::Ordering;

/// Big-Endian-Bytes in Glieder (niederwertigstes zuerst), mindestens `n` Glieder
pub fn from_be(b: &[u8], n: usize) -> Vec<u64> {
    let mut v = vec![0u64; n.max(b.len().div_ceil(8))];
    for (i, byte) in b.iter().rev().enumerate() {
        v[i / 8] |= (*byte as u64) << (8 * (i % 8));
    }
    v
}

/// Glieder als Big-Endian-Bytes fester Länge
pub fn to_be(a: &[u64], len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    for i in 0..len {
        let limb = i / 8;
        if limb < a.len() {
            out[len - 1 - i] = (a[limb] >> (8 * (i % 8))) as u8;
        }
    }
    out
}

pub fn cmp(a: &[u64], b: &[u64]) -> Ordering {
    let n = a.len().max(b.len());
    for i in (0..n).rev() {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x.cmp(&y);
        }
    }
    Ordering::Equal
}

pub fn is_zero(a: &[u64]) -> bool {
    a.iter().all(|x| *x == 0)
}

pub fn bits(a: &[u64]) -> usize {
    for i in (0..a.len()).rev() {
        if a[i] != 0 {
            return i * 64 + 64 - a[i].leading_zeros() as usize;
        }
    }
    0
}

fn bit(a: &[u64], i: usize) -> bool {
    (a[i / 64] >> (i % 64)) & 1 == 1
}

/// a -= b, gibt das Borgen zurück
fn sub_in(a: &mut [u64], b: &[u64]) -> bool {
    let mut borrow = 0u64;
    for i in 0..a.len() {
        let (d, b1) = a[i].overflowing_sub(b[i]);
        let (d, b2) = d.overflowing_sub(borrow);
        a[i] = d;
        borrow = (b1 | b2) as u64;
    }
    borrow != 0
}

/// a += b, gibt den Übertrag zurück
fn add_in(a: &mut [u64], b: &[u64]) -> bool {
    let mut carry = 0u64;
    for i in 0..a.len() {
        let s = a[i] as u128 + b[i] as u128 + carry as u128;
        a[i] = s as u64;
        carry = (s >> 64) as u64;
    }
    carry != 0
}

/// Rechnen modulo einer ungeraden Zahl in Montgomery-Darstellung
pub struct Mont {
    pub m: Vec<u64>,
    n: usize,
    inv: u64,
    r2: Vec<u64>,
    /// 1 in Montgomery-Darstellung
    pub one: Vec<u64>,
}

impl Mont {
    pub fn new(modulus: &[u8]) -> Mont {
        let mut m = from_be(modulus, 1);
        while m.len() > 1 && *m.last().unwrap() == 0 {
            m.pop();
        }
        let n = m.len();
        // -m^-1 mod 2^64 per Newton-Verfahren
        let mut x = 1u64;
        for _ in 0..7 {
            x = x.wrapping_mul(2u64.wrapping_sub(m[0].wrapping_mul(x)));
        }
        let mut mt = Mont { m, n, inv: x.wrapping_neg(), r2: Vec::new(), one: Vec::new() };
        let mut r = vec![0u64; n];
        r[0] = 1;
        let mut r = mt.reduce(&r);
        for _ in 0..64 * n {
            r = mt.dbl(&r);
        }
        mt.one = r.clone();
        for _ in 0..64 * n {
            r = mt.dbl(&r);
        }
        mt.r2 = r;
        mt
    }

    pub fn len(&self) -> usize {
        self.n
    }

    pub fn bytes(&self) -> usize {
        bits(&self.m).div_ceil(8)
    }

    fn dbl(&self, a: &[u64]) -> Vec<u64> {
        let mut r = a.to_vec();
        r.push(0);
        let mut carry = 0u64;
        for x in r.iter_mut() {
            let nc = *x >> 63;
            *x = (*x << 1) | carry;
            carry = nc;
        }
        let mut m = self.m.clone();
        m.push(0);
        if cmp(&r, &m) != Ordering::Less {
            sub_in(&mut r, &m);
        }
        r.truncate(self.n);
        r
    }

    /// Beliebig große Zahl modulo m (bitweise, für Hashes und Koordinaten)
    pub fn reduce(&self, x: &[u64]) -> Vec<u64> {
        let mut r = vec![0u64; self.n];
        for i in (0..x.len() * 64).rev() {
            r = self.dbl(&r);
            if bit(x, i) {
                let mut one = vec![0u64; self.n];
                one[0] = 1;
                r = self.add(&r, &one);
            }
        }
        r
    }

    pub fn add(&self, a: &[u64], b: &[u64]) -> Vec<u64> {
        let mut r = a.to_vec();
        let carry = add_in(&mut r, b);
        if carry || cmp(&r, &self.m) != Ordering::Less {
            sub_in(&mut r, &self.m);
        }
        r
    }

    pub fn sub(&self, a: &[u64], b: &[u64]) -> Vec<u64> {
        let mut r = a.to_vec();
        if sub_in(&mut r, b) {
            add_in(&mut r, &self.m);
        }
        r
    }

    /// Montgomery-Produkt a·b·R⁻¹ (CIOS)
    pub fn mul(&self, a: &[u64], b: &[u64]) -> Vec<u64> {
        let n = self.n;
        let m = &self.m;
        let mut t = vec![0u64; n + 2];
        for i in 0..n {
            let mut c = 0u128;
            for j in 0..n {
                let s = t[j] as u128 + a[j] as u128 * b[i] as u128 + c;
                t[j] = s as u64;
                c = s >> 64;
            }
            let s = t[n] as u128 + c;
            t[n] = s as u64;
            t[n + 1] = (s >> 64) as u64;
            let q = t[0].wrapping_mul(self.inv);
            let s = t[0] as u128 + q as u128 * m[0] as u128;
            let mut c = s >> 64;
            for j in 1..n {
                let s = t[j] as u128 + q as u128 * m[j] as u128 + c;
                t[j - 1] = s as u64;
                c = s >> 64;
            }
            let s = t[n] as u128 + c;
            t[n - 1] = s as u64;
            t[n] = t[n + 1] + (s >> 64) as u64;
            t[n + 1] = 0;
        }
        let hi = t[n];
        t.truncate(n);
        if hi != 0 || cmp(&t, m) != Ordering::Less {
            sub_in(&mut t, m);
        }
        t
    }

    pub fn sqr(&self, a: &[u64]) -> Vec<u64> {
        self.mul(a, a)
    }

    /// In Montgomery-Darstellung (Eingabe beliebig groß)
    pub fn to(&self, a: &[u64]) -> Vec<u64> {
        let r = if a.len() == self.n && cmp(a, &self.m) == Ordering::Less { a.to_vec() } else { self.reduce(a) };
        self.mul(&r, &self.r2)
    }

    /// Aus der Montgomery-Darstellung zurück
    pub fn from(&self, a: &[u64]) -> Vec<u64> {
        let mut one = vec![0u64; self.n];
        one[0] = 1;
        self.mul(a, &one)
    }

    /// a^e (a in Montgomery-Darstellung, e als Glieder)
    pub fn pow(&self, a: &[u64], e: &[u64]) -> Vec<u64> {
        let mut r = self.one.clone();
        for i in (0..bits(e)).rev() {
            r = self.sqr(&r);
            if bit(e, i) {
                r = self.mul(&r, a);
            }
        }
        r
    }

    /// Inverses für Primzahl-Moduln (kleiner Fermat)
    pub fn inv(&self, a: &[u64]) -> Vec<u64> {
        let mut e = self.m.clone();
        let mut two = vec![0u64; self.n];
        two[0] = 2;
        sub_in(&mut e, &two);
        self.pow(a, &e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kleine_rechnungen() {
        let m = Mont::new(&[0x03, 0xe8 + 1]); // 1001
        let a = m.to(&[123]);
        let b = m.to(&[456]);
        assert_eq!(m.from(&m.mul(&a, &b)), vec![(123 * 456) % 1001]);
        assert_eq!(m.from(&m.pow(&a, &[5])), vec![(123u64.pow(5)) % 1001]);
        // Primzahl: 2^127-1
        let p = Mont::new(&to_be(&[u64::MAX, 0x7fffffffffffffff], 16));
        let x = p.to(&[12345, 0]);
        let xi = p.inv(&x);
        assert_eq!(p.from(&p.mul(&x, &xi)), vec![1, 0]);
    }
}
