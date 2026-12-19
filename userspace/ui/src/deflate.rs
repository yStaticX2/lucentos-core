//! Verkleinern nach dem Deflate-Verfahren (feste Huffman-Codes, Rücksprünge bis 32 KB).
//! Schnell statt maximal klein: gedacht für Bildschirmfotos.

struct Bits {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Bits {
    fn put(&mut self, v: u32, n: u32) {
        self.acc |= (v as u64) << self.n;
        self.n += n;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    /// Huffman-Codes stehen mit dem höchsten Bit zuerst
    fn code(&mut self, c: u32, n: u32) {
        self.put(c.reverse_bits() >> (32 - n), n);
    }

    fn symbol(&mut self, s: u32) {
        match s {
            0..=143 => self.code(0x30 + s, 8),
            144..=255 => self.code(0x190 + s - 144, 9),
            256..=279 => self.code(s - 256, 7),
            _ => self.code(0xC0 + s - 280, 8),
        }
    }
}

const LEN_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEN_BITS: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];

const HASH: usize = 1 << 15;
const WINDOW: usize = 32768;

pub fn deflate(d: &[u8]) -> Vec<u8> {
    let mut b = Bits { out: Vec::with_capacity(d.len() / 4 + 16), acc: 0, n: 0 };
    b.put(1, 1); // letzter Block
    b.put(1, 2); // feste Codes
    let mut head = vec![u32::MAX; HASH];
    let mut prev = vec![u32::MAX; WINDOW];
    let hash = |i: usize| ((u32::from_le_bytes([d[i], d[i + 1], d[i + 2], 0]).wrapping_mul(0x9E37_79B1)) >> 17) as usize;
    let mut i = 0;
    while i < d.len() {
        let (mut best, mut dist) = (0, 0);
        if i + 3 <= d.len() {
            let max = (d.len() - i).min(258);
            let mut c = head[hash(i)];
            for _ in 0..12 {
                let p = c as usize;
                if c == u32::MAX || p >= i || i - p > WINDOW - 1 {
                    break;
                }
                let l = (0..max).find(|&k| d[p + k] != d[i + k]).unwrap_or(max);
                if l > best {
                    (best, dist) = (l, i - p);
                    if l == max {
                        break;
                    }
                }
                c = prev[p % WINDOW];
            }
        }
        let step = if best >= 3 {
            let s = LEN_BASE.iter().rposition(|&x| x as usize <= best).unwrap_or(0);
            b.symbol(257 + s as u32);
            b.put((best - LEN_BASE[s] as usize) as u32, LEN_BITS[s] as u32);
            let v = dist as u32 - 1;
            let (code, extra) = if v < 4 { (v, 0) } else { let h = 31 - v.leading_zeros(); (2 * h + (v >> (h - 1) & 1), h - 1) };
            b.code(code, 5);
            b.put(v & ((1 << extra) - 1), extra);
            best
        } else {
            b.symbol(d[i] as u32);
            1
        };
        for k in i..i + step {
            if k + 3 <= d.len() {
                let h = hash(k);
                prev[k % WINDOW] = head[h];
                head[h] = k as u32;
            }
        }
        i += step;
    }
    b.symbol(256);
    if b.n > 0 {
        b.put(0, 8 - b.n);
    }
    b.out
}
