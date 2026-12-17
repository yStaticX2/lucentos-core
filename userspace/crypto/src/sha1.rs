//! SHA-1 (FIPS 180-4) – nur noch für WPA2 (PBKDF2, PRF, MIC), nicht für Signaturen.

use crate::sha2::{hmac, Hash};

#[derive(Clone)]
pub struct Sha1 {
    h: [u32; 5],
    buf: [u8; 64],
    n: usize,
    len: u64,
}

impl Sha1 {
    fn block(&mut self, b: &[u8]) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b2, mut c, mut d, mut e] = self.h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b2 & c) | (!b2 & d), 0x5a82_7999),
                20..=39 => (b2 ^ c ^ d, 0x6ed9_eba1),
                40..=59 => ((b2 & c) | (b2 & d) | (c & d), 0x8f1b_bcdc),
                _ => (b2 ^ c ^ d, 0xca62_c1d6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = d;
            d = c;
            c = b2.rotate_left(30);
            b2 = a;
            a = t;
        }
        for (h, v) in self.h.iter_mut().zip([a, b2, c, d, e]) {
            *h = h.wrapping_add(v);
        }
    }
}

impl Hash for Sha1 {
    const LEN: usize = 20;
    const BLOCK: usize = 64;
    fn new() -> Self {
        Sha1 { h: [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0], buf: [0; 64], n: 0, len: 0 }
    }
    fn update(&mut self, mut data: &[u8]) {
        self.len += data.len() as u64;
        while !data.is_empty() {
            let take = (64 - self.n).min(data.len());
            self.buf[self.n..self.n + take].copy_from_slice(&data[..take]);
            self.n += take;
            data = &data[take..];
            if self.n == 64 {
                let b = self.buf;
                self.block(&b);
                self.n = 0;
            }
        }
    }
    fn finish(mut self) -> Vec<u8> {
        let bits = self.len * 8;
        self.update(&[0x80]);
        while self.n != 56 {
            self.update(&[0]);
        }
        self.update(&bits.to_be_bytes());
        self.h.iter().flat_map(|v| v.to_be_bytes()).collect()
    }
}

/// HMAC-SHA1 mit vorberechneten inneren/äußeren Zuständen (für viele Wiederholungen)
struct Hmac1 {
    inner: Sha1,
    outer: Sha1,
}

impl Hmac1 {
    fn new(key: &[u8]) -> Hmac1 {
        let mut k = [0u8; 64];
        if key.len() > 64 {
            k[..20].copy_from_slice(&Sha1::digest(key));
        } else {
            k[..key.len()].copy_from_slice(key);
        }
        let (mut inner, mut outer) = (Sha1::new(), Sha1::new());
        inner.update(&k.map(|b| b ^ 0x36));
        outer.update(&k.map(|b| b ^ 0x5c));
        Hmac1 { inner, outer }
    }
    fn mac(&self, data: &[u8]) -> [u8; 20] {
        let mut i = self.inner.clone();
        i.update(data);
        let mut o = self.outer.clone();
        o.update(&i.finish());
        o.finish().try_into().unwrap()
    }
}

/// PBKDF2-HMAC-SHA1 (RFC 8018)
pub fn pbkdf2_sha1(password: &[u8], salt: &[u8], iterations: u32, len: usize) -> Vec<u8> {
    let prf = Hmac1::new(password);
    let mut out = Vec::with_capacity(len);
    let mut block = 1u32;
    while out.len() < len {
        let mut s = salt.to_vec();
        s.extend_from_slice(&block.to_be_bytes());
        let mut u = prf.mac(&s);
        let mut t = u;
        for _ in 1..iterations {
            u = prf.mac(&u);
            for (a, b) in t.iter_mut().zip(u) {
                *a ^= b;
            }
        }
        out.extend_from_slice(&t);
        block += 1;
    }
    out.truncate(len);
    out
}

/// WPA-PSK aus Passphrase (8–63 Zeichen) und SSID (IEEE 802.11 Anhang J.4)
pub fn wpa_psk(passphrase: &str, ssid: &[u8]) -> [u8; 32] {
    pbkdf2_sha1(passphrase.as_bytes(), ssid, 4096, 32).try_into().unwrap()
}

/// PRF aus IEEE 802.11i (HMAC-SHA1, Zähler am Ende)
pub fn prf_sha1(key: &[u8], label: &[u8], data: &[u8], len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len + 20);
    let mut i = 0u8;
    while out.len() < len {
        out.extend_from_slice(&hmac::<Sha1>(key, &[label, &[0], data, &[i]]));
        i += 1;
    }
    out.truncate(len);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{hex, unhex};

    #[test]
    fn sha1_abc() {
        assert_eq!(hex(&Sha1::digest(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&Sha1::digest(&[b'a'; 1000])), "291e9a6c66994949b57ba5e650361e98fc36b1ba");
        // RFC 2202, Fall 2
        assert_eq!(hex(&hmac::<Sha1>(b"Jefe", &[b"what do ya want for nothing?"])), "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79");
    }

    #[test]
    fn pbkdf2_rfc6070() {
        assert_eq!(hex(&pbkdf2_sha1(b"password", b"salt", 4096, 20)), "4b007901b765489abead49d926f721d065a429c1");
    }

    #[test]
    fn psk_80211() {
        // IEEE 802.11 Anhang J.4.2
        assert_eq!(hex(&wpa_psk("password", b"IEEE")), "f42c6fc52df0ebef9ebb4b90b38a5f902e83fe1b135a70e23aed762e9710a12e");
        assert_eq!(hex(&wpa_psk("ThisIsAPassword", b"ThisIsASSID")), "0dc0d6eb90555ed6419756b9a15ec3e3209b63df707dd508d14581f8982721af");
    }

    #[test]
    fn prf_80211() {
        // IEEE 802.11 Anhang J.3, Testfall 1 (PRF-512 mit Schlüssel 0x0b × 20, „prefix“, „Hi There“)
        let k = [0x0bu8; 20];
        let out = prf_sha1(&k, b"prefix", b"Hi There", 64);
        assert_eq!(hex(&out), "bcd4c650b30b9684951829e0d75f9d54b862175ed9f00606e17d8da35402ffee75df78c3d31e0f889f012120c0862beb67753e7439ae242edb8373698356cf5a");
        let _ = unhex("00");
    }

    #[test]
    fn keywrap_rfc3394() {
        let kek = unhex("000102030405060708090A0B0C0D0E0F");
        let data = unhex("00112233445566778899AABBCCDDEEFF");
        let w = crate::aes::key_wrap(&kek, &data);
        assert_eq!(hex(&w), "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5");
        assert_eq!(crate::aes::key_unwrap(&kek, &w).unwrap(), data);
        let mut bad = w.clone();
        bad[5] ^= 1;
        assert!(crate::aes::key_unwrap(&kek, &bad).is_none());
        // 256-Bit-KEK, 256-Bit-Schlüssel (RFC 3394 4.6)
        let kek = unhex("000102030405060708090A0B0C0D0E0F101112131415161718191A1B1C1D1E1F");
        let data = unhex("00112233445566778899AABBCCDDEEFF000102030405060708090A0B0C0D0E0F");
        assert_eq!(hex(&crate::aes::key_wrap(&kek, &data)), "28c9f404c4b810f4cbccb35cfb87f8263f5786e2d80ed326cbc7f0e71a99f43bfb988b9b7a02dd21");
    }
}
