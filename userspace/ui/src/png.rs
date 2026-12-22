//! Minimaler PNG-Schreiber (unkomprimierte Deflate-Blöcke) für Screenshots und Vorschauen.

use crate::canvas::Image;

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, t) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB88320 ^ (c >> 1) } else { c >> 1 };
        }
        *t = c;
    }
    let mut crc = !0u32;
    for &b in data {
        crc = table[((crc ^ b as u32) & 0xff) as usize] ^ (crc >> 8);
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &x in chunk {
            a += x as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    b << 16 | a
}

fn chunk(out: &mut Vec<u8>, ty: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(ty);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Bild als PNG kodieren (vormultipliertes ARGB → RGBA).
pub fn encode(img: &Image) -> Vec<u8> {
    let (w, h) = (img.w as usize, img.h as usize);
    let mut raw = Vec::with_capacity((w * 4 + 1) * h);
    for y in 0..h {
        raw.push(0); // Filter: keiner
        for x in 0..w {
            let p = img.px[y * w + x];
            let a = p >> 24;
            let un = |c: u32| if a == 0 { 0 } else { ((c * 255 + a / 2) / a).min(255) as u8 };
            raw.extend_from_slice(&[un(p >> 16 & 255), un(p >> 8 & 255), un(p & 255), a as u8]);
        }
    }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, b) in blocks.iter().enumerate() {
        z.push(if i + 1 == blocks.len() { 1 } else { 0 });
        z.extend_from_slice(&(b.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(b.len() as u16)).to_le_bytes());
        z.extend_from_slice(b);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    finish(w, h, 6, &z)
}

/// Deckendes Bild klein kodieren (RGB, gefiltert und komprimiert), für Bildschirmfotos
pub fn encode_small(img: &Image) -> Vec<u8> {
    let (w, h) = (img.w as usize, img.h as usize);
    let n = w * 3;
    let (mut up, mut row) = (vec![0u8; n], Vec::with_capacity(n));
    let mut raw = Vec::with_capacity((n + 1) * h);
    let mut tries = [Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n)];
    for y in 0..h {
        row.clear();
        for &p in &img.px[y * w..(y + 1) * w] {
            row.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
        }
        // Filter mit den kleinsten Werten: links, oben oder Paeth
        for (k, t) in tries.iter_mut().enumerate() {
            t.clear();
            for i in 0..n {
                let (a, c) = if i >= 3 { (row[i - 3], up[i - 3]) } else { (0, 0) };
                let b = up[i];
                let pred = match k {
                    0 => a,
                    1 => b,
                    _ => {
                        let e = a as i32 + b as i32 - c as i32;
                        let (pa, pb, pc) = ((e - a as i32).abs(), (e - b as i32).abs(), (e - c as i32).abs());
                        if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c }
                    }
                };
                t.push(row[i].wrapping_sub(pred));
            }
        }
        let k = (0..3).min_by_key(|&k| tries[k].iter().map(|&v| (v as i8).unsigned_abs() as u64).sum::<u64>()).unwrap_or(0);
        raw.push([1, 2, 4][k]);
        raw.extend_from_slice(&tries[k]);
        std::mem::swap(&mut up, &mut row);
    }
    let mut z = vec![0x78, 0x01];
    z.extend(crate::deflate::deflate(&raw));
    z.extend_from_slice(&adler32(&raw).to_be_bytes());
    finish(w, h, 2, &z)
}

fn finish(w: usize, h: usize, color: u8, z: &[u8]) -> Vec<u8> {
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, color, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// Text aus einem eigenen Abschnitt der Datei (`viTr`: was sich im Hintergrundbild bewegt)
pub fn section<'a>(data: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    let mut i = 8;
    while data.starts_with(b"\x89PNG\r\n\x1a\n") {
        let len = u32::from_be_bytes(data.get(i..i + 4)?.try_into().ok()?) as usize;
        let body = data.get(i + 8..(i + 8).checked_add(len)?)?;
        if &data[i + 4..i + 8] == name {
            return Some(body);
        }
        i += 12 + len;
    }
    None
}

/// PNG lesen (8/16 Bit, Graustufen, RGB, Palette, mit Alpha; ohne Zeilensprung).
/// Ergebnis: vormultipliziertes ARGB wie überall im Toolkit.
pub fn decode(data: &[u8]) -> Option<Image> {
    decode_max(data, 4096)
}

/// Wie `decode`, mit eigener Grenze für die längste Kante (höchstens 100 Millionen Bildpunkte)
pub fn decode_max(data: &[u8], max: usize) -> Option<Image> {
    if data.get(..8)? != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let mut i = 8;
    let (mut w, mut h, mut depth, mut ctype) = (0usize, 0usize, 0u8, 0u8);
    let mut pal: Vec<[u8; 4]> = Vec::new();
    let mut idat = Vec::new();
    while i + 8 <= data.len() {
        let len = u32::from_be_bytes(data[i..i + 4].try_into().ok()?) as usize;
        let typ = &data[i + 4..i + 8];
        let body = data.get(i + 8..i + 8 + len)?;
        match typ {
            b"IHDR" => {
                w = u32::from_be_bytes(body[0..4].try_into().ok()?) as usize;
                h = u32::from_be_bytes(body[4..8].try_into().ok()?) as usize;
                depth = body[8];
                ctype = body[9];
                if body[12] != 0 || w == 0 || h == 0 || w > max || h > max || w * h > 100_000_000 {
                    return None; // Zeilensprung oder unsinnige Größe
                }
            }
            b"PLTE" => pal = body.chunks(3).map(|c| [c[0], c[1], c[2], 255]).collect(),
            b"tRNS" if ctype == 3 => {
                for (k, a) in body.iter().enumerate() {
                    if let Some(p) = pal.get_mut(k) {
                        p[3] = *a;
                    }
                }
            }
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        i += 12 + len;
    }
    let ch = match ctype {
        0 => 1,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        _ => return None,
    };
    if !(depth == 8 || depth == 16 || (matches!(ctype, 0 | 3) && matches!(depth, 1 | 2 | 4))) {
        return None;
    }
    let bits = ch * depth as usize;
    let stride = (w * bits).div_ceil(8);
    let bpp = bits.div_ceil(8).max(1);
    let raw = crate::inflate::inflate(idat.get(2..)?, (stride + 1) * h)?;
    if raw.len() < (stride + 1) * h {
        return None;
    }
    let mut cur = vec![0u8; stride];
    let mut prev = vec![0u8; stride];
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        let line = &raw[y * (stride + 1)..(y + 1) * (stride + 1)];
        let f = line[0];
        for x in 0..stride {
            let a = if x >= bpp { cur[x - bpp] as i32 } else { 0 };
            let b = prev[x] as i32;
            let c = if x >= bpp { prev[x - bpp] as i32 } else { 0 };
            let v = line[1 + x] as i32;
            cur[x] = match f {
                0 => v,
                1 => v + a,
                2 => v + b,
                3 => v + (a + b) / 2,
                4 => {
                    let p = a + b - c;
                    let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
                    v + if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c }
                }
                _ => return None,
            } as u8;
        }
        for x in 0..w {
            let s = |k: usize| -> u8 { if depth == 16 { cur[(x * ch + k) * 2] } else { cur[x * ch + k] } };
            let [r, g, b, a] = match ctype {
                0 if depth < 8 => {
                    let d = depth as usize;
                    let v = (cur[x * d / 8] >> (8 - d - x * d % 8)) & ((1 << d) - 1);
                    let v = v * (255 / ((1u16 << d) - 1) as u8);
                    [v, v, v, 255]
                }
                0 => [s(0), s(0), s(0), 255],
                2 => [s(0), s(1), s(2), 255],
                4 => [s(0), s(0), s(0), s(1)],
                6 => [s(0), s(1), s(2), s(3)],
                _ => {
                    let idx = if depth == 8 {
                        cur[x] as usize
                    } else {
                        let per = 8 / depth as usize;
                        let byte = cur[x / per];
                        let shift = 8 - depth as usize * (x % per + 1);
                        ((byte >> shift) & ((1 << depth) - 1)) as usize
                    };
                    *pal.get(idx)?
                }
            };
            let pm = |c: u8| (c as u32 * a as u32 + 127) / 255;
            px.push((a as u32) << 24 | pm(r) << 16 | pm(g) << 8 | pm(b));
        }
        std::mem::swap(&mut cur, &mut prev);
    }
    Some(Image { w: w as i32, h: h as i32, px })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hin_und_zurueck() {
        let mut img = Image { w: 3, h: 2, px: vec![0xff102030, 0x80402010, 0, 0xffffffff, 0xff000000, 0x40404040] };
        let back = decode(&encode(&img)).unwrap();
        assert_eq!((back.w, back.h), (3, 2));
        for (a, b) in img.px.iter_mut().zip(&back.px) {
            for s in [0, 8, 16, 24] {
                assert!(((*a >> s) & 255).abs_diff((b >> s) & 255) <= 1, "{a:08x} {b:08x}");
            }
        }
    }
}

#[cfg(test)]
mod small_tests {
    use super::*;

    #[test]
    fn klein_und_verlustfrei() {
        let mut img = crate::wallpaper::builtin("abendrot", 301, 203);
        img.canvas().fill_rect(crate::canvas::Rect::new(20, 20, 200, 90), crate::canvas::Color::rgb(30, 30, 34));
        // Rauschen: kaum zu verkleinern, darf trotzdem nicht kaputtgehen
        let mut v = 7u32;
        for p in img.px[301 * 150..].iter_mut() {
            v = v.wrapping_mul(1664525).wrapping_add(1013904223);
            *p = 0xff00_0000 | v >> 8;
        }
        let small = encode_small(&img);
        assert!(small.len() < encode(&img).len() / 2, "{}", small.len());
        assert!(decode(&small).unwrap().px == img.px);
        for (w, h) in [(1, 1), (2, 3), (500, 1)] {
            let i = Image { w, h, px: vec![0xff12_3456; (w * h) as usize] };
            assert!(decode(&encode_small(&i)).unwrap().px == i.px);
        }
    }
}
