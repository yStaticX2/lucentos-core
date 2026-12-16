//! zstd-Dekoder nach RFC 8878, als `Read`-Adapter (Ausgabe in Stücken, Fenster im Speicher).
//!
//! Unterstützt alles, was gängige zstd-Dateien nutzen: Raw/RLE/komprimierte Blöcke,
//! Huffman-Literale (1 oder 4 Ströme, auch „treeless“), FSE-Sequenzen in allen vier
//! Modi, Wiederholungs-Offsets, Prüfsumme und mehrere/überspringbare Rahmen.
//! Wörterbücher werden nicht unterstützt (kommen in Paketen nicht vor).

use crate::xxh64::Xxh64;
use std::io::{self, Read};

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("zstd: {msg}"))
}

// ------------------------------------------------------------------ Bitleser

/// Liest vorwärts (Tabellenbeschreibungen)
struct Fwd<'a> {
    d: &'a [u8],
    pos: usize,
}

impl Fwd<'_> {
    fn peek(&self, n: u32) -> u64 {
        let byte = self.pos / 8;
        let mut v = [0u8; 8];
        let end = (byte + 8).min(self.d.len());
        if byte < end {
            v[..end - byte].copy_from_slice(&self.d[byte..end]);
        }
        (u64::from_le_bytes(v) >> (self.pos % 8)) & ((1u64 << n) - 1)
    }
    fn read(&mut self, n: u32) -> u64 {
        let v = self.peek(n);
        self.pos += n as usize;
        v
    }
}

/// Liest rückwärts ab dem Markierungsbit (Huffman- und FSE-Ströme)
struct Back<'a> {
    d: &'a [u8],
    pos: isize,
}

impl<'a> Back<'a> {
    fn new(d: &'a [u8]) -> io::Result<Back<'a>> {
        let last = *d.last().ok_or_else(|| bad("leerer Bitstrom"))?;
        if last == 0 {
            return Err(bad("Bitstrom ohne Endmarke"));
        }
        let hb = 7 - last.leading_zeros() as isize;
        Ok(Back { d, pos: (d.len() as isize - 1) * 8 + hb })
    }

    fn get(&self, lo: isize, n: u32) -> u64 {
        if n == 0 {
            return 0;
        }
        if lo < 0 {
            let have = lo + n as isize;
            if have <= 0 {
                return 0;
            }
            return self.get(0, have as u32) << (-lo);
        }
        let byte = (lo / 8) as usize;
        let mut v = [0u8; 8];
        let end = (byte + 8).min(self.d.len());
        if byte < end {
            v[..end - byte].copy_from_slice(&self.d[byte..end]);
        }
        (u64::from_le_bytes(v) >> (lo % 8)) & ((1u64 << n) - 1)
    }

    fn peek(&self, n: u32) -> u64 {
        self.get(self.pos - n as isize, n)
    }

    fn read(&mut self, n: u32) -> u64 {
        let v = self.peek(n);
        self.pos -= n as isize;
        v
    }
}

// ------------------------------------------------------------------ FSE

#[derive(Clone, Copy, Default)]
struct Cell {
    sym: u8,
    bits: u8,
    base: u16,
}

#[derive(Clone, Default)]
struct Fse {
    log: u32,
    t: Vec<Cell>,
}

impl Fse {
    fn build(norm: &[i16], log: u32) -> io::Result<Fse> {
        let size = 1usize << log;
        let mut t = vec![Cell::default(); size];
        let mut next = vec![0u32; norm.len()];
        let mut high = size - 1;
        for (s, &c) in norm.iter().enumerate() {
            if c == -1 {
                t[high].sym = s as u8;
                high = high.wrapping_sub(1);
                next[s] = 1;
            } else {
                next[s] = c.max(0) as u32;
            }
        }
        let step = (size >> 1) + (size >> 3) + 3;
        let mask = size - 1;
        let mut pos = 0usize;
        for (s, &c) in norm.iter().enumerate() {
            for _ in 0..c.max(0) {
                t[pos].sym = s as u8;
                loop {
                    pos = (pos + step) & mask;
                    if high == usize::MAX || pos <= high {
                        break;
                    }
                }
            }
        }
        if pos != 0 {
            return Err(bad("FSE-Tabelle inkonsistent"));
        }
        for c in t.iter_mut() {
            let s = c.sym as usize;
            let ns = next[s];
            next[s] += 1;
            let nb = log - (31 - ns.leading_zeros());
            c.bits = nb as u8;
            c.base = ((ns << nb) as usize - size) as u16;
        }
        Ok(Fse { log, t })
    }

    fn rle(sym: u8) -> Fse {
        Fse { log: 0, t: vec![Cell { sym, bits: 0, base: 0 }] }
    }

    /// Tabellenbeschreibung lesen; gibt Tabelle und verbrauchte Bytes zurück
    fn read(d: &[u8], max_log: u32, max_sym: usize) -> io::Result<(Fse, usize)> {
        let mut r = Fwd { d, pos: 0 };
        let log = r.read(4) as u32 + 5;
        if log > max_log {
            return Err(bad("FSE-Genauigkeit zu hoch"));
        }
        let mut remaining: i32 = (1 << log) + 1;
        let mut threshold: i32 = 1 << log;
        let mut nb = log + 1;
        let mut norm: Vec<i16> = Vec::new();
        let mut prev0 = false;
        while remaining > 1 && norm.len() <= max_sym {
            if prev0 {
                loop {
                    let rep = r.read(2);
                    for _ in 0..rep {
                        norm.push(0);
                    }
                    if rep != 3 {
                        break;
                    }
                }
                if norm.len() > max_sym {
                    break;
                }
            }
            let max = (2 * threshold - 1) - remaining;
            let low = r.peek(nb - 1) as i32;
            let mut count = if low < max {
                r.pos += (nb - 1) as usize;
                low
            } else {
                let v = r.peek(nb) as i32;
                r.pos += nb as usize;
                if v >= threshold {
                    v - max
                } else {
                    v
                }
            };
            count -= 1;
            remaining -= count.abs();
            norm.push(count as i16);
            prev0 = count == 0;
            while remaining < threshold {
                nb -= 1;
                threshold >>= 1;
            }
        }
        if remaining != 1 || norm.len() > max_sym + 1 {
            return Err(bad("FSE-Beschreibung beschädigt"));
        }
        let used = r.pos.div_ceil(8);
        if used > d.len() {
            return Err(bad("FSE-Beschreibung abgeschnitten"));
        }
        Ok((Fse::build(&norm, log)?, used))
    }
}

struct State<'t> {
    t: &'t Fse,
    s: usize,
}

impl<'t> State<'t> {
    fn new(t: &'t Fse, b: &mut Back) -> State<'t> {
        State { t, s: b.read(t.log) as usize }
    }
    fn sym(&self) -> u8 {
        self.t.t[self.s].sym
    }
    fn update(&mut self, b: &mut Back) {
        let c = self.t.t[self.s];
        self.s = c.base as usize + b.read(c.bits as u32) as usize;
    }
}

// ------------------------------------------------------------------ Huffman

#[derive(Clone, Default)]
struct Huf {
    max: u32,
    /// (Symbol, Bitzahl) für jeden Index aus `max` Bits
    t: Vec<(u8, u8)>,
}

impl Huf {
    /// Baumbeschreibung lesen; gibt Tabelle und verbrauchte Bytes zurück
    fn read(d: &[u8]) -> io::Result<(Huf, usize)> {
        let h = *d.first().ok_or_else(|| bad("Huffman-Kopf fehlt"))? as usize;
        let mut w: Vec<u8> = Vec::new();
        let used;
        if h < 128 {
            let data = d.get(1..1 + h).ok_or_else(|| bad("Huffman-Gewichte abgeschnitten"))?;
            let (fse, n) = Fse::read(data, 6, 255)?;
            let mut b = Back::new(&data[n..])?;
            let mut s1 = State::new(&fse, &mut b);
            let mut s2 = State::new(&fse, &mut b);
            loop {
                w.push(s1.sym());
                s1.update(&mut b);
                if b.pos < 0 {
                    w.push(s2.sym());
                    break;
                }
                w.push(s2.sym());
                s2.update(&mut b);
                if b.pos < 0 {
                    w.push(s1.sym());
                    break;
                }
                if w.len() > 255 {
                    return Err(bad("zu viele Huffman-Gewichte"));
                }
            }
            used = 1 + h;
        } else {
            let n = h - 127;
            let bytes = n.div_ceil(2);
            let data = d.get(1..1 + bytes).ok_or_else(|| bad("Huffman-Gewichte abgeschnitten"))?;
            for i in 0..n {
                let b = data[i / 2];
                w.push(if i % 2 == 0 { b >> 4 } else { b & 15 });
            }
            used = 1 + bytes;
        }
        // Letztes Gewicht ergibt sich aus der Summe
        let mut total = 0u32;
        for &x in &w {
            if x > 11 {
                return Err(bad("Huffman-Gewicht zu groß"));
            }
            if x > 0 {
                total += 1 << (x - 1);
            }
        }
        if total == 0 {
            return Err(bad("Huffman-Gewichte leer"));
        }
        let max = 32 - total.leading_zeros();
        let rest = (1u32 << max) - total;
        if !rest.is_power_of_two() {
            return Err(bad("Huffman-Gewichte ergeben keinen Baum"));
        }
        w.push((rest.trailing_zeros() + 1) as u8);
        if max > 11 || w.len() > 256 {
            return Err(bad("Huffman-Baum zu tief"));
        }
        let mut t = vec![(0u8, 0u8); 1 << max];
        let mut pos = 0usize;
        for weight in 1..=max as u8 {
            for (s, &x) in w.iter().enumerate() {
                if x == weight {
                    let n = 1usize << (weight - 1);
                    let nb = (max + 1 - weight as u32) as u8;
                    for e in &mut t[pos..pos + n] {
                        *e = (s as u8, nb);
                    }
                    pos += n;
                }
            }
        }
        Ok((Huf { max, t }, used))
    }

    fn decode(&self, d: &[u8], n: usize, out: &mut Vec<u8>) -> io::Result<()> {
        let mut b = Back::new(d)?;
        for _ in 0..n {
            let (s, nb) = self.t[b.peek(self.max) as usize];
            out.push(s);
            b.pos -= nb as isize;
        }
        if b.pos != 0 {
            return Err(bad("Huffman-Strom passt nicht zur Länge"));
        }
        Ok(())
    }
}

// ------------------------------------------------------------------ Tabellen

const LL_BASE: [(u32, u8); 36] = [
    (0, 0), (1, 0), (2, 0), (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 0), (12, 0), (13, 0), (14, 0), (15, 0),
    (16, 1), (18, 1), (20, 1), (22, 1), (24, 2), (28, 2), (32, 3), (40, 3), (48, 4), (64, 6), (128, 7), (256, 8), (512, 9), (1024, 10),
    (2048, 11), (4096, 12), (8192, 13), (16384, 14), (32768, 15), (65536, 16),
];

const ML_BASE: [(u32, u8); 53] = [
    (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 0), (12, 0), (13, 0), (14, 0), (15, 0), (16, 0), (17, 0), (18, 0),
    (19, 0), (20, 0), (21, 0), (22, 0), (23, 0), (24, 0), (25, 0), (26, 0), (27, 0), (28, 0), (29, 0), (30, 0), (31, 0), (32, 0), (33, 0), (34, 0),
    (35, 1), (37, 1), (39, 1), (41, 1), (43, 2), (47, 2), (51, 3), (59, 3), (67, 4), (83, 4), (99, 5), (131, 7), (259, 8), (515, 9), (1027, 10),
    (2051, 11), (4099, 12), (8195, 13), (16387, 14), (32771, 15), (65539, 16),
];

const LL_DEF: [i16; 36] = [4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1, 1, 1, 1, -1, -1, -1, -1];
const ML_DEF: [i16; 53] = [
    1, 4, 3, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1,
    -1, -1, -1, -1, -1,
];
const OF_DEF: [i16; 29] = [1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1];

// ------------------------------------------------------------------ Dekoder

pub struct Decoder<R: Read> {
    src: R,
    /// Ausgabe samt Fenster (Verlauf für Rückgriffe)
    out: Vec<u8>,
    /// bis hierhin an den Leser gegeben
    given: usize,
    window: usize,
    in_frame: bool,
    last_block: bool,
    checksum: bool,
    xxh: Xxh64,
    reps: [usize; 3],
    huf: Option<Huf>,
    ll: Option<Fse>,
    of: Option<Fse>,
    ml: Option<Fse>,
    done: bool,
    block: Vec<u8>,
}

fn read_full<R: Read>(r: &mut R, buf: &mut [u8]) -> io::Result<bool> {
    let mut got = 0;
    while got < buf.len() {
        let n = r.read(&mut buf[got..])?;
        if n == 0 {
            if got == 0 {
                return Ok(false);
            }
            return Err(bad("Datei endet mitten im Rahmen"));
        }
        got += n;
    }
    Ok(true)
}

impl<R: Read> Decoder<R> {
    pub fn new(src: R) -> Decoder<R> {
        Decoder {
            src,
            out: Vec::new(),
            given: 0,
            window: 0,
            in_frame: false,
            last_block: false,
            checksum: false,
            xxh: Xxh64::default(),
            reps: [1, 4, 8],
            huf: None,
            ll: None,
            of: None,
            ml: None,
            done: false,
            block: Vec::new(),
        }
    }

    /// Rahmenkopf lesen; false am Dateiende
    fn frame_header(&mut self) -> io::Result<bool> {
        loop {
            let mut m = [0u8; 4];
            if !read_full(&mut self.src, &mut m)? {
                return Ok(false);
            }
            let magic = u32::from_le_bytes(m);
            if magic & 0xffff_fff0 == 0x184d_2a50 {
                let mut l = [0u8; 4];
                read_full(&mut self.src, &mut l)?;
                io::copy(&mut (&mut self.src).take(u32::from_le_bytes(l) as u64), &mut io::sink())?;
                continue;
            }
            if magic != 0xfd2f_b528 {
                return Err(bad("keine zstd-Datei"));
            }
            break;
        }
        let mut fhd = [0u8; 1];
        read_full(&mut self.src, &mut fhd)?;
        let f = fhd[0];
        let fcs_flag = f >> 6;
        let single = f & 0x20 != 0;
        self.checksum = f & 4 != 0;
        if f & 8 != 0 {
            return Err(bad("reserviertes Bit gesetzt"));
        }
        if f & 3 != 0 {
            return Err(bad("Wörterbücher werden nicht unterstützt"));
        }
        let mut window = 0usize;
        if !single {
            let mut wd = [0u8; 1];
            read_full(&mut self.src, &mut wd)?;
            let exp = (wd[0] >> 3) as u32 + 10;
            if exp > 31 {
                return Err(bad("Fenster zu groß"));
            }
            let base = 1usize << exp;
            window = base + (base / 8) * (wd[0] & 7) as usize;
        }
        let fcs_len = match fcs_flag {
            0 => single as usize,
            1 => 2,
            2 => 4,
            _ => 8,
        };
        let mut fcs = [0u8; 8];
        read_full(&mut self.src, &mut fcs[..fcs_len])?;
        if single {
            let mut v = u64::from_le_bytes(fcs) as usize;
            if fcs_len == 2 {
                v += 256;
            }
            window = v;
        }
        if window > 1 << 30 {
            return Err(bad("Fenster über 1 GiB"));
        }
        self.window = window.max(1);
        self.in_frame = true;
        self.last_block = false;
        self.xxh = Xxh64::default();
        self.reps = [1, 4, 8];
        self.huf = None;
        self.ll = None;
        self.of = None;
        self.ml = None;
        Ok(true)
    }

    fn next_block(&mut self) -> io::Result<()> {
        let mut h = [0u8; 3];
        read_full(&mut self.src, &mut h)?;
        let h = h[0] as usize | (h[1] as usize) << 8 | (h[2] as usize) << 16;
        self.last_block = h & 1 != 0;
        let size = h >> 3;
        let max = self.window.min(128 * 1024);
        let start = self.out.len();
        match (h >> 1) & 3 {
            0 => {
                if size > max {
                    return Err(bad("Block zu groß"));
                }
                self.out.resize(start + size, 0);
                read_full(&mut self.src, &mut self.out[start..])?;
            }
            1 => {
                if size > max {
                    return Err(bad("Block zu groß"));
                }
                let mut b = [0u8; 1];
                read_full(&mut self.src, &mut b)?;
                self.out.resize(start + size, b[0]);
            }
            2 => {
                if size > max {
                    return Err(bad("Block zu groß"));
                }
                let mut block = std::mem::take(&mut self.block);
                block.resize(size, 0);
                read_full(&mut self.src, &mut block)?;
                let r = self.compressed(&block, max);
                self.block = block;
                r?;
            }
            _ => return Err(bad("reservierter Blocktyp")),
        }
        if self.checksum {
            self.xxh.update(&self.out[start..]);
        }
        if self.last_block {
            self.in_frame = false;
            if self.checksum {
                let mut c = [0u8; 4];
                read_full(&mut self.src, &mut c)?;
                if u32::from_le_bytes(c) != self.xxh.finish() as u32 {
                    return Err(bad("Prüfsumme falsch – Datei beschädigt"));
                }
            }
        }
        Ok(())
    }

    fn literals(&mut self, d: &[u8], lit: &mut Vec<u8>) -> io::Result<usize> {
        let b0 = *d.first().ok_or_else(|| bad("Literale fehlen"))?;
        let typ = b0 & 3;
        let sf = (b0 >> 2) & 3;
        let byte = |i: usize| -> io::Result<usize> { d.get(i).map(|x| *x as usize).ok_or_else(|| bad("Literal-Kopf abgeschnitten")) };
        if typ < 2 {
            let (regen, hl) = match sf {
                0 | 2 => ((b0 >> 3) as usize, 1),
                1 => ((b0 >> 4) as usize + (byte(1)? << 4), 2),
                _ => ((b0 >> 4) as usize + (byte(1)? << 4) + (byte(2)? << 12), 3),
            };
            if typ == 0 {
                lit.extend_from_slice(d.get(hl..hl + regen).ok_or_else(|| bad("Literale abgeschnitten"))?);
                return Ok(hl + regen);
            }
            let v = byte(hl)? as u8;
            lit.resize(regen, v);
            return Ok(hl + 1);
        }
        let (streams, regen, comp, hl) = match sf {
            0 | 1 => {
                let v = byte(0)? | byte(1)? << 8 | byte(2)? << 16;
                (if sf == 0 { 1 } else { 4 }, (v >> 4) & 0x3ff, v >> 14, 3)
            }
            2 => {
                let v = byte(0)? | byte(1)? << 8 | byte(2)? << 16 | byte(3)? << 24;
                (4, (v >> 4) & 0x3fff, v >> 18, 4)
            }
            _ => {
                let v = byte(0)? | byte(1)? << 8 | byte(2)? << 16 | byte(3)? << 24 | byte(4)? << 32;
                (4, (v >> 4) & 0x3ffff, v >> 22, 5)
            }
        };
        let mut data = d.get(hl..hl + comp).ok_or_else(|| bad("Literale abgeschnitten"))?;
        if typ == 2 {
            let (h, n) = Huf::read(data)?;
            self.huf = Some(h);
            data = &data[n..];
        }
        let huf = self.huf.as_ref().ok_or_else(|| bad("Huffman-Tabelle fehlt"))?;
        if streams == 1 {
            huf.decode(data, regen, lit)?;
        } else {
            if data.len() < 6 {
                return Err(bad("Sprungtabelle fehlt"));
            }
            let s1 = u16::from_le_bytes([data[0], data[1]]) as usize;
            let s2 = u16::from_le_bytes([data[2], data[3]]) as usize;
            let s3 = u16::from_le_bytes([data[4], data[5]]) as usize;
            let rest = &data[6..];
            if s1 + s2 + s3 > rest.len() {
                return Err(bad("Sprungtabelle beschädigt"));
            }
            let per = regen.div_ceil(4);
            if per * 3 > regen {
                return Err(bad("Literal-Länge passt nicht zu 4 Strömen"));
            }
            huf.decode(&rest[..s1], per, lit)?;
            huf.decode(&rest[s1..s1 + s2], per, lit)?;
            huf.decode(&rest[s1 + s2..s1 + s2 + s3], per, lit)?;
            huf.decode(&rest[s1 + s2 + s3..], regen - 3 * per, lit)?;
        }
        Ok(hl + comp)
    }

    fn table(mode: u8, d: &[u8], pos: &mut usize, prev: &mut Option<Fse>, def: &[i16], def_log: u32, max_log: u32) -> io::Result<()> {
        match mode {
            0 => *prev = Some(Fse::build(def, def_log)?),
            1 => {
                let s = *d.get(*pos).ok_or_else(|| bad("RLE-Symbol fehlt"))?;
                if s as usize >= def.len() {
                    return Err(bad("RLE-Symbol ungültig"));
                }
                *prev = Some(Fse::rle(s));
                *pos += 1;
            }
            2 => {
                let (t, n) = Fse::read(&d[*pos..], max_log, def.len() - 1)?;
                *prev = Some(t);
                *pos += n;
            }
            _ => {
                if prev.is_none() {
                    return Err(bad("Wiederholung ohne vorherige Tabelle"));
                }
            }
        }
        Ok(())
    }

    fn compressed(&mut self, d: &[u8], max: usize) -> io::Result<()> {
        let mut lit = Vec::with_capacity(max);
        let mut pos = self.literals(d, &mut lit)?;
        let b0 = *d.get(pos).ok_or_else(|| bad("Sequenzkopf fehlt"))? as usize;
        let byte = |i: usize| -> io::Result<usize> { d.get(i).map(|x| *x as usize).ok_or_else(|| bad("Sequenzkopf abgeschnitten")) };
        let nseq = if b0 < 128 {
            pos += 1;
            b0
        } else if b0 < 255 {
            pos += 2;
            ((b0 - 128) << 8) + byte(pos - 1)?
        } else {
            pos += 3;
            byte(pos - 2)? + (byte(pos - 1)? << 8) + 0x7f00
        };
        let start = self.out.len();
        if nseq == 0 {
            self.out.extend_from_slice(&lit);
            return self.check_block(start, max);
        }
        let modes = byte(pos)? as u8;
        pos += 1;
        if modes & 3 != 0 {
            return Err(bad("reservierte Bits im Sequenzkopf"));
        }
        Self::table(modes >> 6, d, &mut pos, &mut self.ll, &LL_DEF, 6, 9)?;
        Self::table((modes >> 4) & 3, d, &mut pos, &mut self.of, &OF_DEF, 5, 8)?;
        Self::table((modes >> 2) & 3, d, &mut pos, &mut self.ml, &ML_DEF, 6, 9)?;
        let (llt, oft, mlt) = (self.ll.as_ref().unwrap(), self.of.as_ref().unwrap(), self.ml.as_ref().unwrap());
        let mut b = Back::new(d.get(pos..).ok_or_else(|| bad("Sequenzen fehlen"))?)?;
        let mut ll = State::new(llt, &mut b);
        let mut of = State::new(oft, &mut b);
        let mut ml = State::new(mlt, &mut b);
        let mut lp = 0usize;
        for i in 0..nseq {
            let (oc, mc, lc) = (of.sym() as u32, ml.sym() as usize, ll.sym() as usize);
            if oc > 31 || mc >= ML_BASE.len() || lc >= LL_BASE.len() {
                return Err(bad("Sequenzcode ungültig"));
            }
            let ofv = (1usize << oc) + b.read(oc) as usize;
            let (mb, mbits) = ML_BASE[mc];
            let mlen = mb as usize + b.read(mbits as u32) as usize;
            let (lb, lbits) = LL_BASE[lc];
            let llen = lb as usize + b.read(lbits as u32) as usize;
            // Wiederholungs-Offsets
            let offset = if ofv > 3 {
                let o = ofv - 3;
                self.reps = [o, self.reps[0], self.reps[1]];
                o
            } else {
                let r = ofv + (llen == 0) as usize;
                match r {
                    1 => self.reps[0],
                    2 => {
                        let o = self.reps[1];
                        self.reps = [o, self.reps[0], self.reps[2]];
                        o
                    }
                    3 => {
                        let o = self.reps[2];
                        self.reps = [o, self.reps[0], self.reps[1]];
                        o
                    }
                    _ => {
                        let o = self.reps[0].wrapping_sub(1);
                        if o == 0 {
                            return Err(bad("Offset 0"));
                        }
                        self.reps = [o, self.reps[0], self.reps[1]];
                        o
                    }
                }
            };
            if i + 1 < nseq {
                ll.update(&mut b);
                ml.update(&mut b);
                of.update(&mut b);
            }
            // Ausführen
            let l = lit.get(lp..lp + llen).ok_or_else(|| bad("mehr Literale verlangt als vorhanden"))?;
            self.out.extend_from_slice(l);
            lp += llen;
            if offset > self.out.len() || offset == 0 {
                return Err(bad("Rückgriff vor den Anfang"));
            }
            let from = self.out.len() - offset;
            if offset >= mlen {
                self.out.extend_from_within(from..from + mlen);
            } else {
                for k in 0..mlen {
                    let c = self.out[from + k];
                    self.out.push(c);
                }
            }
        }
        if b.pos != 0 {
            return Err(bad("Sequenzstrom passt nicht"));
        }
        self.out.extend_from_slice(&lit[lp..]);
        self.check_block(start, max)
    }

    fn check_block(&self, start: usize, max: usize) -> io::Result<()> {
        if self.out.len() - start > max {
            return Err(bad("Block größer als erlaubt"));
        }
        Ok(())
    }
}

impl<R: Read> Read for Decoder<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.given >= self.out.len() {
            if self.done {
                return Ok(0);
            }
            // Verlauf auf das Fenster kürzen, bevor neue Daten kommen
            if self.out.len() > self.window + (1 << 20) {
                let drop = self.out.len() - self.window;
                self.out.drain(..drop);
                self.given -= drop;
            }
            if !self.in_frame {
                if !self.frame_header()? {
                    self.done = true;
                    return Ok(0);
                }
                self.out.clear();
                self.given = 0;
            }
            self.next_block()?;
        }
        let n = buf.len().min(self.out.len() - self.given);
        buf[..n].copy_from_slice(&self.out[self.given..self.given + n]);
        self.given += n;
        Ok(n)
    }
}
