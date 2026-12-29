//! Fotos für Bildvorschau und Hintergrund: Format erkennen, Drehung der Kamera beachten,
//! verkleinerte Fassungen vorrechnen. JPEG und PNG liest VitreOS selbst, den Rest wandelt ein
//! Programm im Arch-Container um, wenn es da ist.

use crate::canvas::Image;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

/// Größte Kante eines PNGs, das als Foto geöffnet wird
const MAX: usize = 16384;

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Programm, das dieses Format in PNG umwandelt
fn helper(ext: &str) -> Option<&'static str> {
    match ext {
        "svg" => Some("rsvg-convert"),
        "gif" | "webp" | "bmp" | "heic" | "heif" | "avif" | "tif" | "tiff" | "ico" => Some("ffmpeg"),
        _ => None,
    }
}

/// Kann die Bildvorschau diese Datei zeigen?
pub fn readable(p: &Path) -> bool {
    let e = ext(p);
    matches!(e.as_str(), "png" | "jpg" | "jpeg" | "jfif") || helper(&e).is_some_and(|h| Path::new("/data/arch/usr/bin").join(h).exists())
}

/// Video, das die Medienvorschau abspielt
pub fn is_video(p: &Path) -> bool {
    matches!(ext(p).as_str(), "mp4" | "m4v" | "mkv" | "webm" | "mov" | "avi")
}

/// Bilddaten lesen, aufrecht gedreht
pub fn read(d: &[u8]) -> Result<Image, String> {
    if crate::jpeg::is_jpeg(d) {
        return Ok(upright(crate::jpeg::decode(d)?, crate::jpeg::orientation(d)));
    }
    crate::png::decode_max(d, MAX).ok_or_else(|| "kein lesbares PNG oder JPEG".into())
}

pub fn open(p: &Path) -> Result<Image, String> {
    let d = std::fs::read(p).map_err(|e| format!("Datei nicht lesbar: {e}"))?;
    // Der Inhalt zählt, nicht der Name: manches „.webp“ ist in Wahrheit ein JPEG
    match (read(&d), helper(&ext(p))) {
        (Err(_), Some(h)) => convert(h, p),
        (r, _) => r,
    }
}

fn convert(prog: &str, p: &Path) -> Result<Image, String> {
    let mut c = Command::new("/bin/lucent-box");
    c.args(["run", prog]);
    if prog == "ffmpeg" {
        c.args(["-v", "error", "-i"]).arg(p).args(["-frames:v", "1", "-f", "image2pipe", "-c:v", "png", "-"]);
    } else {
        c.args(["-a", "-w", "2000", "-h", "2000"]).arg(p);
    }
    let fail = || "Dieses Bildformat lässt sich nicht lesen".to_string();
    let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_| fail())?;
    let mut d = Vec::new();
    if let Some(o) = child.stdout.take() {
        let _ = o.take(400 << 20).read_to_end(&mut d);
    }
    let _ = child.wait();
    crate::png::decode_max(&d, MAX).ok_or_else(fail)
}

/// Eine Vierteldrehung im Uhrzeigersinn
pub fn turn(i: &Image) -> Image {
    let mut o = Image::new(i.h, i.w);
    // In Kacheln, sonst springt jeder Zugriff in eine andere Speicherseite
    const B: i32 = 32;
    for ty in (0..i.h).step_by(B as usize) {
        for tx in (0..i.w).step_by(B as usize) {
            for y in ty..(ty + B).min(i.h) {
                for x in tx..(tx + B).min(i.w) {
                    o.px[(x * i.h + i.h - 1 - y) as usize] = i.px[(y * i.w + x) as usize];
                }
            }
        }
    }
    o
}

fn mirror(mut i: Image) -> Image {
    if i.w > 0 {
        i.px.chunks_mut(i.w as usize).for_each(|r| r.reverse());
    }
    i
}

/// Lage der Kamera (EXIF, 1 bis 8) ausgleichen
fn upright(i: Image, o: u8) -> Image {
    match o {
        2 => mirror(i),
        3 => turn(&turn(&i)),
        4 => mirror(turn(&turn(&i))),
        5 => mirror(turn(&i)),
        6 => turn(&i),
        7 => mirror(turn(&turn(&turn(&i)))),
        8 => turn(&turn(&turn(&i))),
        _ => i,
    }
}

/// Auf die Hälfte (Mittel aus 2×2; eine überzählige Zeile oder Spalte zählt einfach)
fn half(i: &Image) -> Image {
    let (w, h) = ((i.w / 2).max(1), (i.h / 2).max(1));
    let mut o = Image::new(w, h);
    for y in 0..h {
        let (a, b) = (2 * y.min(i.h - 1), (2 * y + 1).min(i.h - 1));
        let (a, b) = (&i.px[(a * i.w) as usize..][..i.w as usize], &i.px[(b * i.w) as usize..][..i.w as usize]);
        for x in 0..w as usize {
            let r = (2 * x + 1).min(i.w as usize - 1);
            let q = [a[2 * x.min(r)], a[r], b[2 * x.min(r)], b[r]];
            // Je zwei Kanäle auf einmal
            let s = |m: u32, sh: u32| ((q.iter().map(|v| (v >> sh) & m).sum::<u32>() + 0x0002_0002) >> 2) & m;
            o.px[y as usize * w as usize + x] = s(0x00FF_00FF, 0) | s(0x00FF_00FF, 8) << 8;
        }
    }
    o
}

/// Das Bild und immer kleinere Fassungen: so bleibt es verkleinert scharf und schnell
pub fn levels(i: Image) -> Vec<Image> {
    let mut v = vec![i];
    while v.last().is_some_and(|l| l.w.max(l.h) > 512) {
        v.push(half(v.last().unwrap()));
    }
    v
}

/// So oft halbieren, dass die lange Kante gerade noch mindestens `edge` misst
pub fn halves(mut i: Image, edge: i32) -> Image {
    while i.w.max(i.h) / 2 >= edge.max(1) {
        i = half(&i);
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drehen() {
        let i = Image { w: 3, h: 2, px: vec![1, 2, 3, 4, 5, 6] };
        let t = turn(&i);
        assert_eq!((t.w, t.h, t.px.clone()), (2, 3, vec![4, 1, 5, 2, 6, 3]));
        assert_eq!(upright(i.clone(), 3).px, [6, 5, 4, 3, 2, 1]);
        assert_eq!(upright(i.clone(), 2).px, [3, 2, 1, 6, 5, 4]);
        assert_eq!(upright(i.clone(), 4).px, [4, 5, 6, 1, 2, 3]);
        assert_eq!(upright(i.clone(), 5).px, [1, 4, 2, 5, 3, 6], "an der Diagonale gespiegelt");
        assert_eq!(upright(i, 8).px, [3, 6, 2, 5, 1, 4]);
    }

    #[test]
    fn halbieren() {
        let i = Image { w: 1025, h: 3, px: vec![0xFF80_4020; 1025 * 3] };
        let v = levels(i);
        assert_eq!(v.iter().map(|l| (l.w, l.h)).collect::<Vec<_>>(), [(1025, 3), (512, 1)]);
        assert!(v[1].px.iter().all(|&p| p == 0xFF80_4020));
        assert!(readable(Path::new("/a/B.JPG")) && !readable(Path::new("/a/b.txt")));
    }
}
