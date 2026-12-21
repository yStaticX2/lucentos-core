//! Tonspektrum für den Equalizer: aus den letzten Abtastwerten je Tonhöhe eine Säule.

/// Säulen von tief nach hoch
pub const BANDS: usize = 40;
pub const RATE: u32 = 22050;
const N: usize = 1024;

pub struct Spectrum {
    ring: Vec<f32>,
    /// Lauteste Stelle der letzten Sekunden: leise Musik soll auch ausschlagen
    top: f32,
}

impl Default for Spectrum {
    fn default() -> Self {
        Spectrum { ring: vec![0.0; N], top: 0.35 }
    }
}

impl Spectrum {
    /// Neue Abtastwerte (-1..1) anhängen
    pub fn push(&mut self, s: &[f32]) {
        let s = &s[s.len().saturating_sub(N)..];
        self.ring.drain(..s.len());
        self.ring.extend_from_slice(s);
    }

    /// Höhe jeder Säule, 0..1
    pub fn bands(&mut self) -> [f32; BANDS] {
        let mut re: Vec<f32> = self.ring.iter().enumerate().map(|(i, v)| v * (0.5 - 0.5 * (i as f32 / N as f32 * std::f32::consts::TAU).cos())).collect();
        let mut im = vec![0.0f32; N];
        fft(&mut re, &mut im);
        // 1,0 = reiner Ton mit voller Lautstärke
        let mag: Vec<f32> = (0..N / 2).map(|i| re[i].hypot(im[i]) / (N as f32 / 4.0)).collect();
        let (lo, hi) = (45.0f32, 9500.0f32);
        let edge = |i: usize| lo * (hi / lo).powf(i as f32 / BANDS as f32) * N as f32 / RATE as f32;
        let mut out = [0.0; BANDS];
        for (i, o) in out.iter_mut().enumerate() {
            let (a, b) = (edge(i), edge(i + 1));
            // Tiefe Säulen sind schmaler als eine Stelle des Spektrums: dazwischen ablesen
            let at = |f: f32| {
                let n = (f as usize).min(N / 2 - 2);
                mag[n] + (mag[n + 1] - mag[n]) * (f - n as f32).clamp(0.0, 1.0)
            };
            let mut m = at((a + b) / 2.0);
            for v in mag.iter().take(b as usize + 1).skip(a.ceil() as usize) {
                m = m.max(*v);
            }
            // Musik wird nach oben hin leiser: ausgleichen
            let db = 20.0 * m.max(1e-6).log10() + 16.0 * i as f32 / BANDS as f32;
            *o = ((db + 62.0) / 58.0).clamp(0.0, 1.0);
        }
        let max = out.iter().fold(0.0f32, |a, b| a.max(*b));
        self.top = if max > self.top { max } else { (self.top * 0.996).max(0.35) };
        for o in &mut out {
            *o = (*o / self.top).powf(1.5);
        }
        out
    }
}

/// Schnelle Fouriertransformation, Länge eine Zweierpotenz
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let (s, c) = (-std::f32::consts::TAU / len as f32).sin_cos();
        for start in (0..n).step_by(len) {
            let (mut wr, mut wi) = (1.0f32, 0.0f32);
            for k in start..start + len / 2 {
                let o = k + len / 2;
                let (tr, ti) = (re[o] * wr - im[o] * wi, re[o] * wi + im[o] * wr);
                (re[o], im[o]) = (re[k] - tr, im[k] - ti);
                re[k] += tr;
                im[k] += ti;
                (wr, wi) = (wr * c - wi * s, wr * s + wi * c);
            }
        }
        len *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ton_trifft_seine_saeule() {
        for hz in [100.0f32, 440.0, 1000.0, 5000.0] {
            let mut s = Spectrum::default();
            let wave: Vec<f32> = (0..3000).map(|i| (i as f32 * hz / RATE as f32 * std::f32::consts::TAU).sin() * 0.4).collect();
            s.push(&wave);
            let b = s.bands();
            let max = (0..BANDS).max_by(|x, y| b[*x].total_cmp(&b[*y])).unwrap();
            let want = (hz / 45.0).ln() / (9500.0f32 / 45.0).ln() * BANDS as f32;
            assert!((max as f32 + 0.5 - want).abs() < 2.6, "{hz} Hz: Säule {max}, erwartet {want}");
            assert!(b[max] > 0.8);
            // Weit weg davon ist Ruhe
            let far = if max > BANDS / 2 { 2 } else { BANDS - 3 };
            assert!(b[far] < 0.3, "{hz}: {}", b[far]);
        }
        let mut s = Spectrum::default();
        s.push(&[0.0; 2000]);
        assert!(s.bands().iter().all(|b| *b == 0.0));
    }
}
