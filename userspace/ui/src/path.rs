//! SVG-Pfade: Lesen (`d`-Attribut), in Linienzüge zerlegen, füllen und als Kontur zeichnen.
//!
//! Unterstützt: M L H V C S Q T A Z – absolut und relativ. Damit lassen sich die Symbole
//! aus dem LucentOS-Vorbild 1:1 übernehmen.

use crate::raster::{Pt, Rasterizer};

/// Ein Pfad als Liste von Linienzügen (bereits in Geraden zerlegt).
#[derive(Clone, Debug, Default)]
pub struct Path {
    pub polys: Vec<Poly>,
}

#[derive(Clone, Debug, Default)]
pub struct Poly {
    pub pts: Vec<Pt>,
    pub closed: bool,
}

const TOL: f32 = 0.12; // Zerlegungsgenauigkeit in Pfad-Einheiten (24er-Raster)

impl Path {
    pub fn parse(d: &str) -> Path {
        let mut p = Parser { s: d.as_bytes(), i: 0 };
        let mut path = Path::default();
        let mut cur = Pt::default();
        let mut start = Pt::default();
        let mut last_ctrl: Option<Pt> = None; // für S/T
        let mut cmd = b'M';
        let mut poly = Poly::default();

        loop {
            p.skip_ws();
            if p.i >= p.s.len() {
                break;
            }
            let c = p.s[p.i];
            if c.is_ascii_alphabetic() {
                cmd = c;
                p.i += 1;
            }
            let rel = cmd.is_ascii_lowercase();
            let base = if rel { cur } else { Pt::default() };
            let up = cmd.to_ascii_uppercase();
            match up {
                b'M' => {
                    let (Some(x), Some(y)) = (p.num(), p.num()) else { break };
                    if poly.pts.len() > 1 {
                        path.polys.push(std::mem::take(&mut poly));
                    }
                    poly = Poly::default();
                    cur = Pt::new(base.x + x, base.y + y);
                    start = cur;
                    poly.pts.push(cur);
                    // Folgende Koordinatenpaare gelten als L.
                    cmd = if rel { b'l' } else { b'L' };
                    last_ctrl = None;
                }
                b'L' => {
                    let (Some(x), Some(y)) = (p.num(), p.num()) else { break };
                    cur = Pt::new(base.x + x, base.y + y);
                    poly.pts.push(cur);
                    last_ctrl = None;
                }
                b'H' => {
                    let Some(x) = p.num() else { break };
                    cur = Pt::new(if rel { cur.x + x } else { x }, cur.y);
                    poly.pts.push(cur);
                    last_ctrl = None;
                }
                b'V' => {
                    let Some(y) = p.num() else { break };
                    cur = Pt::new(cur.x, if rel { cur.y + y } else { y });
                    poly.pts.push(cur);
                    last_ctrl = None;
                }
                b'C' | b'S' => {
                    let c1 = if up == b'C' {
                        let (Some(x), Some(y)) = (p.num(), p.num()) else { break };
                        Pt::new(base.x + x, base.y + y)
                    } else {
                        last_ctrl.map(|c| Pt::new(2.0 * cur.x - c.x, 2.0 * cur.y - c.y)).unwrap_or(cur)
                    };
                    let (Some(x2), Some(y2), Some(x), Some(y)) = (p.num(), p.num(), p.num(), p.num()) else { break };
                    let c2 = Pt::new(base.x + x2, base.y + y2);
                    let end = Pt::new(base.x + x, base.y + y);
                    cubic(&mut poly.pts, cur, c1, c2, end);
                    last_ctrl = Some(c2);
                    cur = end;
                }
                b'Q' | b'T' => {
                    let c1 = if up == b'Q' {
                        let (Some(x), Some(y)) = (p.num(), p.num()) else { break };
                        Pt::new(base.x + x, base.y + y)
                    } else {
                        last_ctrl.map(|c| Pt::new(2.0 * cur.x - c.x, 2.0 * cur.y - c.y)).unwrap_or(cur)
                    };
                    let (Some(x), Some(y)) = (p.num(), p.num()) else { break };
                    let end = Pt::new(base.x + x, base.y + y);
                    // Quadratische Kurve als kubische darstellen.
                    let q1 = cur.lerp(c1, 2.0 / 3.0);
                    let q2 = end.lerp(c1, 2.0 / 3.0);
                    cubic(&mut poly.pts, cur, q1, q2, end);
                    last_ctrl = Some(c1);
                    cur = end;
                }
                b'A' => {
                    let (Some(rx), Some(ry), Some(rot)) = (p.num(), p.num(), p.num()) else { break };
                    let (Some(large), Some(sweep)) = (p.flag(), p.flag()) else { break };
                    let (Some(x), Some(y)) = (p.num(), p.num()) else { break };
                    let end = Pt::new(base.x + x, base.y + y);
                    arc(&mut poly.pts, cur, rx, ry, rot, large, sweep, end);
                    cur = end;
                    last_ctrl = None;
                }
                b'Z' => {
                    poly.closed = true;
                    if poly.pts.len() > 1 {
                        path.polys.push(std::mem::take(&mut poly));
                    }
                    cur = start;
                    poly.pts.push(cur);
                    last_ctrl = None;
                }
                _ => {
                    p.i += 1; // unbekannt: überspringen
                }
            }
        }
        if poly.pts.len() > 1 {
            path.polys.push(poly);
        }
        path
    }

    /// Kreis als Pfad.
    pub fn circle(cx: f32, cy: f32, r: f32) -> Path {
        let n = (r * 6.0).clamp(16.0, 96.0) as usize;
        let pts = (0..n)
            .map(|i| {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                Pt::new(cx + r * a.cos(), cy + r * a.sin())
            })
            .collect();
        Path { polys: vec![Poly { pts, closed: true }] }
    }

    /// Abgerundetes Rechteck als Pfad.
    pub fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
        let r = r.min(w / 2.0).min(h / 2.0);
        let mut pts = Vec::new();
        let corners = [(x + w - r, y + r, -0.25), (x + w - r, y + h - r, 0.0), (x + r, y + h - r, 0.25), (x + r, y + r, 0.5)];
        for (cx, cy, start) in corners {
            for i in 0..=8 {
                let a = (start + i as f32 / 8.0 * 0.25) * std::f32::consts::TAU;
                pts.push(Pt::new(cx + r * a.cos(), cy + r * a.sin()));
            }
        }
        Path { polys: vec![Poly { pts, closed: true }] }
    }

    pub fn extend(&mut self, other: Path) {
        self.polys.extend(other.polys);
    }

    /// Füllmaske in Zielgröße erzeugen. `scale` rechnet Pfad-Einheiten in Pixel um.
    pub fn fill_mask(&self, w: usize, h: usize, scale: f32, dx: f32, dy: f32) -> Vec<u8> {
        let mut r = Rasterizer::new(w, h);
        for poly in &self.polys {
            let n = poly.pts.len();
            for i in 0..n {
                let a = poly.pts[i];
                let b = poly.pts[(i + 1) % n]; // Füllen schließt immer
                r.line(
                    Pt::new(a.x * scale + dx, a.y * scale + dy),
                    Pt::new(b.x * scale + dx, b.y * scale + dy),
                );
            }
        }
        r.into_mask()
    }

    /// Kontur mit runden Enden und Ecken als Maske (Abstand zu den Segmenten).
    pub fn stroke_mask(&self, w: usize, h: usize, scale: f32, dx: f32, dy: f32, width: f32) -> Vec<u8> {
        let mut segs: Vec<(Pt, Pt)> = Vec::new();
        for poly in &self.polys {
            let pts: Vec<Pt> = poly.pts.iter().map(|p| Pt::new(p.x * scale + dx, p.y * scale + dy)).collect();
            for s in pts.windows(2) {
                segs.push((s[0], s[1]));
            }
            if poly.closed && pts.len() > 2 {
                segs.push((pts[pts.len() - 1], pts[0]));
            }
        }
        let hw = width * scale / 2.0;
        let mut out = vec![0u8; w * h];
        for (a, b) in &segs {
            // Nur den Bereich um das Segment untersuchen.
            let x0 = (a.x.min(b.x) - hw - 1.0).floor().max(0.0) as usize;
            let x1 = ((a.x.max(b.x) + hw + 1.0).ceil() as usize).min(w);
            let y0 = (a.y.min(b.y) - hw - 1.0).floor().max(0.0) as usize;
            let y1 = ((a.y.max(b.y) + hw + 1.0).ceil() as usize).min(h);
            for y in y0..y1 {
                for x in x0..x1 {
                    let d = seg_dist(Pt::new(x as f32 + 0.5, y as f32 + 0.5), *a, *b);
                    let cov = ((hw + 0.5 - d).clamp(0.0, 1.0) * 255.0) as u8;
                    let o = &mut out[y * w + x];
                    *o = (*o).max(cov);
                }
            }
        }
        out
    }
}

fn seg_dist(p: Pt, a: Pt, b: Pt) -> f32 {
    let (abx, aby) = (b.x - a.x, b.y - a.y);
    let len2 = abx * abx + aby * aby;
    let t = if len2 > 0.0 { (((p.x - a.x) * abx + (p.y - a.y) * aby) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (cx, cy) = (a.x + abx * t - p.x, a.y + aby * t - p.y);
    (cx * cx + cy * cy).sqrt()
}

fn cubic(out: &mut Vec<Pt>, p0: Pt, p1: Pt, p2: Pt, p3: Pt) {
    let len = dist(p0, p1) + dist(p1, p2) + dist(p2, p3);
    let n = ((len / TOL).sqrt() as usize).clamp(2, 48);
    for i in 1..=n {
        let t = i as f32 / n as f32;
        let a = p0.lerp(p1, t);
        let b = p1.lerp(p2, t);
        let c = p2.lerp(p3, t);
        out.push(a.lerp(b, t).lerp(b.lerp(c, t), t));
    }
}

fn dist(a: Pt, b: Pt) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

/// SVG-Bogen (Endpunkt-Parametrisierung → Mittelpunkt), nach SVG 1.1, Anhang F.6.
#[allow(clippy::too_many_arguments)]
fn arc(out: &mut Vec<Pt>, p0: Pt, rx: f32, ry: f32, rot_deg: f32, large: bool, sweep: bool, p1: Pt) {
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx == 0.0 || ry == 0.0 || p0 == p1 {
        out.push(p1);
        return;
    }
    let phi = rot_deg.to_radians();
    let (sp, cp) = phi.sin_cos();
    let dx = (p0.x - p1.x) / 2.0;
    let dy = (p0.y - p1.y) / 2.0;
    let x1 = cp * dx + sp * dy;
    let y1 = -sp * dx + cp * dy;
    let lambda = x1 * x1 / (rx * rx) + y1 * y1 / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    let num = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
    let den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let mut coef = (num / den).max(0.0).sqrt();
    if large == sweep {
        coef = -coef;
    }
    let cxp = coef * rx * y1 / ry;
    let cyp = -coef * ry * x1 / rx;
    let cx = cp * cxp - sp * cyp + (p0.x + p1.x) / 2.0;
    let cy = sp * cxp + cp * cyp + (p0.y + p1.y) / 2.0;
    let ang = |ux: f32, uy: f32, vx: f32, vy: f32| {
        let a = (ux * vx + uy * vy) / ((ux * ux + uy * uy).sqrt() * (vx * vx + vy * vy).sqrt());
        let s = if ux * vy - uy * vx < 0.0 { -1.0 } else { 1.0 };
        s * a.clamp(-1.0, 1.0).acos()
    };
    let th1 = ang(1.0, 0.0, (x1 - cxp) / rx, (y1 - cyp) / ry);
    let mut dth = ang((x1 - cxp) / rx, (y1 - cyp) / ry, (-x1 - cxp) / rx, (-y1 - cyp) / ry);
    if !sweep && dth > 0.0 {
        dth -= std::f32::consts::TAU;
    } else if sweep && dth < 0.0 {
        dth += std::f32::consts::TAU;
    }
    let n = ((dth.abs() * rx.max(ry) / TOL).sqrt() as usize).clamp(4, 64);
    for i in 1..=n {
        let t = th1 + dth * i as f32 / n as f32;
        let (st, ct) = t.sin_cos();
        out.push(Pt::new(cx + rx * ct * cp - ry * st * sp, cy + rx * ct * sp + ry * st * cp));
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn skip_ws(&mut self) {
        while self.i < self.s.len() && (self.s[self.i].is_ascii_whitespace() || self.s[self.i] == b',') {
            self.i += 1;
        }
    }
    fn num(&mut self) -> Option<f32> {
        self.skip_ws();
        let start = self.i;
        let s = self.s;
        if self.i < s.len() && (s[self.i] == b'-' || s[self.i] == b'+') {
            self.i += 1;
        }
        let mut dot = false;
        while self.i < s.len() {
            let c = s[self.i];
            if c.is_ascii_digit() {
                self.i += 1;
            } else if c == b'.' && !dot {
                dot = true;
                self.i += 1;
            } else if (c == b'e' || c == b'E') && self.i > start {
                self.i += 1;
                if self.i < s.len() && (s[self.i] == b'-' || s[self.i] == b'+') {
                    self.i += 1;
                }
            } else {
                break;
            }
        }
        std::str::from_utf8(&s[start..self.i]).ok()?.parse().ok()
    }
    fn flag(&mut self) -> Option<bool> {
        self.skip_ws();
        let c = *self.s.get(self.i)?;
        self.i += 1;
        match c {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => None,
        }
    }
}
