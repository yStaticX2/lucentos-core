//! X25519 (RFC 7748): Schlüsselaustausch auf Curve25519.
//!
//! Feldelemente mod 2^255-19 in fünf 51-Bit-Gliedern; Montgomery-Leiter mit
//! konstanter Laufzeit (bedingtes Tauschen über Masken).

type Fe = [u64; 5];
const MASK: u64 = (1 << 51) - 1;

fn load(b: &[u8; 32]) -> Fe {
    let r = |i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
    [r(0) & MASK, (r(6) >> 3) & MASK, (r(12) >> 6) & MASK, (r(19) >> 1) & MASK, (r(24) >> 12) & MASK]
}

fn carry(mut a: Fe) -> Fe {
    for _ in 0..2 {
        for i in 0..4 {
            a[i + 1] += a[i] >> 51;
            a[i] &= MASK;
        }
        a[0] += 19 * (a[4] >> 51);
        a[4] &= MASK;
    }
    a
}

fn store(a: Fe) -> [u8; 32] {
    let mut a = carry(a);
    // Endgültig reduzieren: a - p, falls a >= p
    let mut q = (a[0] + 19) >> 51;
    for i in 1..5 {
        q = (a[i] + q) >> 51;
    }
    a[0] += 19 * q;
    for i in 0..4 {
        a[i + 1] += a[i] >> 51;
        a[i] &= MASK;
    }
    a[4] &= MASK;
    let mut out = [0u8; 32];
    let v = [a[0] | (a[1] << 51), (a[1] >> 13) | (a[2] << 38), (a[2] >> 26) | (a[3] << 25), (a[3] >> 39) | (a[4] << 12)];
    for i in 0..4 {
        out[i * 8..i * 8 + 8].copy_from_slice(&v[i].to_le_bytes());
    }
    out
}

fn add(a: Fe, b: Fe) -> Fe {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3], a[4] + b[4]]
}

fn sub(a: Fe, b: Fe) -> Fe {
    // + 2p, damit nichts negativ wird
    carry([a[0] + 0xfffffffffffda - b[0], a[1] + 0xffffffffffffe - b[1], a[2] + 0xffffffffffffe - b[2], a[3] + 0xffffffffffffe - b[3], a[4] + 0xffffffffffffe - b[4]])
}

fn mul(a: Fe, b: Fe) -> Fe {
    let m = |x: u64, y: u64| x as u128 * y as u128;
    let b19 = [b[0], b[1] * 19, b[2] * 19, b[3] * 19, b[4] * 19];
    let r0 = m(a[0], b[0]) + m(a[1], b19[4]) + m(a[2], b19[3]) + m(a[3], b19[2]) + m(a[4], b19[1]);
    let r1 = m(a[0], b[1]) + m(a[1], b[0]) + m(a[2], b19[4]) + m(a[3], b19[3]) + m(a[4], b19[2]);
    let r2 = m(a[0], b[2]) + m(a[1], b[1]) + m(a[2], b[0]) + m(a[3], b19[4]) + m(a[4], b19[3]);
    let r3 = m(a[0], b[3]) + m(a[1], b[2]) + m(a[2], b[1]) + m(a[3], b[0]) + m(a[4], b19[4]);
    let r4 = m(a[0], b[4]) + m(a[1], b[3]) + m(a[2], b[2]) + m(a[3], b[1]) + m(a[4], b[0]);
    let mut r = [r0, r1, r2, r3, r4];
    for i in 0..4 {
        r[i + 1] += r[i] >> 51;
        r[i] &= MASK as u128;
    }
    let c = (r[4] >> 51) as u64;
    r[4] &= MASK as u128;
    carry([r[0] as u64 + c * 19, r[1] as u64, r[2] as u64, r[3] as u64, r[4] as u64])
}

fn mul_small(a: Fe, k: u64) -> Fe {
    let mut r = [0u128; 5];
    for i in 0..5 {
        r[i] = a[i] as u128 * k as u128;
    }
    for i in 0..4 {
        r[i + 1] += r[i] >> 51;
        r[i] &= MASK as u128;
    }
    let c = (r[4] >> 51) as u64;
    r[4] &= MASK as u128;
    carry([r[0] as u64 + c * 19, r[1] as u64, r[2] as u64, r[3] as u64, r[4] as u64])
}

fn invert(z: Fe) -> Fe {
    // z^(p-2) mit p-2 = 2^255 - 21
    let sq = |x: Fe, n: usize| {
        let mut y = x;
        for _ in 0..n {
            y = mul(y, y);
        }
        y
    };
    let z2 = mul(z, z);
    let z9 = mul(sq(z2, 2), z);
    let z11 = mul(z9, z2);
    let z2_5_0 = mul(mul(z11, z11), z9);
    let z2_10_0 = mul(sq(z2_5_0, 5), z2_5_0);
    let z2_20_0 = mul(sq(z2_10_0, 10), z2_10_0);
    let z2_40_0 = mul(sq(z2_20_0, 20), z2_20_0);
    let z2_50_0 = mul(sq(z2_40_0, 10), z2_10_0);
    let z2_100_0 = mul(sq(z2_50_0, 50), z2_50_0);
    let z2_200_0 = mul(sq(z2_100_0, 100), z2_100_0);
    let z2_250_0 = mul(sq(z2_200_0, 50), z2_50_0);
    mul(sq(z2_250_0, 5), z11)
}

fn cswap(a: &mut Fe, b: &mut Fe, bit: u64) {
    let m = 0u64.wrapping_sub(bit);
    for i in 0..5 {
        let t = m & (a[i] ^ b[i]);
        a[i] ^= t;
        b[i] ^= t;
    }
}

/// Gemeinsames Geheimnis bzw. öffentlicher Schlüssel (u = 9)
pub fn x25519(scalar: &[u8; 32], u: &[u8; 32]) -> [u8; 32] {
    let mut k = *scalar;
    k[0] &= 248;
    k[31] &= 127;
    k[31] |= 64;
    let mut ub = *u;
    ub[31] &= 127;
    let x1 = load(&ub);
    let (mut x2, mut z2, mut x3, mut z3) = ([1, 0, 0, 0, 0], [0; 5], x1, [1, 0, 0, 0, 0]);
    let mut swap = 0u64;
    for t in (0..255).rev() {
        let bit = ((k[t / 8] >> (t % 8)) & 1) as u64;
        swap ^= bit;
        cswap(&mut x2, &mut x3, swap);
        cswap(&mut z2, &mut z3, swap);
        swap = bit;
        let a = add(x2, z2);
        let aa = mul(a, a);
        let b = sub(x2, z2);
        let bb = mul(b, b);
        let e = sub(aa, bb);
        let c = add(x3, z3);
        let d = sub(x3, z3);
        let da = mul(d, a);
        let cb = mul(c, b);
        let s = add(da, cb);
        x3 = mul(s, s);
        let df = sub(da, cb);
        z3 = mul(x1, mul(df, df));
        x2 = mul(aa, bb);
        z2 = mul(e, add(aa, mul_small(e, 121665)));
    }
    cswap(&mut x2, &mut x3, swap);
    cswap(&mut z2, &mut z3, swap);
    store(mul(x2, invert(z2)))
}

pub fn public_key(secret: &[u8; 32]) -> [u8; 32] {
    let mut nine = [0u8; 32];
    nine[0] = 9;
    x25519(secret, &nine)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{hex, unhex};

    #[test]
    fn rfc7748() {
        let k: [u8; 32] = unhex("a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4").try_into().unwrap();
        let u: [u8; 32] = unhex("e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c").try_into().unwrap();
        assert_eq!(hex(&x25519(&k, &u)), "c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552");
        // Diffie-Hellman aus Abschnitt 6.1
        let a: [u8; 32] = unhex("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a").try_into().unwrap();
        let b: [u8; 32] = unhex("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb").try_into().unwrap();
        assert_eq!(hex(&public_key(&a)), "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a");
        let shared1 = x25519(&a, &public_key(&b));
        let shared2 = x25519(&b, &public_key(&a));
        assert_eq!(shared1, shared2);
        assert_eq!(hex(&shared1), "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742");
    }
}
