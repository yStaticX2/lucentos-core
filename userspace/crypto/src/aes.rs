//! AES-128 (FIPS 197) und GCM (NIST SP 800-38D).
//!
//! Die S-Box wird beim Übersetzen aus dem Inversen in GF(2^8) berechnet, nicht abgetippt.

const fn gmul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    while b != 0 {
        if b & 1 != 0 {
            p ^= a;
        }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 {
            a ^= 0x1b;
        }
        b >>= 1;
    }
    p
}

const SBOX: [u8; 256] = {
    let mut s = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        // Inverses durch Probieren (nur beim Übersetzen)
        let mut inv = 0u8;
        if i != 0 {
            let mut j = 1;
            while j < 256 {
                if gmul(i as u8, j as u8) == 1 {
                    inv = j as u8;
                }
                j += 1;
            }
        }
        let x = inv;
        s[i] = x ^ x.rotate_left(1) ^ x.rotate_left(2) ^ x.rotate_left(3) ^ x.rotate_left(4) ^ 0x63;
        i += 1;
    }
    s
};

const INV_SBOX: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        t[SBOX[i] as usize] = i as u8;
        i += 1;
    }
    t
};

/// Vorberechnete Tabelle für SubBytes+ShiftRows+MixColumns (eine Spalte)
const TE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let s = SBOX[i];
        t[i] = ((gmul(s, 2) as u32) << 24) | ((s as u32) << 16) | ((s as u32) << 8) | gmul(s, 3) as u32;
        i += 1;
    }
    t
};

#[derive(Clone)]
pub struct Aes {
    rk: Vec<u32>,
    rounds: usize,
}

impl Aes {
    /// Schlüssel mit 16 oder 32 Bytes
    pub fn new(key: &[u8]) -> Aes {
        let nk = key.len() / 4;
        let rounds = nk + 6;
        let total = 4 * (rounds + 1);
        let mut w: Vec<u32> = key.chunks(4).map(|c| u32::from_be_bytes(c.try_into().unwrap())).collect();
        let mut rcon = 1u8;
        for i in nk..total {
            let mut t = w[i - 1];
            if i % nk == 0 {
                t = t.rotate_left(8);
                t = sub_word(t) ^ ((rcon as u32) << 24);
                rcon = gmul(rcon, 2);
            } else if nk > 6 && i % nk == 4 {
                t = sub_word(t);
            }
            w.push(w[i - nk] ^ t);
        }
        Aes { rk: w, rounds }
    }

    pub fn encrypt_block(&self, b: &mut [u8; 16]) {
        let mut s = [0u32; 4];
        for i in 0..4 {
            s[i] = u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()) ^ self.rk[i];
        }
        for r in 1..self.rounds {
            let mut t = [0u32; 4];
            for c in 0..4 {
                t[c] = TE[(s[c] >> 24) as usize]
                    ^ TE[((s[(c + 1) % 4] >> 16) & 0xff) as usize].rotate_right(8)
                    ^ TE[((s[(c + 2) % 4] >> 8) & 0xff) as usize].rotate_right(16)
                    ^ TE[(s[(c + 3) % 4] & 0xff) as usize].rotate_right(24)
                    ^ self.rk[r * 4 + c];
            }
            s = t;
        }
        let r = self.rounds;
        for c in 0..4 {
            let v = ((SBOX[(s[c] >> 24) as usize] as u32) << 24)
                | ((SBOX[((s[(c + 1) % 4] >> 16) & 0xff) as usize] as u32) << 16)
                | ((SBOX[((s[(c + 2) % 4] >> 8) & 0xff) as usize] as u32) << 8)
                | SBOX[(s[(c + 3) % 4] & 0xff) as usize] as u32;
            b[c * 4..c * 4 + 4].copy_from_slice(&(v ^ self.rk[r * 4 + c]).to_be_bytes());
        }
    }
}

impl Aes {
    /// Entschlüsseln (inverse Chiffre, byteweise – nur für kurze Daten wie Key Unwrap)
    pub fn decrypt_block(&self, b: &mut [u8; 16]) {
        let add = |b: &mut [u8; 16], r: usize, rk: &[u32]| {
            for c in 0..4 {
                let k = rk[r * 4 + c].to_be_bytes();
                for i in 0..4 {
                    b[c * 4 + i] ^= k[i];
                }
            }
        };
        let inv_shift_sub = |b: &mut [u8; 16]| {
            let o = *b;
            for c in 0..4 {
                for r in 0..4 {
                    // Zeile r wird um r nach rechts verschoben
                    b[((c + r) % 4) * 4 + r] = INV_SBOX[o[c * 4 + r] as usize];
                }
            }
        };
        add(b, self.rounds, &self.rk);
        for round in (1..self.rounds).rev() {
            inv_shift_sub(b);
            add(b, round, &self.rk);
            for c in 0..4 {
                let a = [b[c * 4], b[c * 4 + 1], b[c * 4 + 2], b[c * 4 + 3]];
                for r in 0..4 {
                    b[c * 4 + r] = gmul(a[r], 14) ^ gmul(a[(r + 1) % 4], 11) ^ gmul(a[(r + 2) % 4], 13) ^ gmul(a[(r + 3) % 4], 9);
                }
            }
        }
        inv_shift_sub(b);
        add(b, 0, &self.rk);
    }
}

/// AES Key Wrap (RFC 3394) – für Tests und Vollständigkeit
pub fn key_wrap(kek: &[u8], data: &[u8]) -> Vec<u8> {
    let aes = Aes::new(kek);
    let n = data.len() / 8;
    let mut a = [0xa6u8; 8];
    let mut r: Vec<[u8; 8]> = data.chunks(8).map(|c| c.try_into().unwrap()).collect();
    for j in 0..6 {
        for i in 0..n {
            let mut b = [0u8; 16];
            b[..8].copy_from_slice(&a);
            b[8..].copy_from_slice(&r[i]);
            aes.encrypt_block(&mut b);
            let t = (n * j + i + 1) as u64;
            a.copy_from_slice(&b[..8]);
            for (x, y) in a.iter_mut().zip(t.to_be_bytes()) {
                *x ^= y;
            }
            r[i].copy_from_slice(&b[8..]);
        }
    }
    let mut out = a.to_vec();
    for x in r {
        out.extend_from_slice(&x);
    }
    out
}

/// AES Key Unwrap (RFC 3394); None, wenn die Prüfsumme nicht stimmt
pub fn key_unwrap(kek: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 24 || data.len() % 8 != 0 {
        return None;
    }
    let aes = Aes::new(kek);
    let n = data.len() / 8 - 1;
    let mut a: [u8; 8] = data[..8].try_into().unwrap();
    let mut r: Vec<[u8; 8]> = data[8..].chunks(8).map(|c| c.try_into().unwrap()).collect();
    for j in (0..6).rev() {
        for i in (0..n).rev() {
            let t = (n * j + i + 1) as u64;
            for (x, y) in a.iter_mut().zip(t.to_be_bytes()) {
                *x ^= y;
            }
            let mut b = [0u8; 16];
            b[..8].copy_from_slice(&a);
            b[8..].copy_from_slice(&r[i]);
            aes.decrypt_block(&mut b);
            a.copy_from_slice(&b[..8]);
            r[i].copy_from_slice(&b[8..]);
        }
    }
    if !crate::ct_eq(&a, &[0xa6; 8]) {
        return None;
    }
    Some(r.concat())
}

fn sub_word(w: u32) -> u32 {
    let b = w.to_be_bytes();
    u32::from_be_bytes([SBOX[b[0] as usize], SBOX[b[1] as usize], SBOX[b[2] as usize], SBOX[b[3] as usize]])
}

/// Multiplikation in GF(2^128) mit dem GCM-Polynom (ohne datenabhängige Sprünge).
fn gf_mul(x: u128, y: u128) -> u128 {
    let mut z = 0u128;
    let mut v = y;
    for i in 0..128 {
        let bit = (x >> (127 - i)) & 1;
        z ^= v & 0u128.wrapping_sub(bit);
        let lsb = v & 1;
        v = (v >> 1) ^ (0xe1u128 << 120) & 0u128.wrapping_sub(lsb);
    }
    z
}

pub struct Gcm {
    aes: Aes,
    h: u128,
}

impl Gcm {
    pub fn new(key: &[u8]) -> Gcm {
        let aes = Aes::new(key);
        let mut h = [0u8; 16];
        aes.encrypt_block(&mut h);
        Gcm { aes, h: u128::from_be_bytes(h) }
    }

    fn ghash(&self, aad: &[u8], ct: &[u8]) -> u128 {
        let mut y = 0u128;
        for data in [aad, ct] {
            for c in data.chunks(16) {
                let mut b = [0u8; 16];
                b[..c.len()].copy_from_slice(c);
                y = gf_mul(y ^ u128::from_be_bytes(b), self.h);
            }
        }
        let lens = ((aad.len() as u128 * 8) << 64) | (ct.len() as u128 * 8);
        gf_mul(y ^ lens, self.h)
    }

    fn ctr(&self, nonce: &[u8; 12], start: u32, data: &mut [u8]) {
        let mut ctr = start;
        for c in data.chunks_mut(16) {
            let mut b = [0u8; 16];
            b[..12].copy_from_slice(nonce);
            b[12..].copy_from_slice(&ctr.to_be_bytes());
            self.aes.encrypt_block(&mut b);
            for (x, k) in c.iter_mut().zip(b) {
                *x ^= k;
            }
            ctr = ctr.wrapping_add(1);
        }
    }

    fn tag(&self, nonce: &[u8; 12], aad: &[u8], ct: &[u8]) -> [u8; 16] {
        let s = self.ghash(aad, ct);
        let mut j0 = [0u8; 16];
        j0[..12].copy_from_slice(nonce);
        j0[15] = 1;
        self.aes.encrypt_block(&mut j0);
        (u128::from_be_bytes(j0) ^ s).to_be_bytes()
    }

    /// Verschlüsseln; hängt das 16-Byte-Tag an.
    pub fn seal(&self, nonce: &[u8; 12], aad: &[u8], data: &mut Vec<u8>) {
        self.ctr(nonce, 2, data);
        let t = self.tag(nonce, aad, data);
        data.extend_from_slice(&t);
    }

    /// Entschlüsseln und prüfen (Tag am Ende). Bei falschem Tag: false, Daten unbrauchbar.
    pub fn open(&self, nonce: &[u8; 12], aad: &[u8], data: &mut Vec<u8>) -> bool {
        if data.len() < 16 {
            return false;
        }
        let tag = data.split_off(data.len() - 16);
        let want = self.tag(nonce, aad, data);
        if !crate::ct_eq(&tag, &want) {
            return false;
        }
        self.ctr(nonce, 2, data);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{hex, unhex};

    #[test]
    fn aes_fips197() {
        assert_eq!(SBOX[0], 0x63);
        assert_eq!(SBOX[0x53], 0xed);
        let a = Aes::new(&unhex("000102030405060708090a0b0c0d0e0f"));
        let mut b: [u8; 16] = unhex("00112233445566778899aabbccddeeff").try_into().unwrap();
        a.encrypt_block(&mut b);
        assert_eq!(hex(&b), "69c4e0d86a7b0430d8cdb78070b4c55a");
        let a = Aes::new(&unhex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"));
        let mut b: [u8; 16] = unhex("00112233445566778899aabbccddeeff").try_into().unwrap();
        a.encrypt_block(&mut b);
        assert_eq!(hex(&b), "8ea2b7ca516745bfeafc49904b496089");
    }

    #[test]
    fn gcm_testfaelle() {
        // GCM-Spezifikation, Testfall 2 und 3
        let g = Gcm::new(&[0u8; 16]);
        let mut d = vec![0u8; 16];
        g.seal(&[0u8; 12], &[], &mut d);
        assert_eq!(hex(&d), "0388dace60b6a392f328c2b971b2fe78ab6e47d42cec13bdf53a67b21257bddf");
        let g = Gcm::new(&unhex("feffe9928665731c6d6a8f9467308308"));
        let nonce: [u8; 12] = unhex("cafebabefacedbaddecaf888").try_into().unwrap();
        let pt = unhex("d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b391aafd255");
        let mut d = pt.clone();
        g.seal(&nonce, &[], &mut d);
        assert_eq!(
            hex(&d),
            "42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e091473f59854d5c2af327cd64a62cf35abd2ba6fab4"
        );
        assert!(g.open(&nonce, &[], &mut d));
        assert_eq!(d, pt);
        let mut bad = pt.clone();
        g.seal(&nonce, b"x", &mut bad);
        assert!(!g.open(&nonce, b"y", &mut bad));
    }
}

/// AES-128-CMAC (RFC 4493), z. B. für den MIC bei WPA3 (SAE)
pub fn cmac(key: &[u8; 16], msg: &[u8]) -> [u8; 16] {
    let aes = Aes::new(key);
    let dbl = |b: [u8; 16]| -> [u8; 16] {
        let mut o = [0u8; 16];
        for i in 0..16 {
            o[i] = (b[i] << 1) | if i < 15 { b[i + 1] >> 7 } else { 0 };
        }
        if b[0] & 0x80 != 0 {
            o[15] ^= 0x87;
        }
        o
    };
    let mut l = [0u8; 16];
    aes.encrypt_block(&mut l);
    let k1 = dbl(l);
    let k2 = dbl(k1);
    let n = msg.len().div_ceil(16).max(1);
    let complete = !msg.is_empty() && msg.len() % 16 == 0;
    let mut x = [0u8; 16];
    for i in 0..n {
        let mut blk = [0u8; 16];
        let part = &msg[(i * 16).min(msg.len())..((i + 1) * 16).min(msg.len())];
        blk[..part.len()].copy_from_slice(part);
        if i == n - 1 {
            if complete {
                for j in 0..16 {
                    blk[j] ^= k1[j];
                }
            } else {
                blk[part.len()] = 0x80;
                for j in 0..16 {
                    blk[j] ^= k2[j];
                }
            }
        }
        for j in 0..16 {
            x[j] ^= blk[j];
        }
        aes.encrypt_block(&mut x);
    }
    x
}

#[cfg(test)]
mod cmac_tests {
    #[test]
    fn rfc4493() {
        let key: [u8; 16] = crate::unhex("2b7e151628aed2a6abf7158809cf4f3c").try_into().unwrap();
        assert_eq!(super::cmac(&key, &[]).to_vec(), crate::unhex("bb1d6929e95937287fa37d129b756746"));
        let m = crate::unhex("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e5130c81c46a35ce411");
        assert_eq!(super::cmac(&key, &m).to_vec(), crate::unhex("dfa66747de9ae63030ca32611497c827"));
    }
}
