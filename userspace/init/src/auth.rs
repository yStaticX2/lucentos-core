//! Passwörter: SHA-512-crypt (`$6$…`, wie in /etc/shadow üblich), selbst implementiert.
//!
//! Die Datei liegt auf der Datenpartition (/data/system/shadow, nur root lesbar). Der
//! Desktop fragt über den Steuer-Socket von init an – das Passwort verlässt init nie.

use std::time::{Duration, Instant};

const K: [u64; 80] = [
    0x428a2f98d728ae22, 0x7137449123ef65cd, 0xb5c0fbcfec4d3b2f, 0xe9b5dba58189dbbc, 0x3956c25bf348b538, 0x59f111f1b605d019, 0x923f82a4af194f9b, 0xab1c5ed5da6d8118,
    0xd807aa98a3030242, 0x12835b0145706fbe, 0x243185be4ee4b28c, 0x550c7dc3d5ffb4e2, 0x72be5d74f27b896f, 0x80deb1fe3b1696b1, 0x9bdc06a725c71235, 0xc19bf174cf692694,
    0xe49b69c19ef14ad2, 0xefbe4786384f25e3, 0x0fc19dc68b8cd5b5, 0x240ca1cc77ac9c65, 0x2de92c6f592b0275, 0x4a7484aa6ea6e483, 0x5cb0a9dcbd41fbd4, 0x76f988da831153b5,
    0x983e5152ee66dfab, 0xa831c66d2db43210, 0xb00327c898fb213f, 0xbf597fc7beef0ee4, 0xc6e00bf33da88fc2, 0xd5a79147930aa725, 0x06ca6351e003826f, 0x142929670a0e6e70,
    0x27b70a8546d22ffc, 0x2e1b21385c26c926, 0x4d2c6dfc5ac42aed, 0x53380d139d95b3df, 0x650a73548baf63de, 0x766a0abb3c77b2a8, 0x81c2c92e47edaee6, 0x92722c851482353b,
    0xa2bfe8a14cf10364, 0xa81a664bbc423001, 0xc24b8b70d0f89791, 0xc76c51a30654be30, 0xd192e819d6ef5218, 0xd69906245565a910, 0xf40e35855771202a, 0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8, 0x1e376c085141ab53, 0x2748774cdf8eeb99, 0x34b0bcb5e19b48a8, 0x391c0cb3c5c95a63, 0x4ed8aa4ae3418acb, 0x5b9cca4f7763e373, 0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc, 0x78a5636f43172f60, 0x84c87814a1f0ab72, 0x8cc702081a6439ec, 0x90befffa23631e28, 0xa4506cebde82bde9, 0xbef9a3f7b2c67915, 0xc67178f2e372532b,
    0xca273eceea26619c, 0xd186b8c721c0c207, 0xeada7dd6cde0eb1e, 0xf57d4f7fee6ed178, 0x06f067aa72176fba, 0x0a637dc5a2c898a6, 0x113f9804bef90dae, 0x1b710b35131c471b,
    0x28db77f523047d84, 0x32caab7b40c72493, 0x3c9ebe0a15c9bebc, 0x431d67c49c100d4c, 0x4cc5d4becb3e42b6, 0x597f299cfc657e2a, 0x5fcb6fab3ad6faec, 0x6c44198c4a475817,
];

struct Sha512 {
    h: [u64; 8],
    buf: Vec<u8>,
    len: u128,
}

impl Sha512 {
    fn new() -> Sha512 {
        Sha512 {
            h: [
                0x6a09e667f3bcc908, 0xbb67ae8584caa73b, 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1, 0x510e527fade682d1, 0x9b05688c2b3e6c1f, 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179,
            ],
            buf: Vec::with_capacity(128),
            len: 0,
        }
    }

    fn block(&mut self, b: &[u8]) {
        let mut w = [0u64; 80];
        for i in 0..16 {
            w[i] = u64::from_be_bytes(b[i * 8..i * 8 + 8].try_into().unwrap());
        }
        for i in 16..80 {
            let s0 = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ (w[i - 15] >> 7);
            let s1 = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ (w[i - 2] >> 6);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b2, mut c, mut d, mut e, mut f, mut g, mut h] = self.h;
        for i in 0..80 {
            let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let ch = (e & f) ^ (!e & g);
            let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
            let maj = (a & b2) ^ (a & c) ^ (b2 & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b2;
            b2 = a;
            a = t1.wrapping_add(t2);
        }
        for (x, y) in self.h.iter_mut().zip([a, b2, c, d, e, f, g, h]) {
            *x = x.wrapping_add(y);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.len += data.len() as u128;
        if !self.buf.is_empty() {
            let take = (128 - self.buf.len()).min(data.len());
            self.buf.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.buf.len() == 128 {
                let b = std::mem::take(&mut self.buf);
                self.block(&b);
            }
        }
        while data.len() >= 128 {
            self.block(&data[..128]);
            data = &data[128..];
        }
        self.buf.extend_from_slice(data);
    }

    fn finish(mut self) -> [u8; 64] {
        let bits = self.len * 8;
        let mut pad = vec![0x80u8];
        while (self.buf.len() + pad.len()) % 128 != 112 {
            pad.push(0);
        }
        pad.extend_from_slice(&bits.to_be_bytes());
        let len = self.len;
        self.update(&pad);
        self.len = len;
        let mut out = [0u8; 64];
        for (i, v) in self.h.iter().enumerate() {
            out[i * 8..i * 8 + 8].copy_from_slice(&v.to_be_bytes());
        }
        out
    }
}

fn sha512(parts: &[&[u8]]) -> [u8; 64] {
    let mut s = Sha512::new();
    for p in parts {
        s.update(p);
    }
    s.finish()
}

const ITOA64: &[u8] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// Bytes `len`-mal aus `src` wiederholt
fn repeat(src: &[u8; 64], len: usize) -> Vec<u8> {
    src.iter().cycle().take(len).copied().collect()
}

/// SHA-512-crypt nach Ulrich Drepper. `salt` ohne `$6$`, höchstens 16 Zeichen.
pub fn crypt(pw: &[u8], salt: &[u8], rounds: u32) -> String {
    let salt = &salt[..salt.len().min(16)];
    let b = sha512(&[pw, salt, pw]);
    let mut a = Sha512::new();
    a.update(pw);
    a.update(salt);
    let mut n = pw.len();
    while n > 64 {
        a.update(&b);
        n -= 64;
    }
    a.update(&b[..n]);
    let mut n = pw.len();
    while n > 0 {
        if n & 1 != 0 {
            a.update(&b);
        } else {
            a.update(pw);
        }
        n >>= 1;
    }
    let a = a.finish();

    let mut dp = Sha512::new();
    for _ in 0..pw.len() {
        dp.update(pw);
    }
    let p = repeat(&dp.finish(), pw.len());
    let mut ds = Sha512::new();
    for _ in 0..16 + a[0] as usize {
        ds.update(salt);
    }
    let s = repeat(&ds.finish(), salt.len());

    let mut c = a;
    for i in 0..rounds {
        let mut h = Sha512::new();
        if i & 1 != 0 {
            h.update(&p);
        } else {
            h.update(&c);
        }
        if i % 3 != 0 {
            h.update(&s);
        }
        if i % 7 != 0 {
            h.update(&p);
        }
        if i & 1 != 0 {
            h.update(&c);
        } else {
            h.update(&p);
        }
        c = h.finish();
    }

    const ORDER: [(usize, usize, usize); 21] = [
        (0, 21, 42), (22, 43, 1), (44, 2, 23), (3, 24, 45), (25, 46, 4), (47, 5, 26), (6, 27, 48), (28, 49, 7), (50, 8, 29), (9, 30, 51), (31, 52, 10),
        (53, 11, 32), (12, 33, 54), (34, 55, 13), (56, 14, 35), (15, 36, 57), (37, 58, 16), (59, 17, 38), (18, 39, 60), (40, 61, 19), (62, 20, 41),
    ];
    let mut out = String::from("$6$");
    if rounds != 5000 {
        out.push_str(&format!("rounds={rounds}$"));
    }
    out.push_str(&String::from_utf8_lossy(salt));
    out.push('$');
    let mut enc = |b2: u8, b1: u8, b0: u8, n: usize| {
        let mut w = ((b2 as u32) << 16) | ((b1 as u32) << 8) | b0 as u32;
        for _ in 0..n {
            out.push(ITOA64[(w & 0x3f) as usize] as char);
            w >>= 6;
        }
    };
    for (x, y, z) in ORDER {
        enc(c[x], c[y], c[z], 4);
    }
    enc(0, 0, c[63], 2);
    out
}

/// Gespeicherten Hash prüfen (`$6$[rounds=N$]salt$hash`).
pub fn verify(pw: &[u8], stored: &str) -> bool {
    let Some(rest) = stored.strip_prefix("$6$") else { return false };
    let (rounds, rest) = match rest.strip_prefix("rounds=") {
        Some(r) => match r.split_once('$') {
            Some((n, rest)) => (n.parse().unwrap_or(5000).clamp(1000, 999_999_999), rest),
            None => return false,
        },
        None => (5000, rest),
    };
    let Some((salt, _)) = rest.split_once('$') else { return false };
    // Vergleich ohne frühen Abbruch
    let mine = crypt(pw, salt.as_bytes(), rounds);
    mine.len() == stored.len() && mine.bytes().zip(stored.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

pub fn hash_new(pw: &[u8]) -> String {
    let mut raw = [0u8; 16];
    if let Ok(fd) = lsys::open("/dev/urandom", lsys::O_RDONLY | lsys::O_CLOEXEC, 0) {
        let _ = lsys::read(fd, &mut raw);
        lsys::close(fd);
    }
    let salt: Vec<u8> = raw.iter().map(|b| ITOA64[(*b & 0x3f) as usize]).collect();
    crypt(pw, &salt, 100_000)
}

// ---------------------------------------------------------------- Dienst

pub struct Auth {
    path: String,
    failures: u32,
    blocked_until: Option<Instant>,
}

impl Auth {
    pub fn new(path: &str) -> Auth {
        Auth { path: path.to_string(), failures: 0, blocked_until: None }
    }

    fn stored(&self, user: &str) -> Option<String> {
        let text = std::fs::read_to_string(&self.path).ok()?;
        text.lines().find_map(|l| {
            let mut f = l.splitn(3, ':');
            (f.next()? == user).then(|| f.next().unwrap_or("").to_string())
        })
    }

    pub fn has_password(&self, user: &str) -> bool {
        self.stored(user).map(|h| !h.is_empty()).unwrap_or(false)
    }

    /// "ok", "fail" oder "wait" (nach mehreren Fehlversuchen kurz gesperrt)
    pub fn check(&mut self, user: &str, pw: &str) -> &'static str {
        if let Some(t) = self.blocked_until {
            if Instant::now() < t {
                return "wait";
            }
            self.blocked_until = None;
        }
        let ok = match self.stored(user) {
            Some(h) if !h.is_empty() => verify(pw.as_bytes(), &h),
            _ => true, // ohne Passwort entsperrt jede Eingabe
        };
        if ok {
            self.failures = 0;
            "ok"
        } else {
            self.failures += 1;
            if self.failures >= 5 {
                self.blocked_until = Some(Instant::now() + Duration::from_secs(30));
                self.failures = 0;
            }
            "fail"
        }
    }

    /// Passwort ändern; das alte muss stimmen (falls es eins gibt). Leer = kein Passwort.
    pub fn change(&mut self, user: &str, old: &str, new: &str) -> &'static str {
        if self.has_password(user) && self.check(user, old) != "ok" {
            return "fail";
        }
        let line = if new.is_empty() { format!("{user}:") } else { format!("{user}:{}", hash_new(new.as_bytes())) };
        let text = std::fs::read_to_string(&self.path).unwrap_or_default();
        let mut lines: Vec<String> = text.lines().filter(|l| l.split(':').next() != Some(user)).map(|l| l.to_string()).collect();
        lines.push(line);
        let tmp = format!("{}.neu", self.path);
        let body = lines.join("\n") + "\n";
        if std::fs::write(&tmp, body).is_err() {
            return "error";
        }
        crate::sys::chmod(&tmp, 0o600);
        if std::fs::rename(&tmp, &self.path).is_err() {
            return "error";
        }
        lsys::sync();
        "ok"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn sha512_testwerte() {
        assert_eq!(
            hex(&sha512(&[b"abc"])),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
        let long = vec![b'a'; 1000];
        let mut s = Sha512::new();
        for _ in 0..3 {
            s.update(&long[..333]);
        }
        s.update(&long[..1]);
        assert_eq!(hex(&s.finish()), hex(&sha512(&[&long])));
    }

    #[test]
    fn crypt_testwerte() {
        // Testwerte aus der Spezifikation von SHA-crypt
        assert_eq!(
            crypt(b"Hello world!", b"saltstring", 5000),
            "$6$saltstring$svn8UoSVapNtMuq1ukKS4tPQd8iKwSMHWjl/O817G3uBnIFNjnQJuesI68u4OTLiBFdcbYEdFCoEOfaS35inz1"
        );
        assert_eq!(
            crypt(b"Hello world!", b"saltstringsaltstring", 10000),
            "$6$rounds=10000$saltstringsaltst$OW1/O6BYHV6BcXZu8QVeXbDWra3Oeqh0sbHbbMCVNSnCM/UrjmM0Dp8vOuZeHBy/YTBmSK6H9qs/y3RnOaw5v."
        );
        assert!(verify(b"Hello world!", "$6$saltstring$svn8UoSVapNtMuq1ukKS4tPQd8iKwSMHWjl/O817G3uBnIFNjnQJuesI68u4OTLiBFdcbYEdFCoEOfaS35inz1"));
        assert!(!verify(b"hello world!", "$6$saltstring$svn8UoSVapNtMuq1ukKS4tPQd8iKwSMHWjl/O817G3uBnIFNjnQJuesI68u4OTLiBFdcbYEdFCoEOfaS35inz1"));
    }
}
