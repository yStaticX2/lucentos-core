//! RSA-Signaturprüfung: PKCS #1 v1.5 und PSS (RFC 8017).

use crate::bn::{self, Mont};
use crate::sha2::{Hash, Sha256, Sha384, Sha512};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum HashAlg {
    Sha256,
    Sha384,
    Sha512,
}

impl HashAlg {
    pub fn len(self) -> usize {
        match self {
            HashAlg::Sha256 => 32,
            HashAlg::Sha384 => 48,
            HashAlg::Sha512 => 64,
        }
    }
    pub fn digest(self, parts: &[&[u8]]) -> Vec<u8> {
        fn run<H: Hash>(parts: &[&[u8]]) -> Vec<u8> {
            let mut h = H::new();
            for p in parts {
                h.update(p);
            }
            h.finish()
        }
        match self {
            HashAlg::Sha256 => run::<Sha256>(parts),
            HashAlg::Sha384 => run::<Sha384>(parts),
            HashAlg::Sha512 => run::<Sha512>(parts),
        }
    }
    fn digest_info(self) -> &'static [u8] {
        match self {
            HashAlg::Sha256 => &[0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05, 0x00, 0x04, 0x20],
            HashAlg::Sha384 => &[0x30, 0x41, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02, 0x05, 0x00, 0x04, 0x30],
            HashAlg::Sha512 => &[0x30, 0x51, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03, 0x05, 0x00, 0x04, 0x40],
        }
    }
}

pub struct PublicKey {
    m: Mont,
    e: Vec<u64>,
    bits: usize,
}

impl PublicKey {
    pub fn new(modulus: &[u8], exponent: &[u8]) -> Option<PublicKey> {
        let m = Mont::new(modulus);
        let bits = bn::bits(&m.m);
        if !(1024..=8192).contains(&bits) || m.m[0] & 1 == 0 {
            return None;
        }
        Some(PublicKey { e: bn::from_be(exponent, 1), bits, m })
    }

    pub fn bits(&self) -> usize {
        self.bits
    }

    /// s^e mod n als Bytes in Modullänge
    fn open(&self, sig: &[u8]) -> Option<Vec<u8>> {
        let k = self.bits.div_ceil(8);
        if sig.len() != k {
            return None;
        }
        let s = bn::from_be(sig, self.m.len());
        if bn::cmp(&s, &self.m.m).is_ge() {
            return None;
        }
        let r = self.m.from(&self.m.pow(&self.m.to(&s), &self.e));
        Some(bn::to_be(&r, k))
    }

    pub fn verify_pkcs1(&self, alg: HashAlg, hash: &[u8], sig: &[u8]) -> bool {
        let Some(em) = self.open(sig) else { return false };
        let di = alg.digest_info();
        let k = em.len();
        if k < di.len() + hash.len() + 11 {
            return false;
        }
        let mut want = vec![0u8, 1];
        want.resize(k - di.len() - hash.len() - 1, 0xff);
        want.push(0);
        want.extend_from_slice(di);
        want.extend_from_slice(hash);
        crate::ct_eq(&em, &want)
    }

    /// PSS mit MGF1 über derselben Hashfunktion; die Salzlänge wird aus der Nachricht gelesen.
    pub fn verify_pss(&self, alg: HashAlg, hash: &[u8], sig: &[u8]) -> bool {
        let Some(em_full) = self.open(sig) else { return false };
        let em_bits = self.bits - 1;
        let em_len = em_bits.div_ceil(8);
        let em = &em_full[em_full.len() - em_len..];
        if em_full.len() > em_len && em_full[0] != 0 {
            return false;
        }
        let h_len = alg.len();
        if em_len < h_len + 2 || em[em_len - 1] != 0xbc {
            return false;
        }
        let masked = &em[..em_len - h_len - 1];
        let h = &em[em_len - h_len - 1..em_len - 1];
        let top = 8 * em_len - em_bits;
        if top > 0 && masked[0] >> (8 - top) != 0 {
            return false;
        }
        // MGF1
        let mut mask = Vec::with_capacity(masked.len());
        let mut c = 0u32;
        while mask.len() < masked.len() {
            mask.extend_from_slice(&alg.digest(&[h, &c.to_be_bytes()]));
            c += 1;
        }
        let mut db: Vec<u8> = masked.iter().zip(&mask).map(|(a, b)| a ^ b).collect();
        if top > 0 {
            db[0] &= 0xff >> top;
        }
        let Some(one) = db.iter().position(|b| *b != 0) else { return false };
        if db[one] != 1 {
            return false;
        }
        let salt = &db[one + 1..];
        let h2 = alg.digest(&[&[0u8; 8], hash, salt]);
        crate::ct_eq(h, &h2)
    }
}
