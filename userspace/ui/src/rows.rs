//! Pixelzeilen am Stück bearbeiten. Die Schleifen sind so geschrieben, dass der Compiler breite
//! Register nutzt; auf PCs mit AVX2 läuft eine eigene, noch breitere Fassung.

const LO: u32 = 0x00ff_00ff;
const HI: u32 = 0xff00_ff00;

macro_rules! wide {
    ($($(#[$m:meta])* pub fn $n:ident($($a:ident: $t:ty),* $(,)?) $b:block)*) => {$(
        $(#[$m])*
        #[allow(clippy::too_many_arguments)]
        pub fn $n($($a: $t),*) {
            #[inline(always)]
            #[allow(clippy::too_many_arguments)]
            fn body($($a: $t),*) $b
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2")]
                #[allow(clippy::too_many_arguments)]
                unsafe fn avx2($($a: $t),*) {
                    body($($a),*)
                }
                if std::arch::is_x86_feature_detected!("avx2") {
                    // Sicher: Der Prozessor kann AVX2 (eben geprüft)
                    return unsafe { avx2($($a),*) };
                }
            }
            body($($a),*)
        }
    )*};
}

#[inline(always)]
fn over(d: u32, s: u32) -> u32 {
    let sa = s >> 24;
    let inv = 255 - sa;
    let rb = ((d & LO) * inv + 0x0080_0080) >> 8 & LO;
    let ag = ((d >> 8 & LO) * inv + 0x0080_0080) & HI;
    let o = s.wrapping_add(rb | ag);
    if sa == 0 { d } else { o }
}

#[inline(always)]
fn lerp(a: u32, b: u32, t: u32) -> u32 {
    let inv = 256 - t;
    let rb = ((a & LO) * inv + (b & LO) * t) >> 8 & LO;
    let ag = ((a >> 8 & LO) * inv + (b >> 8 & LO) * t) & HI;
    rb | ag
}

#[inline(always)]
pub fn solid(d: u32, c: u32, k: u32) -> u32 {
    let rb = (d & LO) * k >> 8 & LO;
    let g = (d >> 8 & 0xff) * k & 0xff00;
    0xff00_0000 | ((rb | g) + (c & 0x00ff_ffff))
}

wide! {
    /// `src` (vormultipliziert) über `dst` mischen
    pub fn blend(dst: &mut [u32], src: &[u32]) {
        for (d, &s) in dst.iter_mut().zip(src) {
            *d = over(*d, s);
        }
    }

    /// Eine Farbe über die ganze Zeile mischen
    pub fn fill(dst: &mut [u32], c: u32) {
        for d in dst.iter_mut() {
            *d = over(*d, c);
        }
    }

    /// `dst` = Mischung aus `a` (t = 0) und `b` (t = 256)
    pub fn mix(dst: &mut [u32], a: &[u32], b: &[u32], t: u32) {
        for ((d, &a), &b) in dst.iter_mut().zip(a).zip(b) {
            *d = lerp(a, b, t);
        }
    }

    /// `dst` zurück in Richtung `before` blenden (t = 256: `dst` bleibt)
    pub fn fade(dst: &mut [u32], before: &[u32], t: u32) {
        for (d, &b) in dst.iter_mut().zip(before) {
            *d = lerp(b, *d, t);
        }
    }

    /// Zeile auf das Vierfache dehnen, weich. `out` braucht (line.len() + 1) * 4 Pixel; der Pixel p
    /// des vergrößerten Bildes steht an Stelle p + 2.
    pub fn expand4(out: &mut [u32], line: &[u32]) {
        let n = line.len();
        if n == 0 {
            return;
        }
        out[..4].fill(line[0]);
        for (o, w) in out[4..].chunks_exact_mut(4).zip(line.windows(2)) {
            o[0] = lerp(w[0], w[1], 32);
            o[1] = lerp(w[0], w[1], 96);
            o[2] = lerp(w[0], w[1], 160);
            o[3] = lerp(w[0], w[1], 224);
        }
        out[n * 4..n * 4 + 4].fill(line[n - 1]);
    }

    /// Zwei Farbschichten (vormultipliziert, `k` = 256 − Deckkraft) über eine deckende Zeile
    pub fn tint(dst: &mut [u32], src: &[u32], c1: u32, k1: u32, c2: u32, k2: u32) {
        for (d, &s) in dst.iter_mut().zip(src) {
            *d = solid(solid(s, c1, k1), c2, k2);
        }
    }

    /// Waagerechte Unschärfe über je drei Pixel; die beiden Randpixel macht der Aufrufer
    pub fn blur3(out: &mut [u32], src: &[u32]) {
        let n = out.len();
        if n < 3 {
            return;
        }
        let recip = (1u32 << 23).div_ceil(3);
        let (a, b, c) = (&src[..n - 2], &src[1..n - 1], &src[2..n]);
        let out = &mut out[1..n - 1];
        for i in 0..out.len() {
            let rb = (a[i] & LO) + (b[i] & LO) + (c[i] & LO);
            let ag = (a[i] >> 8 & LO) + (b[i] >> 8 & LO) + (c[i] >> 8 & LO);
            out[i] = mean(rb, ag, recip);
        }
    }

    /// Eine Farbe durch eine Maske (0..=255) einmischen
    pub fn mask(dst: &mut [u32], m: &[u8], c: u32) {
        for (d, &m) in dst.iter_mut().zip(m) {
            let f = m as u32 + (m as u32 >> 7);
            let rb = (c & LO) * f >> 8 & LO;
            let ag = (c >> 8 & LO) * f & HI;
            *d = over(*d, rb | ag);
        }
    }

    /// Je zwei Pixel aufaddieren (zwei Farbkanäle pro Summe)
    pub fn sum2(rb: &mut [u32], ag: &mut [u32], row: &[u32]) {
        for ((c, r), a) in row.chunks_exact(2).zip(rb).zip(ag) {
            *r += (c[0] & LO) + (c[1] & LO);
            *a += (c[0] >> 8 & LO) + (c[1] >> 8 & LO);
        }
    }

    /// Je vier Pixel aufaddieren
    pub fn sum4(rb: &mut [u32], ag: &mut [u32], row: &[u32]) {
        for ((c, r), a) in row.chunks_exact(4).zip(rb).zip(ag) {
            *r += (c[0] & LO) + (c[1] & LO) + (c[2] & LO) + (c[3] & LO);
            *a += (c[0] >> 8 & LO) + (c[1] >> 8 & LO) + (c[2] >> 8 & LO) + (c[3] >> 8 & LO);
        }
    }

    /// Summen durch 2^shift teilen
    pub fn average(out: &mut [u32], rb: &[u32], ag: &[u32], shift: u32) {
        for ((o, &r), &a) in out.iter_mut().zip(rb).zip(ag) {
            *o = (r >> shift & LO) | (a >> shift & LO) << 8;
        }
    }

    /// Senkrechte Kastenunschärfe, eine Zeile: Mittelwert ausgeben, Fenster weiterschieben.
    /// `recip` = 2^23 / Breite, aufgerundet
    pub fn slide(out: &mut [u32], rb: &mut [u32], ag: &mut [u32], add: &[u32], sub: &[u32], recip: u32) {
        let n = out.len();
        let (rb, ag, add, sub) = (&mut rb[..n], &mut ag[..n], &add[..n], &sub[..n]);
        for i in 0..n {
            out[i] = mean(rb[i], ag[i], recip);
            rb[i] = (rb[i] + (add[i] & LO)) - (sub[i] & LO);
            ag[i] = (ag[i] + (add[i] >> 8 & LO)) - (sub[i] >> 8 & LO);
        }
    }
}

#[inline(always)]
fn mean(rb: u32, ag: u32, recip: u32) -> u32 {
    let f = |v: u32| (v * recip) >> 23;
    f(ag >> 16) << 24 | f(rb >> 16) << 16 | f(ag & 0xffff) << 8 | f(rb & 0xffff)
}

/// Waagerechte Kastenunschärfe einer Zeile
pub fn box_row(out: &mut [u32], src: &[u32], r: usize, recip: u32) {
    let n = src.len();
    if r == 1 && n >= 3 {
        blur3(out, src);
        for (i, p) in [(0, [src[0], src[0], src[1]]), (n - 1, [src[n - 2], src[n - 1], src[n - 1]])] {
            out[i] = mean(p.iter().map(|p| p & LO).sum(), p.iter().map(|p| p >> 8 & LO).sum(), recip);
        }
        return;
    }
    let (mut rb, mut ag) = (0u32, 0u32);
    for i in 0..=2 * r {
        let p = src[i.saturating_sub(r).min(n - 1)];
        rb += p & LO;
        ag += p >> 8 & LO;
    }
    for (i, o) in out.iter_mut().enumerate() {
        *o = mean(rb, ag, recip);
        let (a, s) = (src[(i + r + 1).min(n - 1)], src[i.saturating_sub(r)]);
        rb = rb + (a & LO) - (s & LO);
        ag = ag + (a >> 8 & LO) - (s >> 8 & LO);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(n: usize, mut x: u32) -> Vec<u32> {
        (0..n)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let a = match x >> 29 {
                    0 => 0,
                    1 => 255,
                    _ => x >> 24,
                };
                let f = |s: u32| (x >> s & 255) * a / 255;
                a << 24 | f(0) << 16 | f(5) << 8 | f(11)
            })
            .collect()
    }

    /// Ganze Zeilen müssen genau dasselbe ergeben wie einzelne Pixel
    #[test]
    fn wie_einzelne_pixel() {
        let (a, b) = (noise(1003, 1), noise(1003, 9));
        let mut d = a.clone();
        blend(&mut d, &b);
        for i in 0..a.len() {
            assert_eq!(d[i], crate::canvas::blend(a[i], b[i]));
        }
        for c in [0, 0xff10_2030, 0x8040_2010] {
            let mut d = a.clone();
            fill(&mut d, c);
            assert!(d.iter().zip(&a).all(|(d, &a)| *d == crate::canvas::blend(a, c)));
        }
        for t in [0, 77, 256] {
            let mut d = vec![0; a.len()];
            mix(&mut d, &a, &b, t);
            assert!((0..a.len()).all(|i| d[i] == crate::canvas::lerp_px(a[i], b[i], t)));
        }
    }
}
