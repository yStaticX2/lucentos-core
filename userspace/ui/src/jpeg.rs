//! JPEG lesen (Huffman, 8 Bit, gewöhnlich und progressiv; Graustufen und YCbCr mit beliebiger
//! Unterabtastung).

use crate::canvas::Image;

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31,
    39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

#[derive(Clone)]
struct Huff {
    fast: Vec<u16>,
    maxcode: [i32; 17],
    valptr: [i32; 17],
    mincode: [i32; 17],
    vals: Vec<u8>,
}

impl Huff {
    fn new(counts: &[u8], vals: &[u8]) -> Huff {
        let mut h = Huff { fast: vec![0; 512], maxcode: [-1; 17], valptr: [0; 17], mincode: [0; 17], vals: vals.to_vec() };
        let (mut code, mut k) = (0i32, 0usize);
        for len in 1..=16 {
            h.valptr[len] = k as i32;
            h.mincode[len] = code;
            let n = counts[len - 1] as usize;
            for _ in 0..n {
                if len <= 9 && k < vals.len() {
                    let start = (code as usize) << (9 - len);
                    for e in &mut h.fast[start..start + (1 << (9 - len))] {
                        *e = (len as u16) << 8 | vals[k] as u16;
                    }
                }
                code += 1;
                k += 1;
            }
            h.maxcode[len] = if n > 0 { code - 1 } else { -1 };
            code <<= 1;
        }
        h
    }
}

struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
    acc: u64,
    n: u32,
    marker: bool,
}

impl Bits<'_> {
    fn fill(&mut self) {
        while self.n <= 56 {
            let b = if self.marker || self.pos >= self.d.len() {
                0
            } else {
                let b = self.d[self.pos];
                if b == 0xFF {
                    if self.d.get(self.pos + 1) == Some(&0) {
                        self.pos += 2;
                        0xFF
                    } else {
                        self.marker = true;
                        0
                    }
                } else {
                    self.pos += 1;
                    b
                }
            };
            self.acc |= (b as u64) << (56 - self.n);
            self.n += 8;
        }
    }
    fn peek(&mut self, k: u32) -> u32 {
        self.fill();
        (self.acc >> (64 - k)) as u32
    }
    fn skip(&mut self, k: u32) {
        self.acc <<= k;
        self.n -= k;
    }
    fn get(&mut self, k: u32) -> u32 {
        if k == 0 {
            return 0;
        }
        let v = self.peek(k);
        self.skip(k);
        v
    }
    fn extend(&mut self, s: u32) -> i32 {
        if s == 0 {
            return 0;
        }
        let v = self.get(s) as i32;
        if v < 1 << (s - 1) {
            v - (1 << s) + 1
        } else {
            v
        }
    }
    fn decode(&mut self, h: &Huff) -> Result<u8, String> {
        let e = h.fast[self.peek(9) as usize];
        if e != 0 {
            self.skip((e >> 8) as u32);
            return Ok(e as u8);
        }
        for len in 10..=16u32 {
            let c = self.peek(len) as i32;
            if h.maxcode[len as usize] >= 0 && c <= h.maxcode[len as usize] {
                self.skip(len);
                let i = (h.valptr[len as usize] + c - h.mincode[len as usize]) as usize;
                return h.vals.get(i).copied().ok_or_else(|| "kaputter Huffman-Code".to_string());
            }
        }
        Err("kaputter Huffman-Code".into())
    }
    /// Nach einem Neustart-Marker (RSTn) weiterlesen
    fn restart(&mut self) {
        self.acc = 0;
        self.n = 0;
        self.marker = false;
        while self.pos + 1 < self.d.len() {
            if self.d[self.pos] == 0xFF && (0xD0..=0xD7).contains(&self.d[self.pos + 1]) {
                self.pos += 2;
                return;
            }
            self.pos += 1;
        }
    }
}

struct Comp {
    id: u8,
    h: usize,
    v: usize,
    tq: usize,
    /// Ebene in Blockgröße (Breite = Blöcke * 8)
    bw: usize,
    bh: usize,
    plane: Vec<u8>,
    /// Nur progressiv: Koeffizienten aller Blöcke, bis alle Durchgänge gelesen sind
    coefs: Vec<i16>,
    pred: i32,
}

/// IDCT-Koeffizienten: c[u][x] = C(u)/2 · cos((2x+1)uπ/16)
fn idct_table() -> [[f32; 8]; 8] {
    let mut c = [[0f32; 8]; 8];
    for (u, row) in c.iter_mut().enumerate() {
        for (x, v) in row.iter_mut().enumerate() {
            let cu = if u == 0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
            *v = cu / 2.0 * (((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI) / 16.0).cos();
        }
    }
    c
}

fn idct(coef: &[i32; 64], c: &[[f32; 8]; 8], out: &mut [u8], stride: usize) {
    let mut tmp = [0f32; 64];
    for y in 0..8 {
        let row = &coef[y * 8..y * 8 + 8];
        if row[1..].iter().all(|&v| v == 0) {
            let v = row[0] as f32 * c[0][0];
            tmp[y * 8..y * 8 + 8].fill(v);
            continue;
        }
        for x in 0..8 {
            let mut s = 0.0;
            for u in 0..8 {
                if row[u] != 0 {
                    s += c[u][x] * row[u] as f32;
                }
            }
            tmp[y * 8 + x] = s;
        }
    }
    for x in 0..8 {
        for y in 0..8 {
            let mut s = 0.0;
            for v in 0..8 {
                s += c[v][y] * tmp[v * 8 + x];
            }
            out[y * stride + x] = (s + 128.0).round().clamp(0.0, 255.0) as u8;
        }
    }
}

fn u16be(d: &[u8], i: usize) -> Result<usize, String> {
    Ok(((*d.get(i).ok_or("JPEG zu kurz")? as usize) << 8) | *d.get(i + 1).ok_or("JPEG zu kurz")? as usize)
}

pub fn is_jpeg(d: &[u8]) -> bool {
    d.starts_with(&[0xFF, 0xD8])
}

/// Lage der Kamera laut EXIF: 1 = aufrecht, 6 = eine Vierteldrehung nach rechts nötig …
pub fn orientation(d: &[u8]) -> u8 {
    let find = || {
        let mut i = 2;
        while *d.get(i)? == 0xFF && *d.get(i + 1)? != 0xDA {
            let len = u16be(d, i + 2).ok()?;
            let seg = d.get(i + 4..i + 2 + len)?;
            if d[i + 1] == 0xE1 && seg.starts_with(b"Exif\0\0") {
                let t = &seg[6..];
                let le = t.starts_with(b"II");
                let u16 = |p: usize| Some(if le { u16::from_le_bytes([*t.get(p)?, *t.get(p + 1)?]) } else { u16::from_be_bytes([*t.get(p)?, *t.get(p + 1)?]) } as usize);
                let ifd = if le { u16(4)? | u16(6)? << 16 } else { u16(4)? << 16 | u16(6)? };
                return (0..u16(ifd)?).map(|k| ifd + 2 + 12 * k).find(|&e| u16(e) == Some(0x112)).and_then(|e| u16(e + 8)).map(|v| v as u8);
            }
            i += 2 + len;
        }
        None
    };
    find().filter(|v| (1..=8).contains(v)).unwrap_or(1)
}

/// Ein Durchgang eines progressiven JPEGs: welche Koeffizienten, und welches Bit davon
struct Pass {
    from: usize,
    to: usize,
    first: bool,
    low: u32,
}

impl Pass {
    /// Einen Block ergänzen. `rest`: so viele Blöcke haben in diesem Durchgang nichts Neues mehr
    fn block(&self, bits: &mut Bits, q: &mut [i16], pred: &mut i32, dc: Option<&Huff>, ac: Option<&Huff>, rest: &mut u32) -> Result<(), String> {
        let bit = 1i16 << self.low;
        if self.from == 0 {
            if self.first {
                let t = bits.decode(dc.ok_or("Huffman-Tabelle fehlt")?)?;
                *pred = pred.wrapping_add(bits.extend(t.min(16) as u32));
                q[0] = (*pred << self.low) as i16;
            } else if bits.get(1) == 1 {
                q[0] |= bit;
            }
            return Ok(());
        }
        // Schon bekannte Werte bekommen je ein weiteres Bit
        let refine = |bits: &mut Bits, v: &mut i16| {
            if bits.get(1) == 1 && *v & bit == 0 {
                *v = v.wrapping_add(if *v > 0 { bit } else { -bit });
            }
        };
        let mut k = self.from;
        if *rest == 0 {
            let h = ac.ok_or("Huffman-Tabelle fehlt")?;
            while k <= self.to {
                let rs = bits.decode(h)?;
                let (mut r, s) = ((rs >> 4) as u32, (rs & 15) as u32);
                if s == 0 && r < 15 {
                    *rest = (1 << r) + bits.get(r);
                    break;
                }
                if self.first {
                    k += r as usize;
                    if s > 0 && k <= self.to {
                        q[ZIGZAG[k]] = (bits.extend(s) << self.low) as i16;
                    }
                    k += 1;
                    continue;
                }
                let new = if s == 0 { 0 } else if bits.get(1) == 1 { bit } else { -bit };
                while k <= self.to {
                    let v = &mut q[ZIGZAG[k]];
                    k += 1;
                    if *v != 0 {
                        refine(bits, v);
                    } else if r == 0 {
                        *v = new;
                        break;
                    } else {
                        r -= 1;
                    }
                }
            }
        }
        if *rest > 0 {
            if !self.first {
                for &z in &ZIGZAG[k.min(64)..=self.to] {
                    if q[z] != 0 {
                        refine(bits, &mut q[z]);
                    }
                }
            }
            *rest -= 1;
        }
        Ok(())
    }
}

pub fn decode(d: &[u8]) -> Result<Image, String> {
    if !is_jpeg(d) {
        return Err("kein JPEG".into());
    }
    let mut qt = [[1u16; 64]; 4];
    let mut dc: Vec<Option<Huff>> = vec![None; 4];
    let mut ac: Vec<Option<Huff>> = vec![None; 4];
    let mut comps: Vec<Comp> = Vec::new();
    let (mut w, mut h) = (0usize, 0usize);
    let (mut hmax, mut vmax) = (1usize, 1usize);
    let mut restart = 0usize;
    let mut adobe_rgb = false;
    let mut progressive = false;
    let table = idct_table();
    let mut i = 2;
    loop {
        // Füllbytes überspringen
        while d.get(i) == Some(&0xFF) && d.get(i + 1) == Some(&0xFF) {
            i += 1;
        }
        if d.get(i) != Some(&0xFF) {
            return Err("Marker erwartet".into());
        }
        let m = *d.get(i + 1).ok_or("JPEG zu kurz")?;
        i += 2;
        if m == 0xD9 {
            break;
        }
        if (0xD0..=0xD7).contains(&m) || m == 0x01 {
            continue;
        }
        let len = u16be(d, i)?;
        let seg = d.get(i + 2..i + len).ok_or("Segment zu kurz")?;
        match m {
            0xDB => {
                let mut p = 0;
                while p < seg.len() {
                    let (pq, tq) = ((seg[p] >> 4) as usize, (seg[p] & 15) as usize & 3);
                    p += 1;
                    for k in 0..64 {
                        qt[tq][k] = if pq == 0 {
                            *seg.get(p + k).ok_or("DQT zu kurz")? as u16
                        } else {
                            u16be(seg, p + 2 * k)? as u16
                        };
                    }
                    p += if pq == 0 { 64 } else { 128 };
                }
            }
            0xC4 => {
                let mut p = 0;
                while p + 17 <= seg.len() {
                    let (tc, th) = (seg[p] >> 4, (seg[p] & 15) as usize & 3);
                    let counts = &seg[p + 1..p + 17];
                    let n: usize = counts.iter().map(|&c| c as usize).sum();
                    let vals = seg.get(p + 17..p + 17 + n).ok_or("DHT zu kurz")?;
                    let t = Huff::new(counts, vals);
                    if tc == 0 {
                        dc[th] = Some(t);
                    } else {
                        ac[th] = Some(t);
                    }
                    p += 17 + n;
                }
            }
            0xC0..=0xC2 => {
                if !comps.is_empty() {
                    return Err("zweiter Bildkopf".into());
                }
                progressive = m == 0xC2;
                if seg.first() != Some(&8) {
                    return Err("nur 8-Bit-JPEG".into());
                }
                h = u16be(seg, 1)?;
                w = u16be(seg, 3)?;
                let n = *seg.get(5).ok_or("SOF zu kurz")? as usize;
                if w == 0 || h == 0 || w * h > 60_000_000 || !(n == 1 || n == 3) {
                    return Err("JPEG-Format wird nicht unterstützt".into());
                }
                for k in 0..n {
                    let c = seg.get(6 + 3 * k..9 + 3 * k).ok_or("SOF zu kurz")?;
                    let (ch, cv) = ((c[1] >> 4).max(1) as usize, (c[1] & 15).max(1) as usize);
                    comps.push(Comp { id: c[0], h: ch, v: cv, tq: (c[2] & 3) as usize, bw: 0, bh: 0, plane: Vec::new(), coefs: Vec::new(), pred: 0 });
                }
                hmax = comps.iter().map(|c| c.h).max().unwrap_or(1);
                vmax = comps.iter().map(|c| c.v).max().unwrap_or(1);
                let (mx, my) = (w.div_ceil(8 * hmax), h.div_ceil(8 * vmax));
                for c in &mut comps {
                    c.bw = mx * c.h * 8;
                    c.bh = my * c.v * 8;
                    c.plane = vec![0; c.bw * c.bh];
                    if progressive {
                        c.coefs = vec![0; c.bw * c.bh];
                    }
                }
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return Err("diese Art JPEG wird nicht unterstützt".into()),
            0xDD => restart = u16be(seg, 0)?,
            0xEE => adobe_rgb = seg.starts_with(b"Adobe") && seg.get(11) == Some(&0),
            0xDA => {
                if comps.is_empty() {
                    return Err("Scan vor dem Bildkopf".into());
                }
                let ns = *seg.first().ok_or("SOS zu kurz")? as usize;
                if ns == 0 || seg.len() < 4 + 2 * ns {
                    return Err("SOS zu kurz".into());
                }
                let end = &seg[1 + 2 * ns..];
                let pass = Pass { from: end[0] as usize, to: end[1] as usize, first: end[2] >> 4 == 0, low: (end[2] & 15) as u32 };
                if progressive && (pass.from > pass.to || pass.to > 63 || pass.low > 13 || pass.from > 0 && ns > 1) {
                    return Err("kaputter Durchgang".into());
                }
                let mut rest = 0u32;
                let mut sc = Vec::new();
                for k in 0..ns {
                    let id = seg[1 + 2 * k];
                    let t = seg[2 + 2 * k];
                    let ci = comps.iter().position(|c| c.id == id).ok_or("unbekannte Komponente")?;
                    sc.push((ci, (t >> 4) as usize & 3, (t & 15) as usize & 3));
                }
                for &(_, td, ta) in &sc {
                    if !progressive && (dc[td].is_none() || ac[ta].is_none()) {
                        return Err("Huffman-Tabelle fehlt".into());
                    }
                }
                let mut bits = Bits { d, pos: i + len, acc: 0, n: 0, marker: false };
                for c in &mut comps {
                    c.pred = 0;
                }
                let mut coef = [0i32; 64];
                let mut block = |bits: &mut Bits, c: &mut Comp, td: usize, ta: usize, bx: usize, by: usize, rest: &mut u32| -> Result<(), String> {
                    if progressive {
                        let at = (by * (c.bw / 8) + bx) * 64;
                        let Some(q) = c.coefs.get_mut(at..at + 64) else { return Ok(()) };
                        return pass.block(bits, q, &mut c.pred, dc[td].as_ref(), ac[ta].as_ref(), rest);
                    }
                    coef.fill(0);
                    let q = &qt[c.tq];
                    let t = bits.decode(dc[td].as_ref().unwrap())?;
                    c.pred += bits.extend(t as u32);
                    coef[0] = c.pred * q[0] as i32;
                    let a = ac[ta].as_ref().unwrap();
                    let mut k = 1;
                    while k < 64 {
                        let rs = bits.decode(a)?;
                        let (r, s) = ((rs >> 4) as usize, (rs & 15) as u32);
                        if s == 0 {
                            if r == 15 {
                                k += 16;
                                continue;
                            }
                            break;
                        }
                        k += r;
                        if k > 63 {
                            break;
                        }
                        coef[ZIGZAG[k]] = bits.extend(s) * q[k] as i32;
                        k += 1;
                    }
                    if (bx + 1) * 8 <= c.bw && (by + 1) * 8 <= c.bh {
                        let off = by * 8 * c.bw + bx * 8;
                        idct(&coef, &table, &mut c.plane[off..], c.bw);
                    }
                    Ok(())
                };
                let mut count = 0usize;
                if ns == 1 {
                    // Nicht verschachtelt: Blöcke nur über die tatsächliche Fläche der Komponente
                    let (ci, td, ta) = sc[0];
                    let c = &mut comps[ci];
                    let cw = (w * c.h).div_ceil(hmax).div_ceil(8);
                    let chh = (h * c.v).div_ceil(vmax).div_ceil(8);
                    for by in 0..chh {
                        for bx in 0..cw {
                            if restart > 0 && count > 0 && count % restart == 0 {
                                bits.restart();
                                rest = 0;
                                c.pred = 0;
                            }
                            block(&mut bits, c, td, ta, bx, by, &mut rest)?;
                            count += 1;
                        }
                    }
                } else {
                    let (mx, my) = (w.div_ceil(8 * hmax), h.div_ceil(8 * vmax));
                    for my_ in 0..my {
                        for mx_ in 0..mx {
                            if restart > 0 && count > 0 && count % restart == 0 {
                                bits.restart();
                                rest = 0;
                                for c in &mut comps {
                                    c.pred = 0;
                                }
                            }
                            for &(ci, td, ta) in &sc {
                                let c = &mut comps[ci];
                                for v in 0..c.v {
                                    for hh in 0..c.h {
                                        block(&mut bits, c, td, ta, mx_ * c.h + hh, my_ * c.v + v, &mut rest)?;
                                    }
                                }
                            }
                            count += 1;
                        }
                    }
                }
                // Hinter den Scan springen: nächsten echten Marker suchen
                let mut p = bits.pos;
                while p + 1 < d.len() && !(d[p] == 0xFF && d[p + 1] != 0 && !(0xD0..=0xD7).contains(&d[p + 1])) {
                    p += 1;
                }
                i = p;
                continue;
            }
            _ => {}
        }
        i += len;
    }
    if comps.is_empty() {
        return Err("kein Bild im JPEG".into());
    }
    if progressive {
        let mut coef = [0i32; 64];
        for c in &mut comps {
            // `coefs` liegt in natürlicher Reihenfolge, die Tabelle im Zickzack
            let mut q = [0i32; 64];
            for (k, z) in ZIGZAG.iter().enumerate() {
                q[*z] = qt[c.tq][k] as i32;
            }
            for (n, b) in c.coefs.chunks(64).enumerate() {
                for (o, (v, q)) in coef.iter_mut().zip(b.iter().zip(&q)) {
                    *o = *v as i32 * q;
                }
                let (bx, by) = (n % (c.bw / 8), n / (c.bw / 8));
                idct(&coef, &table, &mut c.plane[by * 8 * c.bw + bx * 8..], c.bw);
            }
            c.coefs = Vec::new();
        }
    }
    // Farben umrechnen (Unterabtastung: bilinear hochrechnen wäre schöner, nächster Nachbar reicht)
    let mut img = Image::new(w as i32, h as i32);
    let sample = |c: &Comp, x: usize, y: usize| c.plane[(y * c.v / vmax) * c.bw + x * c.h / hmax] as i32;
    for y in 0..h {
        for x in 0..w {
            let (r, g, b) = if comps.len() == 1 {
                let v = sample(&comps[0], x, y);
                (v, v, v)
            } else if adobe_rgb {
                (sample(&comps[0], x, y), sample(&comps[1], x, y), sample(&comps[2], x, y))
            } else {
                let yy = sample(&comps[0], x, y) << 16;
                let cb = sample(&comps[1], x, y) - 128;
                let cr = sample(&comps[2], x, y) - 128;
                ((yy + 91881 * cr) >> 16, (yy - 22554 * cb - 46802 * cr) >> 16, (yy + 116130 * cb) >> 16)
            };
            img.px[y * w + x] = 0xFF00_0000 | (r.clamp(0, 255) as u32) << 16 | (g.clamp(0, 255) as u32) << 8 | b.clamp(0, 255) as u32;
        }
    }
    Ok(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn huffman_kurz() {
        // Zwei Codes der Länge 1: 0 → 5, 1 → 7
        let mut counts = [0u8; 16];
        counts[0] = 2;
        let h = Huff::new(&counts, &[5, 7]);
        let d = [0b0110_0000u8, 0];
        let mut b = Bits { d: &d, pos: 0, acc: 0, n: 0, marker: false };
        assert_eq!(b.decode(&h).unwrap(), 5);
        assert_eq!(b.decode(&h).unwrap(), 7);
        assert_eq!(b.decode(&h).unwrap(), 7);
    }

    /// Mit LUCENT_JPEG=datei.jpg: ein echtes Foto lesen und als PNG ablegen
    #[test]
    fn echtes_foto() {
        let Ok(p) = std::env::var("LUCENT_JPEG") else { return };
        let d = std::fs::read(&p).unwrap();
        let t = std::time::Instant::now();
        let img = decode(&d).unwrap();
        eprintln!("{}x{} in {:?}", img.w, img.h, t.elapsed());
        std::fs::write(format!("{p}.png"), crate::png::encode(&img)).unwrap();
    }
}
