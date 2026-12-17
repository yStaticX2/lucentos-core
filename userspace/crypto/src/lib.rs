//! Kryptografie von LucentOS Core – alles selbst geschrieben, ohne fremde Bibliotheken.
//!
//! Nur was ein TLS-1.3-Client braucht: Hashes, HMAC/HKDF, AES-128-GCM, X25519 und das
//! Prüfen von RSA- und ECDSA-Signaturen (P-256/P-384). Geheime Schlüssel entstehen nur
//! bei X25519; dort und bei AES wird ohne datenabhängige Sprünge gerechnet.

pub mod aes;
pub mod bn;
pub mod der;
pub mod ec;
pub mod rsa;
pub mod sha1;
pub mod sha2;
pub mod tls;
pub mod x25519;
pub mod x509;

/// Bytes als Hex-Text (für Tests und Fingerabdrücke)
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Hex-Text in Bytes
pub fn unhex(s: &str) -> Vec<u8> {
    let s: Vec<u8> = s.bytes().filter(|c| c.is_ascii_hexdigit()).collect();
    s.chunks(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap()).collect()
}

/// Zufallsbytes vom Kernel (getrandom)
pub fn random(buf: &mut [u8]) {
    #[cfg(target_os = "linux")]
    lsys::getrandom(buf);
    #[cfg(not(target_os = "linux"))]
    {
        use std::io::Read;
        std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(buf)).expect("/dev/urandom");
    }
}

/// Vergleich ohne frühen Abbruch
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}
