//! XXH64 (für die Prüfsumme in zstd-Rahmen), fortlaufend berechenbar.

const P1: u64 = 11400714785074694791;
const P2: u64 = 14029467366897019727;
const P3: u64 = 1609587929392839161;
const P4: u64 = 9650029242287828579;
const P5: u64 = 2870177450012600261;

fn round(acc: u64, v: u64) -> u64 {
    acc.wrapping_add(v.wrapping_mul(P2)).rotate_left(31).wrapping_mul(P1)
}

fn merge(acc: u64, v: u64) -> u64 {
    (acc ^ round(0, v)).wrapping_mul(P1).wrapping_add(P4)
}

pub struct Xxh64 {
    v: [u64; 4],
    buf: [u8; 32],
    n: usize,
    total: u64,
}

impl Default for Xxh64 {
    fn default() -> Self {
        Xxh64 { v: [P1.wrapping_add(P2), P2, 0, 0u64.wrapping_sub(P1)], buf: [0; 32], n: 0, total: 0 }
    }
}

impl Xxh64 {
    fn stripe(&mut self, b: &[u8]) {
        for i in 0..4 {
            self.v[i] = round(self.v[i], u64::from_le_bytes(b[i * 8..i * 8 + 8].try_into().unwrap()));
        }
    }

    pub fn update(&mut self, mut d: &[u8]) {
        self.total += d.len() as u64;
        if self.n > 0 {
            let k = (32 - self.n).min(d.len());
            self.buf[self.n..self.n + k].copy_from_slice(&d[..k]);
            self.n += k;
            d = &d[k..];
            if self.n < 32 {
                return;
            }
            let b = self.buf;
            self.stripe(&b);
            self.n = 0;
        }
        while d.len() >= 32 {
            self.stripe(&d[..32]);
            d = &d[32..];
        }
        self.buf[..d.len()].copy_from_slice(d);
        self.n = d.len();
    }

    pub fn finish(&self) -> u64 {
        let mut h = if self.total >= 32 {
            let [a, b, c, d] = self.v;
            let mut h = a.rotate_left(1).wrapping_add(b.rotate_left(7)).wrapping_add(c.rotate_left(12)).wrapping_add(d.rotate_left(18));
            for v in self.v {
                h = merge(h, v);
            }
            h
        } else {
            P5
        };
        h = h.wrapping_add(self.total);
        let mut r = &self.buf[..self.n];
        while r.len() >= 8 {
            h ^= round(0, u64::from_le_bytes(r[..8].try_into().unwrap()));
            h = h.rotate_left(27).wrapping_mul(P1).wrapping_add(P4);
            r = &r[8..];
        }
        if r.len() >= 4 {
            h ^= (u32::from_le_bytes(r[..4].try_into().unwrap()) as u64).wrapping_mul(P1);
            h = h.rotate_left(23).wrapping_mul(P2).wrapping_add(P3);
            r = &r[4..];
        }
        for b in r {
            h ^= (*b as u64).wrapping_mul(P5);
            h = h.rotate_left(11).wrapping_mul(P1);
        }
        h ^= h >> 33;
        h = h.wrapping_mul(P2);
        h ^= h >> 29;
        h = h.wrapping_mul(P3);
        h ^ (h >> 32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bekannte_werte() {
        let h = |d: &[u8]| {
            let mut x = Xxh64::default();
            x.update(d);
            x.finish()
        };
        assert_eq!(h(b""), 0xef46db3751d8e999);
        assert_eq!(h(b"a"), 0xd24ec4f1a98c6e5b);
        assert_eq!(h(b"abc"), 0x44bc2cf5ad770999);
        let long: Vec<u8> = (0..100u8).collect();
        let mut x = Xxh64::default();
        for c in long.chunks(7) {
            x.update(c);
        }
        assert_eq!(x.finish(), h(&long));
    }
}
