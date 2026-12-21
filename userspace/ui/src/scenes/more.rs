//! Weitere Zimmer: Weihnachtsstube, Regencafé, Leseecke und Strandhaus

use super::*;

/// Verhangener Himmel für Regen
fn gloomy(s: &Sky) -> Sky {
    let g = |v: Color, d: u32, n: u32| v.mix(c(n).mix(c(d), s.day), 0.72);
    Sky {
        top: g(s.top, 0x7f93ab, 0x141a3c),
        mid: g(s.mid, 0x9fb0c2, 0x232c58),
        low: g(s.low, 0xc2ccd6, 0x3c4678),
        cloud: [g(s.cloud[0], 0x7c8ca2, 0x1c2348), g(s.cloud[1], 0x93a3b6, 0x2b3464), g(s.cloud[2], 0xb0bdcb, 0x3e4a80)],
        ambient: s.ambient.map(|v| v * 0.92),
        window: s.window.map(|v| v * 0.7),
        // Weder Sonne noch Mond noch Sterne
        elev: -3.5,
        ..*s
    }
}

/// Himmel ohne Gestirne: Verlauf und Wolken
fn paint_grey(b: &mut Brush, s: &Sky, win: [f32; 4], clouds: usize) {
    let g = Sky { day: 1.0, ..gloomy(s) };
    paint_sky(b, &g, win, clouds);
}

fn hill(b: &mut Brush, win: [f32; 4], top: f32, amp: f32, fr: f32, ph: f32, col: Color) {
    let [x, y, w, h] = win;
    let mut p: Vec<P> = (0..=48).map(|i| i as f32 / 48.0).map(|t| (x + t * w, y + top + (t * fr + ph).sin() * amp + (t * fr * 2.7 + ph).sin() * amp * 0.3)).collect();
    p.extend([(x + w, y + h + 4.0), (x, y + h + 4.0)]);
    b.wash(&p, col.mix(Color::WHITE, 0.10), col);
}

fn pine(b: &mut Brush, x: f32, y: f32, s: f32, col: Color, snow: Option<Color>) {
    b.flat(&[(x - s * 0.06, y), (x + s * 0.06, y), (x + s * 0.06, y + s * 0.2), (x - s * 0.06, y + s * 0.2)], c(0x3c2a38));
    for i in 0..4 {
        let (by, w) = (y - i as f32 * s * 0.38, s * (0.52 - i as f32 * 0.1));
        b.wash(&[(x - w, by), (x, by - s * 0.66), (x + w, by), (x + w * 0.4, by - s * 0.05), (x, by + s * 0.03), (x - w * 0.4, by - s * 0.05)], col.mix(Color::WHITE, 0.08), col);
        if let Some(snow) = snow {
            b.flat(&[(x - w * 0.86, by - s * 0.04), (x, by - s * 0.66), (x + w * 0.5, by - s * 0.34), (x, by - s * 0.3), (x - w * 0.36, by - s * 0.12)], snow);
        }
    }
}

/// Fensterrahmen mit Sprossen: `v` senkrecht und `q` waagerecht (Anteile)
fn frame(b: &mut Brush, win: [f32; 4], t: f32, col: Color, v: &[f32], q: &[f32]) {
    let [x, y, w, h] = win;
    for a in v {
        b.boxed(x + w * a - t * 0.3, y, t * 0.6, h, col);
    }
    for a in q {
        b.boxed(x, y + h * a - t * 0.3, w, t * 0.6, col);
    }
    b.boxed(x - t, y - t, w + 2.0 * t, t + 2.0, col);
    b.boxed(x - t, y - 2.0, t + 2.0, h + 6.0, col);
    b.boxed(x + w - 2.0, y - 2.0, t + 2.0, h + 6.0, col);
}

/// Reihe Bücher zwischen x0 und x1 auf der Höhe y, mit Lücken und Kleinkram
fn books(b: &mut Brush, x0: f32, x1: f32, y: f32, high: f32) {
    const COLS: [u32; 11] = [0xc85a5a, 0x4f7fb8, 0xe0a850, 0x5a9a80, 0x9a68b0, 0xd88058, 0x6070b8, 0xb84a70, 0x8a9a58, 0xe8d0a8, 0x3f6a78];
    let mut x = x0 + 4.0;
    while x < x1 - 16.0 {
        let r = b.rnd();
        if r > 0.972 && x + 62.0 < x1 {
            b.plant(x + 30.0, y, high * 0.42, 5, c(0xd08868), c(0x5a9c78));
            x += 64.0;
            continue;
        }
        if r < 0.07 && x + 58.0 < x1 {
            // Liegender Stapel
            for i in 0..3 {
                let v = COLS[(b.rnd() * 10.9) as usize];
                let w = 54.0 - i as f32 * 5.0;
                b.boxed(x + 1.0 + i as f32 * 2.0, y - 14.0 * (i as f32 + 1.0), w, 14.0, c(v));
            }
            x += 60.0;
            continue;
        }
        let w = 14.0 + 13.0 * b.rnd();
        let tall = high * (0.62 + 0.30 * b.rnd());
        let col = c(COLS[(b.rnd() * 10.9) as usize]);
        if x + w > x1 {
            break;
        }
        b.boxed(x, y - tall, w, tall, col);
        b.line_raw(&[(x + 3.0, y - tall * 0.78), (x + w - 3.0, y - tall * 0.78)], false, 3.0, c(0xffe8c0).with_alpha(0.65));
        x += w + 1.0;
    }
}

fn boards(b: &mut Brush, y: f32, a: Color, e: Color, rows: &[f32]) {
    b.shape(&[(-20.0, y), (1940.0, y), (1940.0, 1100.0), (-20.0, 1100.0)], a, e);
    for (i, r) in rows.iter().enumerate() {
        b.ink(&[(-20.0, *r), (1940.0, *r)], 1.8);
        for n in 0..5 {
            let x = 120.0 + n as f32 * 410.0 + i as f32 * 170.0;
            let to = rows.get(i + 1).copied().unwrap_or(1090.0);
            b.ink(&[(x, *r), (x + (x - 960.0) * 0.05, to)], 1.6);
        }
    }
}

fn oval(x: f32, y: f32, rx: f32, ry: f32) -> Vec<P> {
    (0..48).map(|i| (i as f32 / 48.0 * std::f32::consts::TAU).sin_cos()).map(|(s, co)| (x + co * rx, y + s * ry)).collect()
}

/// Becher mit Henkel; (x, y) Mitte unten
fn mug(b: &mut Brush, x: f32, y: f32, s: f32, col: Color) {
    b.line_raw(&curve(&[(x + s * 0.4, y - s * 0.72), (x + s * 0.78, y - s * 0.62), (x + s * 0.72, y - s * 0.28), (x + s * 0.36, y - s * 0.2)], false), false, s * 0.17 + 4.0, b.ink);
    b.line_raw(&curve(&[(x + s * 0.4, y - s * 0.72), (x + s * 0.78, y - s * 0.62), (x + s * 0.72, y - s * 0.28), (x + s * 0.36, y - s * 0.2)], false), false, s * 0.17, col);
    b.shape(&[(x - s * 0.46, y - s * 0.9), (x + s * 0.46, y - s * 0.9), (x + s * 0.36, y), (x - s * 0.36, y)], col.mix(Color::WHITE, 0.12), col.mix(Color::BLACK, 0.12));
    let top = oval(x, y - s * 0.9, s * 0.46, s * 0.13);
    b.wash(&top, c(0x6a3c28), c(0x7c4a30));
    b.line_raw(&top, true, 2.2, b.ink);
}

fn steam(d: &mut Draft, x: f32, y: f32, s: f32) {
    d.air.push((What::Steam, [x - s, y - s * 2.7, s * 2.0, s * 2.7], Color::WHITE.with_alpha(0.22), false));
}

// ------------------------------------------------------------------ Weihnachtsstube

pub fn christmas(w: i32, h: i32, f: Fit, s: &Sky) -> Draft {
    let mut d = Draft::new(w, h, f, c(0x1e0f1c));
    let win = [420.0, 130.0, 660.0, 430.0];
    paint_sky(&mut d.out, s, win, 5);
    let night = 1.0 - s.day;
    let tone = |n: u32, t: u32| c(n).mix(c(t), s.day).mix(s.low, 0.15);
    let [x, y, ww, hh] = win;
    let o = &mut d.out;
    hill(o, win, 230.0, 30.0, 5.0, 0.4, tone(0x4c5aa4, 0xb4cce8));
    for i in 0..15 {
        let r = o.rnd();
        pine(o, x + 10.0 + i as f32 * 46.0, y + 284.0 + 12.0 * (i as f32 * 2.3).sin(), 30.0 + 26.0 * r, tone(0x22406a, 0x5a8c84), Some(tone(0x8c9cd8, 0xf2f7fc)));
    }
    hill(o, win, 300.0, 14.0, 4.0, 2.0, tone(0x7484c8, 0xdce8f4));
    // Kleines Dorf mit Kirche
    let house = |b: &mut Brush, x: f32, y: f32, s: f32, wall: Color| {
        b.flat(&[(x, y), (x, y - 40.0 * s), (x + 64.0 * s, y - 40.0 * s), (x + 64.0 * s, y)], wall);
        b.flat(&[(x - 9.0 * s, y - 37.0 * s), (x + 32.0 * s, y - 74.0 * s), (x + 73.0 * s, y - 37.0 * s)], tone(0xa8b4e4, 0xf8fbff));
        b.flat(&[(x + 48.0 * s, y - 56.0 * s), (x + 48.0 * s, y - 80.0 * s), (x + 58.0 * s, y - 80.0 * s), (x + 58.0 * s, y - 48.0 * s)], wall);
        let lit = c(0xffd486).with_alpha(0.45 + 0.55 * night);
        for wx in [10.0, 38.0] {
            b.flat(&[(x + wx * s, y - 28.0 * s), (x + (wx + 15.0) * s, y - 28.0 * s), (x + (wx + 15.0) * s, y - 11.0 * s), (x + wx * s, y - 11.0 * s)], lit);
        }
        b.dab(x + 32.0 * s, y - 18.0 * s, 70.0 * s, c(0xffbe70).with_alpha(0.26 * night), 0.0);
    };
    let walls = [tone(0x4c3050, 0xb07a62), tone(0x3c3866, 0x8a8ab0), tone(0x573447, 0xc08a68)];
    o.flat(&[(x + 300.0, y + 330.0), (x + 300.0, y + 222.0), (x + 334.0, y + 222.0), (x + 334.0, y + 330.0)], walls[1]);
    o.flat(&[(x + 293.0, y + 224.0), (x + 317.0, y + 150.0), (x + 341.0, y + 224.0)], tone(0xa8b4e4, 0xf8fbff));
    o.dot(x + 317.0, y + 250.0, 8.0, c(0xffd486).with_alpha(0.5 + 0.5 * night));
    for (i, (hx, hy, hs)) in [(70.0, 336.0, 0.9), (170.0, 350.0, 1.05), (346.0, 344.0, 1.0), (450.0, 334.0, 0.85), (540.0, 354.0, 1.1)].into_iter().enumerate() {
        house(o, x + hx, y + hy, hs, walls[i % 3]);
    }
    hill(o, win, 366.0, 10.0, 6.0, 5.0, tone(0x96a4de, 0xf2f7fc));
    d.air.push((What::Snow, win, c(0xe4e8ff).mix(Color::WHITE, s.day), true));

    let b = &mut d.room;
    b.wall(win, c(0x9c5a5e), c(0x8a4a50));
    // Tapetenstreifen und Holzvertäfelung
    for i in 0..26 {
        let px = i as f32 * 78.0 - 10.0;
        for (a, e) in if (x - 60.0..x + ww + 30.0).contains(&px) { [(-10.0, y - 40.0), (hh + y + 50.0, 660.0)] } else { [(-10.0, 660.0), (0.0, 0.0)] } {
            b.line_raw(&[(px, a), (px, e)], false, 26.0, Color::WHITE.with_alpha(0.045));
        }
    }
    b.shape(&[(-20.0, 660.0), (1940.0, 660.0), (1940.0, 872.0), (-20.0, 872.0)], c(0x9a6a50), c(0x845844));
    for i in 0..17 {
        b.boxed(-6.0 + i as f32 * 118.0, 690.0, 100.0, 158.0, c(0x906049));
    }
    b.boxed(-20.0, 648.0, 1960.0, 18.0, c(0xb07c5e));
    boards(b, 872.0, c(0xa06c4e), c(0x7c4e3c), &[926.0, 990.0]);
    frame(b, win, 26.0, c(0xf0e0d0), &[0.33, 0.67], &[0.45]);
    // Schnee in den Ecken der Scheiben
    for i in 0..3 {
        let (l, r) = (x + ww * i as f32 / 3.0 + 6.0, x + ww * (i as f32 + 1.0) / 3.0 - 6.0);
        for yy in [y + hh * 0.45 - 8.0, y + hh] {
            b.flat(&curve(&[(l, yy), (l + 2.0, yy - 22.0), (l + 40.0, yy - 9.0), ((l + r) / 2.0, yy - 5.0), (r - 34.0, yy - 10.0), (r, yy - 18.0), (r, yy)], true), c(0xf6f8ff).with_alpha(0.92));
        }
    }
    b.curtain(340.0, 452.0, 92.0, 646.0, -30.0, c(0x3f7a68));
    b.curtain(1160.0, 1048.0, 92.0, 646.0, 30.0, c(0x3f7a68));
    b.boxed(310.0, 80.0, 880.0, 14.0, c(0x6a3c30));
    b.boxed(376.0, 560.0, 748.0, 26.0, c(0xf0e0d0));
    // Fensterbank: Kerzen, Nussknackerhäuschen, Weihnachtsstern
    b.plant(520.0, 560.0, 74.0, 7, c(0xc8a068), c(0xc84850));
    for (cx, tall) in [(640.0, 50.0), (672.0, 34.0), (860.0, 42.0)] {
        b.boxed(cx - 12.0, 560.0 - tall, 24.0, tall, c(0xfff0dc));
    }
    b.shape(&[(730.0, 560.0), (730.0, 516.0), (764.0, 486.0), (798.0, 516.0), (798.0, 560.0)], c(0xd89868), c(0xb87850));
    b.flat(&[(754.0, 560.0), (754.0, 532.0), (774.0, 532.0), (774.0, 560.0)], c(0xffe0a0));
    b.line_raw(&[(724.0, 518.0), (764.0, 482.0), (804.0, 518.0)], false, 9.0, c(0xfff8f4));
    // Links: Stehlampe und Sofa mit Katze
    b.boxed(146.0, 320.0, 9.0, 480.0, c(0x5a3430));
    b.shape(&[(112.0, 218.0), (190.0, 218.0), (228.0, 338.0), (74.0, 338.0)], c(0xffe6c0), c(0xf2c490));
    let sofa = c(0x4a7a80);
    b.shape(&curve(&[(60.0, 900.0), (56.0, 640.0), (110.0, 590.0), (430.0, 574.0), (760.0, 590.0), (816.0, 640.0), (812.0, 900.0)], true), sofa, sofa.mix(Color::BLACK, 0.18));
    b.ink(&curve(&[(436.0, 580.0), (430.0, 680.0), (436.0, 770.0)], false), 2.2);
    b.pillow(196.0, 706.0, 156.0, 118.0, 0.08, c(0xe8c070));
    b.pillow(696.0, 708.0, 150.0, 112.0, -0.08, c(0xd86a68));
    b.shape(&curve(&[(80.0, 790.0), (260.0, 768.0), (430.0, 764.0), (600.0, 768.0), (794.0, 790.0), (800.0, 900.0), (76.0, 900.0)], true), sofa.mix(Color::WHITE, 0.14), sofa);
    b.ink(&curve(&[(434.0, 766.0), (438.0, 830.0), (434.0, 896.0)], false), 2.2);
    for sx in [22.0, 772.0] {
        b.shape(&curve(&[(sx, 730.0), (sx + 42.0, 700.0), (sx + 84.0, 730.0), (sx + 82.0, 926.0), (sx + 4.0, 926.0)], true), sofa.mix(Color::WHITE, 0.10), sofa.mix(Color::BLACK, 0.14));
    }
    // Decke über der Lehne
    let throw = curve(&[(290.0, 574.0), (400.0, 568.0), (414.0, 660.0), (404.0, 742.0), (300.0, 748.0), (282.0, 660.0)], true);
    b.wash(&throw, c(0xf4e6d6), c(0xd8bca8));
    b.line_raw(&throw, true, 2.6, b.ink);
    for t in 0..5 {
        let ty = 598.0 + t as f32 * 32.0;
        b.line_raw(&[(290.0, ty), (408.0, ty - 3.0)], false, 6.0, c(0xc85858).with_alpha(0.75));
    }
    cat_sleeping(b, 500.0, 796.0, 1.18, false, c(0xc87840), c(0xf4c088), &mut d.parts);
    // Teppich
    let rug = oval(920.0, 992.0, 420.0, 72.0);
    b.wash(&rug, c(0xc25a58), c(0x9a4048));
    b.line_raw(&rug, true, 2.8, b.ink);
    b.line_raw(&oval(920.0, 992.0, 368.0, 56.0), true, 6.0, c(0xf4dcb0));
    // Hocker mit Kakao
    b.shape(&oval(930.0, 906.0, 96.0, 26.0), c(0xc88a5c), c(0xa86e48));
    b.shape(&[(850.0, 914.0), (866.0, 914.0), (858.0, 992.0), (846.0, 992.0)], c(0x9a6242), c(0x7a4a34));
    b.shape(&[(994.0, 914.0), (1010.0, 914.0), (1014.0, 992.0), (1002.0, 992.0)], c(0x9a6242), c(0x7a4a34));
    mug(b, 906.0, 904.0, 46.0, c(0xf0e4dc));
    b.shape(&oval(968.0, 900.0, 34.0, 9.0), c(0xf0e4dc), c(0xd8c8c0));
    for (dx, v) in [(-12.0, 0xc88850u32), (4.0, 0xd89a60), (14.0, 0xb87840)] {
        b.dot(968.0 + dx, 893.0, 10.0, b.ink);
        b.dot(968.0 + dx, 893.0, 8.4, c(v));
    }
    // Tannenbaum
    let (tx, base) = (1470.0, 900.0);
    b.shape(&[(tx - 26.0, base - 70.0), (tx + 26.0, base - 70.0), (tx + 30.0, base + 6.0), (tx - 30.0, base + 6.0)], c(0x7a4a34), c(0x5c3628));
    b.shape(&[(tx - 78.0, base - 26.0), (tx + 78.0, base - 26.0), (tx + 58.0, base + 48.0), (tx - 58.0, base + 48.0)], c(0xc05050), c(0x903840));
    let mut lights: Vec<(f32, f32, f32, Color)> = Vec::new();
    let mut balls: Vec<(f32, f32, f32, u32)> = Vec::new();
    for i in (0..7).rev() {
        let t = i as f32 / 6.0;
        let (top, wide, tall) = (176.0 + i as f32 * 88.0, 74.0 + 214.0 * t, 150.0 + 24.0 * t);
        let foot = top + tall;
        let mut p: Vec<P> = vec![(tx, top - 26.0), (tx + wide * 0.34, top + tall * 0.42)];
        let n = 5 + i;
        for j in 0..=n {
            // Zweige unten in Bögen
            let u = 1.0 - 2.0 * j as f32 / n as f32;
            p.push((tx + wide * u, foot - 26.0 * u * u + 8.0));
            if j < n {
                p.push((tx + wide * (u - 1.0 / n as f32), foot - 26.0 * u * u - 16.0));
            }
        }
        p.push((tx - wide * 0.34, top + tall * 0.42));
        let g = c(0x2f7a5c).mix(c(0x1e5a4c), t * 0.7);
        b.shape(&p, g.mix(c(0x8ad0a0), 0.18), g.mix(Color::BLACK, 0.16));
        for j in 0..n {
            let u = 0.86 - 1.72 * (j as f32 + 0.5) / n as f32;
            b.ink(&[(tx + wide * u * 0.72, foot - 62.0), (tx + wide * u * 0.9, foot - 30.0)], 1.5);
        }
        // Lichter in einem Bogen, Kugeln dazwischen
        let m = 4 + i;
        for j in 0..m {
            let u = 0.84 - 1.68 * (j as f32 + 0.5) / m as f32;
            let ly = foot - 40.0 + 22.0 * (1.0 - u * u) - 10.0;
            let col = [0xffd070, 0xff8a6a, 0x8ad8ff, 0xffb0e0, 0xb0f090][(j * 2 + i) % 5];
            lights.push((tx + wide * u, ly, 5.2, c(col)));
            if (j + i) % 2 == 0 {
                balls.push((tx + wide * u * 0.8 + 16.0, ly - 34.0, 11.0 + 2.0 * t, [0xd84848, 0xe8b850, 0xd0d8f0, 0xb05090][(i + j) % 4]));
            }
        }
    }
    for (bx, by, r, v) in balls {
        b.dot(bx, by, r + 2.0, b.ink);
        b.dot(bx, by, r, c(v));
        b.dab(bx - r * 0.3, by - r * 0.35, r * 0.5, Color::WHITE.with_alpha(0.7), 0.2);
    }
    let star: Vec<P> = (0..10).map(|i| (i, (i as f32 / 10.0 * std::f32::consts::TAU).sin_cos())).map(|(i, (s, co))| (tx + s * if i % 2 == 0 { 40.0 } else { 17.0 }, 138.0 - co * if i % 2 == 0 { 40.0 } else { 17.0 })).collect();
    b.shape(&star, c(0xffe890), c(0xf0b840));
    // Geschenke
    for (gx, gy, gw, gh, v, r) in [(1196.0, 866.0, 118.0, 92.0, 0x4f86b0u32, 0xf4e0b0u32), (1622.0, 850.0, 136.0, 110.0, 0xc85860, 0xf8e8d8), (1690.0, 936.0, 150.0, 74.0, 0x5a9a78, 0xe8c060), (1290.0, 930.0, 96.0, 70.0, 0xe8b058, 0xb84050)] {
        b.boxed(gx, gy, gw, gh, c(v));
        b.boxed(gx + gw / 2.0 - 9.0, gy, 18.0, gh, c(r));
        for side in [-1.0, 1.0] {
            let l = curve(&[(gx + gw / 2.0, gy), (gx + gw / 2.0 + side * 16.0, gy - 24.0), (gx + gw / 2.0 + side * 36.0, gy - 18.0), (gx + gw / 2.0 + side * 24.0, gy - 2.0)], true);
            b.wash(&l, c(r), c(r).mix(Color::BLACK, 0.15));
            b.line_raw(&l, true, 2.2, b.ink);
        }
    }
    // Rechts oben ein Kranz an der Wand
    for i in 0..26 {
        let a = i as f32 / 26.0 * std::f32::consts::TAU;
        b.leaf(1790.0 + a.cos() * 58.0, 330.0 + a.sin() * 58.0, 34.0, a + 0.9, 0.3, c(0x3a8464).mix(c(0x8ac890), 0.2 * (i % 3) as f32));
    }
    for i in 0..7 {
        let a = i as f32 / 7.0 * std::f32::consts::TAU + 0.3;
        b.dot(1790.0 + a.cos() * 62.0, 330.0 + a.sin() * 62.0, 8.0, b.ink);
        b.dot(1790.0 + a.cos() * 62.0, 330.0 + a.sin() * 62.0, 6.4, c(0xd84850));
    }
    b.shape(&[(1790.0, 394.0), (1756.0, 374.0), (1756.0, 414.0)], c(0xe05858), c(0xb84048));
    b.shape(&[(1790.0, 394.0), (1824.0, 374.0), (1824.0, 414.0)], c(0xe05858), c(0xb84048));
    wall_clock(b, 250.0, 130.0, 50.0, c(0xd8a868), &mut d.parts);
    let on = 1.0 - s.day * 0.5;
    let l = d.room.garland(&[(310.0, 86.0), (460.0, 126.0), (610.0, 94.0), (750.0, 126.0), (890.0, 94.0), (1040.0, 126.0), (1190.0, 86.0)], 44.0);
    d.fairy(l, on);
    d.light(750.0, 350.0, 780.0, s.window, false);
    d.light(tx, 600.0, 620.0, [0.44 * on, 0.27 * on, 0.16 * on], false);
    d.glow(tx, 138.0, 120.0, c(0xffe090).with_alpha(0.45 * on), false);
    d.glow(tx, 560.0, 400.0, c(0xffc080).with_alpha(0.13 * on), false);
    for (cx, cy) in [(640.0, 502.0), (672.0, 518.0), (860.0, 510.0)] {
        d.light(cx, cy, 170.0, [0.30 * on, 0.17 * on, 0.06 * on], false);
        d.glow(cx, cy, 58.0, c(0xffc070).with_alpha(0.5 * on), false);
        for (dy, r, col) in [(2.0, 5.0, 0xff9838u32), (-3.0, 3.8, 0xffb850), (-8.0, 2.2, 0xffd070), (2.0, 2.6, 0xfff4c8)] {
            d.bulbs.push((cx, cy + dy, r, c(col)));
        }
    }
    d.light(150.0, 330.0, 560.0, [0.84, 0.52, 0.28], true);
    d.glow(150.0, 296.0, 220.0, c(0xffdca0).with_alpha(0.5), true);
    d.parts.push(Part::Lamp { cx: 150.0, cy: 330.0, r: 560.0, hit: [72.0, 214.0, 158.0, 130.0] });
    d.air.push((What::Lights(lights), [tx - 320.0, 210.0, 640.0, 660.0], Color::WHITE, false));
    steam(&mut d, 906.0, 862.0, 34.0);
    d
}

// ------------------------------------------------------------------ Regencafé

pub fn cafe(w: i32, h: i32, f: Fit, s: &Sky) -> Draft {
    let mut d = Draft::new(w, h, f, c(0x1c1014));
    let win = [150.0, 110.0, 1180.0, 540.0];
    paint_grey(&mut d.out, s, win, 8);
    let s = &gloomy(s);
    let night = 1.0 - s.day * 0.75;
    let [x, y, ww, hh] = win;
    let o = &mut d.out;
    let tone = |n: u32, t: u32| c(n).mix(c(t), s.day).mix(s.low, 0.22);
    // Häuserzeile gegenüber
    let street = y + 420.0;
    let fronts = [(0.0, 190.0, 330.0, 0x4a3560u32, 0xb89a94u32), (190.0, 150.0, 268.0, 0x34406e, 0x9aa8b8), (340.0, 214.0, 356.0, 0x553a52, 0xc4a48c), (554.0, 170.0, 296.0, 0x3c4a70, 0xa4b4b8), (724.0, 220.0, 340.0, 0x4e3450, 0xb8948c), (944.0, 250.0, 280.0, 0x384468, 0xa0aab8)];
    for (i, (dx, bw, bh, n, t)) in fronts.into_iter().enumerate() {
        let (l, r, top) = (x + dx, x + dx + bw, street - bh);
        let col = tone(n, t);
        o.wash(&[(l, top), (r, top), (r, street), (l, street)], col.mix(Color::WHITE, 0.05), col.mix(Color::BLACK, 0.14));
        o.flat(&[(l - 6.0, top), (l + 22.0, top - 46.0), (r - 22.0, top - 46.0), (r + 6.0, top)], tone(0x2a2448, 0x7c6a78));
        o.line_raw(&[(l, top), (r, top)], false, 5.0, col.mix(Color::WHITE, 0.2));
        let cols = (bw / 54.0) as usize;
        let mut wy = top + 24.0;
        while wy < street - 150.0 {
            for j in 0..cols {
                let wx = l + (bw - cols as f32 * 54.0) / 2.0 + j as f32 * 54.0 + 12.0;
                let lit = o.rnd() < 0.55 * night;
                let g = if lit { c(0xffd490).mix(c(0xffb880), o.rnd()) } else { tone(0x202850, 0x7c90a4) };
                o.flat(&[(wx, wy), (wx + 30.0, wy), (wx + 30.0, wy + 44.0), (wx, wy + 44.0)], g);
                o.line_raw(&[(wx + 15.0, wy), (wx + 15.0, wy + 44.0)], false, 2.4, col);
                o.line_raw(&[(wx - 3.0, wy + 47.0), (wx + 33.0, wy + 47.0)], false, 5.0, col.mix(Color::WHITE, 0.25));
            }
            wy += 74.0;
        }
        // Laden mit Markise
        let shop = [c(0xffd890), c(0xffc890), c(0xa8e0f0)][i % 3];
        o.wash(&[(l + 14.0, street - 88.0), (r - 14.0, street - 88.0), (r - 14.0, street - 6.0), (l + 14.0, street - 6.0)], shop.mix(col, 0.55 - 0.45 * night), shop.mix(col, 0.72 - 0.4 * night));
        o.flat(&[(l + bw * 0.62, street - 80.0), (l + bw * 0.62 + 30.0, street - 80.0), (l + bw * 0.62 + 30.0, street), (l + bw * 0.62, street)], col.mix(Color::BLACK, 0.3));
        let stripes = 8;
        for j in 0..stripes {
            let (a, e) = (l + 8.0 + (bw - 16.0) * j as f32 / stripes as f32, l + 8.0 + (bw - 16.0) * (j + 1) as f32 / stripes as f32);
            let v = [0xd05a5au32, 0x4f9a88, 0xd89a48][i % 3];
            let cc = if j % 2 == 0 { tone(v, v) } else { tone(0xc8bcd0, 0xf4ece4) };
            o.flat(&[(a, street - 116.0), (e, street - 116.0), (e + (e - l - bw / 2.0) * 0.05, street - 82.0), ((a + e) / 2.0, street - 74.0), (a + (a - l - bw / 2.0) * 0.05, street - 82.0)], cc);
        }
        o.dab((l + r) / 2.0, street - 44.0, 130.0, shop.with_alpha(0.24 * night), 0.0);
    }
    // Nasse Straße mit Spiegelungen
    o.wash(&[(x, street), (x + ww, street), (x + ww, y + hh + 6.0), (x, y + hh + 6.0)], tone(0x2c3260, 0x8290a2), tone(0x1c2146, 0x66748a));
    o.line_raw(&[(x, street + 3.0), (x + ww, street + 3.0)], false, 8.0, tone(0x545a8c, 0xb0b8c4));
    for i in 0..64 {
        let (rx, ry, r) = (x + o.rnd() * ww, street + 14.0 + o.rnd() * 104.0, o.rnd());
        let col = [c(0xffc880), c(0xff9a78), c(0x90d8f0), c(0xffe0b0)][i % 4];
        let wide = 12.0 + 38.0 * r;
        o.line_raw(&[(rx - wide, ry), (rx + wide, ry)], false, 2.0 + 2.6 * r, col.with_alpha((0.12 + 0.34 * night) * (0.4 + 0.6 * r)));
    }
    // Laternen
    for lx in [x + 176.0, x + 560.0, x + 936.0] {
        o.line_raw(&[(lx, street + 34.0), (lx, street - 176.0)], false, 7.0, c(0x1c1a30));
        o.flat(&[(lx - 14.0, street - 178.0), (lx + 14.0, street - 178.0), (lx + 19.0, street - 216.0), (lx - 19.0, street - 216.0)], c(0xffe8b0).mix(c(0xc8c8d0), 0.7 * s.day));
        o.flat(&[(lx - 24.0, street - 214.0), (lx, street - 236.0), (lx + 24.0, street - 214.0)], c(0x1c1a30));
        o.dab(lx, street - 196.0, 150.0, c(0xffd890).with_alpha(0.42 * night), 0.0);
        o.dab(lx, street + 66.0, 60.0, c(0xffd890).with_alpha(0.30 * night), 0.0);
    }
    // Leute mit Schirm
    for (px, size, v) in [(x + 300.0, 1.0, 0xd85a60u32), (x + 356.0, 0.92, 0xe8b850), (x + 790.0, 1.05, 0x58a0b8)] {
        let py = street + 60.0;
        o.flat(&curve(&[(px - 15.0 * size, py), (px - 13.0 * size, py - 58.0 * size), (px, py - 72.0 * size), (px + 13.0 * size, py - 58.0 * size), (px + 15.0 * size, py)], true), tone(0x221e3c, 0x4c4a5c));
        o.flat(&curve(&[(px - 48.0 * size, py - 74.0 * size), (px - 34.0 * size, py - 104.0 * size), (px, py - 118.0 * size), (px + 34.0 * size, py - 104.0 * size), (px + 48.0 * size, py - 74.0 * size), (px, py - 82.0 * size)], true), tone(v, v));
        o.line_raw(&[(px, py - 118.0 * size), (px, py - 58.0 * size)], false, 2.4, c(0x1c1a30));
    }
    d.air.push((What::Rain, win, c(0xb8c8f0).mix(c(0xf0f6ff), s.day), true));

    let b = &mut d.room;
    b.wall(win, c(0xb06c50), c(0x945640));
    // Ziegelwand
    for row in 0..18 {
        let by = row as f32 * 42.0;
        let mut bx = if row % 2 == 0 { -30.0 } else { -76.0 };
        while bx < 1940.0 {
            let inside = bx + 88.0 > x - 30.0 && bx < x + ww + 30.0 && by + 38.0 > y - 30.0 && by < y + hh + 40.0;
            let r = b.rnd();
            if !inside && r > 0.34 {
                b.flat(&[(bx + 3.0, by + 3.0), (bx + 87.0, by + 3.0), (bx + 87.0, by + 38.0), (bx + 3.0, by + 38.0)], c(0xd08a68).mix(c(0x8a4a3c), r).with_alpha(0.42));
            }
            bx += 92.0;
        }
    }
    boards(b, 900.0, c(0x8a5a44), c(0x6a4032), &[960.0, 1030.0]);
    frame(b, win, 26.0, c(0x3c5a54), &[0.25, 0.5, 0.75], &[0.24]);
    // Schriftzug von innen gesehen: nur ein Bogen aus Punkten und eine Tasse
    let sign = c(0xffe8c0).with_alpha(0.85);
    b.line_raw(&oval(740.0, 178.0, 52.0, 44.0), true, 4.0, sign);
    b.line_raw(&[(714.0, 168.0), (718.0, 198.0), (752.0, 198.0), (756.0, 168.0), (714.0, 168.0)], false, 4.0, sign);
    b.line_raw(&curve(&[(756.0, 174.0), (772.0, 178.0), (753.0, 190.0)], false), false, 4.0, sign);
    // Tresen am Fenster
    b.boxed(60.0, 650.0, 1360.0, 34.0, c(0xc88a5c));
    b.boxed(90.0, 684.0, 1300.0, 216.0, c(0x4a6a62));
    for i in 0..8 {
        b.boxed(108.0 + i as f32 * 160.0, 704.0, 144.0, 176.0, c(0x55776e));
    }
    // Hocker davor
    for sx in [330.0, 640.0, 950.0] {
        b.shape(&[(sx - 8.0, 806.0), (sx + 8.0, 806.0), (sx + 8.0, 1010.0), (sx - 8.0, 1010.0)], c(0x4a3434), c(0x382626));
        b.shape(&oval(sx, 1012.0, 54.0, 12.0), c(0x5a4040), c(0x42302e));
        b.line_raw(&oval(sx, 934.0, 34.0, 8.0), true, 5.0, c(0x4a3434));
        b.shape(&oval(sx, 800.0, 74.0, 22.0), c(0xd86a58), c(0xb04c44));
    }
    // Auf dem Tresen
    cat_sitting(b, 1120.0, 650.0, 1.12, c(0x4c4450), c(0x8c8494), &mut d.parts);
    mug(b, 430.0, 650.0, 60.0, c(0xf4ece4));
    b.shape(&oval(430.0, 652.0, 52.0, 8.0), c(0xf4ece4), c(0xd4c8c0));
    b.shape(&curve(&[(560.0, 646.0), (572.0, 612.0), (622.0, 600.0), (668.0, 616.0), (676.0, 646.0)], true), c(0xe8b068), c(0xc48442));
    for t in 0..4 {
        b.ink(&curve(&[(586.0 + t as f32 * 22.0, 608.0), (592.0 + t as f32 * 20.0, 624.0), (586.0 + t as f32 * 22.0, 642.0)], false), 2.0);
    }
    b.shape(&oval(618.0, 650.0, 78.0, 9.0), c(0xf4ece4), c(0xd4c8c0));
    for (i, (v, bw)) in [(0x4f7fb8u32, 118.0), (0xe0b050, 104.0), (0xc05860, 112.0)].into_iter().enumerate() {
        b.boxed(806.0 - bw / 2.0, 632.0 - i as f32 * 18.0, bw, 18.0, c(v));
    }
    b.plant(220.0, 650.0, 104.0, 8, c(0xe0c8a8), c(0x4e9a78));
    b.plant(1300.0, 650.0, 78.0, 7, c(0xd87860), c(0x68a874));
    // Rechts: Tafel, Regal mit Tassen, Maschine
    b.boxed(1450.0, 120.0, 400.0, 250.0, c(0xb07848));
    b.boxed(1466.0, 136.0, 368.0, 218.0, c(0x2c3c3a));
    let chalk = c(0xe8f0e8);
    for (i, w) in [150.0, 190.0, 130.0, 170.0].into_iter().enumerate() {
        let ty = 214.0 + i as f32 * 34.0;
        let l: Vec<P> = (0..=(w / 9.0) as i32).map(|n| (1500.0 + n as f32 * 9.0, ty + ((n * 7 + i as i32 * 3) % 5) as f32 * 2.0 - 4.0)).collect();
        b.line_raw(&curve(&l, false), false, 2.6, chalk.with_alpha(0.8));
        b.line_raw(&[(1764.0, ty), (1800.0, ty - 2.0)], false, 3.0, chalk.with_alpha(0.8));
    }
    b.line_raw(&curve(&[(1540.0, 176.0), (1580.0, 160.0), (1620.0, 178.0), (1660.0, 160.0), (1700.0, 178.0), (1750.0, 162.0)], false), false, 4.0, c(0xffc890));
    b.boxed(1440.0, 520.0, 470.0, 18.0, c(0xc88a5c));
    for (i, v) in [0xf4ece4u32, 0xd86a58, 0x5a9a88, 0xe8b850, 0x6a88b8].into_iter().enumerate() {
        mug(b, 1486.0 + i as f32 * 88.0, 520.0, 48.0, c(v));
    }
    b.boxed(1440.0, 680.0, 500.0, 30.0, c(0xd89a68));
    b.boxed(1456.0, 710.0, 484.0, 300.0, c(0x4a6a62));
    for i in 0..3 {
        b.boxed(1474.0 + i as f32 * 158.0, 732.0, 144.0, 250.0, c(0x55776e));
    }
    let steel = c(0xc8ccd4);
    b.boxed(1500.0, 566.0, 220.0, 114.0, steel);
    b.boxed(1490.0, 552.0, 240.0, 22.0, steel.mix(c(0xc05048), 0.75));
    b.boxed(1530.0, 612.0, 40.0, 26.0, c(0x4a4450));
    b.boxed(1650.0, 612.0, 40.0, 26.0, c(0x4a4450));
    for i in 0..5 {
        b.dot(1534.0 + i as f32 * 38.0, 594.0, 7.0, b.ink);
        b.dot(1534.0 + i as f32 * 38.0, 594.0, 5.0, c([0xff8a60u32, 0xffd070, 0x90d8a0][i % 3]));
    }
    b.shape(&curve(&[(1790.0, 680.0), (1780.0, 620.0), (1796.0, 580.0), (1850.0, 580.0), (1866.0, 620.0), (1856.0, 680.0)], true), c(0xc8e4e8).with_alpha(0.9), c(0xa0c4cc));
    for (cx, cy) in [(1806.0, 660.0), (1834.0, 662.0), (1820.0, 640.0), (1844.0, 636.0), (1802.0, 636.0)] {
        b.dot(cx, cy, 13.0, b.ink);
        b.dot(cx, cy, 11.0, c(0xd09858));
    }
    b.boxed(1786.0, 566.0, 74.0, 18.0, c(0xc88a5c));
    // Hängelampen: die rechte lässt sich schalten
    let hang = [(330.0, 250.0), (640.0, 214.0), (950.0, 250.0), (1400.0, 300.0)];
    for (i, (lx, ly)) in hang.into_iter().enumerate() {
        b.ink(&[(lx, -10.0), (lx, ly)], 3.0);
        let v = if i == 3 { 0xe8a050 } else { 0x4f8478 };
        b.shape(&curve(&[(lx - 13.0, ly), (lx + 13.0, ly), (lx + 40.0, ly + 34.0), (lx + 62.0, ly + 66.0), (lx - 62.0, ly + 66.0), (lx - 40.0, ly + 34.0)], true), c(v).mix(Color::WHITE, 0.14), c(v));
        b.shape(&oval(lx, ly + 68.0, 24.0, 12.0), c(0xfff4d0), c(0xffe0a0));
    }
    b.vine(1910.0, -10.0, 260.0, -18.0, c(0x4a9478));
    b.vine(1868.0, -10.0, 150.0, 14.0, c(0x5aa486));
    let on = 1.0 - s.day * 0.55;
    d.light(740.0, 360.0, 980.0, s.window, false);
    for (lx, ly) in &hang[..3] {
        d.light(*lx, ly + 90.0, 400.0, [0.46 * on, 0.27 * on, 0.13 * on], false);
        d.glow(*lx, ly + 74.0, 130.0, c(0xffd890).with_alpha(0.5 * on), false);
    }
    d.light(1640.0, 560.0, 420.0, [0.30 * on, 0.18 * on, 0.10 * on], false);
    d.light(1400.0, 400.0, 640.0, [0.92, 0.56, 0.28], true);
    d.glow(1400.0, 374.0, 240.0, c(0xffd890).with_alpha(0.5), true);
    d.parts.push(Part::Lamp { cx: 1400.0, cy: 400.0, r: 640.0, hit: [1330.0, 290.0, 140.0, 100.0] });
    steam(&mut d, 430.0, 596.0, 40.0);
    d
}

// ------------------------------------------------------------------ Leseecke

pub fn library(w: i32, h: i32, f: Fit, s: &Sky) -> Draft {
    let mut d = Draft::new(w, h, f, c(0x180f18));
    let win = [650.0, 90.0, 620.0, 560.0];
    paint_grey(&mut d.out, s, win, 6);
    let s = &gloomy(s);
    let [x, y, ww, _] = win;
    let o = &mut d.out;
    let tone = |n: u32, t: u32| c(n).mix(c(t), s.day).mix(s.low, 0.18);
    // Wald im Regen, nach hinten im Dunst
    hill(o, win, 250.0, 36.0, 4.0, 0.6, tone(0x39487c, 0xa0b4b8));
    for (row, (n, base, size, haze)) in [(17, 330.0, 84.0, 0.55), (12, 400.0, 118.0, 0.28), (9, 492.0, 160.0, 0.0)].into_iter().enumerate() {
        for i in 0..n {
            let r = o.rnd();
            let px = x + (i as f32 + 0.2 + 0.6 * r) * ww / n as f32;
            let tall = size * (0.8 + 0.4 * o.rnd());
            pine(o, px, y + base + 14.0 * r, tall, tone(0x16304a, 0x3f7468).mix(s.low, haze), None);
        }
        o.dab(x + ww / 2.0, y + base + 24.0, 330.0, s.low.with_alpha(0.16 - 0.04 * row as f32), 0.0);
    }
    hill(o, win, 500.0, 10.0, 7.0, 1.0, tone(0x1d3a48, 0x5a8a6c));
    // Teich mit Steg
    let pond = oval(x + 330.0, y + 536.0, 220.0, 26.0);
    o.wash(&pond, tone(0x4a5c98, 0xb4c8d0), tone(0x34467e, 0x94aeb8));
    d.air.push((What::Rain, win, c(0xb8c8f0).mix(c(0xf0f6ff), s.day), true));

    let b = &mut d.room;
    b.wall(win, c(0x5c7a74), c(0x4c6862));
    boards(b, 880.0, c(0x946248), c(0x704638), &[934.0, 1006.0]);
    // Regale links und rechts bis zur Decke
    let wood = c(0x9a6244);
    for (l, r) in [(-30.0, 520.0), (1400.0, 1950.0)] {
        b.boxed(l, -20.0, r - l, 900.0, wood.mix(Color::BLACK, 0.45));
        for i in 0..5 {
            let sy = 150.0 + i as f32 * 150.0;
            books(b, l + 24.0, (l + r) / 2.0 - 10.0, sy, 126.0);
            books(b, (l + r) / 2.0 + 12.0, r - 24.0, sy, 126.0);
            b.boxed(l, sy, r - l, 18.0, wood);
        }
        for px in [l, (l + r) / 2.0 - 11.0, r - 22.0] {
            b.boxed(px, -20.0, 22.0, 900.0, wood.mix(Color::WHITE, 0.06));
        }
        b.boxed(l - 8.0, 860.0, r - l + 16.0, 34.0, wood);
    }
    // Leiter am rechten Regal
    let (la, lb) = ((1452.0, 900.0), (1540.0, 70.0));
    for dx in [0.0, 92.0] {
        b.line_raw(&[(la.0 + dx, la.1), (lb.0 + dx * 0.9, lb.1)], false, 17.0, b.ink);
        b.line_raw(&[(la.0 + dx, la.1), (lb.0 + dx * 0.9, lb.1)], false, 12.0, c(0xd0965e));
    }
    for i in 1..10 {
        let t = i as f32 / 10.0;
        let (rx, ry) = (la.0 + (lb.0 - la.0) * t, la.1 + (lb.1 - la.1) * t);
        b.line_raw(&[(rx + 2.0, ry), (rx + 88.0, ry)], false, 14.0, b.ink);
        b.line_raw(&[(rx + 3.0, ry), (rx + 87.0, ry)], false, 9.0, c(0xe0a86c));
    }
    frame(b, win, 28.0, c(0xe4d4bc), &[0.5], &[0.3]);
    b.curtain(556.0, 684.0, 46.0, 690.0, -34.0, c(0xc88a50));
    b.curtain(1364.0, 1236.0, 46.0, 690.0, 34.0, c(0xc88a50));
    b.boxed(530.0, 34.0, 860.0, 14.0, c(0x5c3a30));
    // Sitzbank im Fenster mit Kissen und Katze
    b.boxed(566.0, 690.0, 790.0, 190.0, c(0xb07a56));
    for i in 0..3 {
        b.boxed(588.0 + i as f32 * 252.0, 726.0, 238.0, 136.0, c(0xa06c4c));
        b.ink(&[(680.0 + i as f32 * 252.0, 752.0), (734.0 + i as f32 * 252.0, 752.0)], 6.0);
    }
    b.shape(&curve(&[(556.0, 694.0), (570.0, 656.0), (960.0, 650.0), (1350.0, 656.0), (1366.0, 694.0), (1350.0, 716.0), (960.0, 720.0), (570.0, 716.0)], true), c(0xd8705c), c(0xb0504a));
    b.pillow(676.0, 612.0, 150.0, 112.0, -0.10, c(0xe8c478));
    b.pillow(776.0, 624.0, 116.0, 90.0, 0.10, c(0x6aa098));
    cat_sleeping(b, 1050.0, 660.0, 1.15, true, c(0x3c3844), c(0x7c7688), &mut d.parts);
    // Teppich, Sessel, Tischchen
    let rug = oval(930.0, 990.0, 470.0, 76.0);
    b.wash(&rug, c(0x4f7f88), c(0x3c6470));
    b.line_raw(&rug, true, 2.8, b.ink);
    b.line_raw(&oval(930.0, 990.0, 420.0, 61.0), true, 5.0, c(0xf0d8a8));
    for i in 0..12 {
        let (s, co) = (i as f32 / 12.0 * std::f32::consts::TAU).sin_cos();
        b.dot(930.0 + co * 300.0, 990.0 + s * 40.0, 7.0, c(0xe89a70));
    }
    // Stehlampe hinter dem Sessel
    b.boxed(590.0, 420.0, 9.0, 550.0, c(0x4a3030));
    b.shape(&[(562.0, 306.0), (628.0, 306.0), (664.0, 430.0), (526.0, 430.0)], c(0xffe8bc), c(0xf4c488));
    let chair = c(0x8a4a58);
    b.shape(&curve(&[(250.0, 940.0), (236.0, 640.0), (280.0, 540.0), (400.0, 506.0), (520.0, 540.0), (560.0, 640.0), (548.0, 940.0)], true), chair, chair.mix(Color::BLACK, 0.2));
    for (kx, ky) in [(340.0, 600.0), (400.0, 580.0), (460.0, 600.0), (370.0, 660.0), (430.0, 660.0)] {
        b.dot(kx, ky, 6.0, chair.mix(Color::BLACK, 0.45));
    }
    b.pillow(410.0, 740.0, 150.0, 112.0, 0.10, c(0xe8b868));
    b.shape(&curve(&[(262.0, 838.0), (400.0, 806.0), (540.0, 836.0), (552.0, 936.0), (250.0, 940.0)], true), chair.mix(Color::WHITE, 0.14), chair);
    for sx in [196.0, 516.0] {
        b.shape(&curve(&[(sx, 760.0), (sx + 44.0, 726.0), (sx + 88.0, 760.0), (sx + 84.0, 976.0), (sx + 6.0, 976.0)], true), chair.mix(Color::WHITE, 0.10), chair.mix(Color::BLACK, 0.16));
    }
    let throw = curve(&[(510.0, 744.0), (560.0, 720.0), (612.0, 748.0), (622.0, 860.0), (606.0, 930.0), (524.0, 928.0), (508.0, 840.0)], true);
    b.wash(&throw, c(0xf4e4cc), c(0xd4b898));
    b.line_raw(&throw, true, 2.6, b.ink);
    for i in 0..5 {
        b.line_raw(&[(514.0, 772.0 + i as f32 * 32.0), (614.0, 772.0 + i as f32 * 32.0)], false, 5.0, c(0x6aa098).with_alpha(0.8));
    }
    b.shape(&[(752.0, 906.0), (764.0, 906.0), (758.0, 1016.0), (746.0, 1016.0)], c(0x8a5a40), c(0x6a4030));
    b.shape(&[(866.0, 906.0), (878.0, 906.0), (884.0, 1016.0), (872.0, 1016.0)], c(0x8a5a40), c(0x6a4030));
    b.shape(&oval(815.0, 900.0, 100.0, 24.0), c(0xd89a68), c(0xb87c50));
    mug(b, 850.0, 898.0, 46.0, c(0x6aa8b0));
    for (i, (v, bw)) in [(0xc85a5au32, 84.0), (0xe8c070, 74.0)].into_iter().enumerate() {
        b.boxed(778.0 - bw / 2.0, 882.0 - i as f32 * 16.0, bw, 16.0, c(v));
    }
    // Bücherstapel am Boden und große Pflanze
    for (i, (v, bw)) in [(0x4f7fb8u32, 150.0), (0xe0a850, 132.0), (0x5a9a80, 140.0), (0xb84a70, 118.0), (0xe8d0a8, 124.0)].into_iter().enumerate() {
        b.boxed(1240.0 - bw / 2.0 + (i % 2) as f32 * 8.0, 942.0 - i as f32 * 22.0, bw, 22.0, c(v));
    }
    b.plant(1400.0, 1000.0, 170.0, 10, c(0xe0b088), c(0x4a9674));
    let on = 1.0 - s.day * 0.55;
    let l = b.garland(&[(530.0, 40.0), (640.0, 82.0), (760.0, 50.0), (880.0, 84.0), (1000.0, 50.0), (1130.0, 84.0), (1260.0, 50.0), (1390.0, 40.0)], 46.0);
    d.fairy(l, on);
    d.light(960.0, 370.0, 860.0, s.window, false);
    d.light(1650.0, 420.0, 520.0, [0.34 * on, 0.21 * on, 0.12 * on], false);
    d.light(594.0, 420.0, 640.0, [0.96, 0.58, 0.28], true);
    d.glow(594.0, 384.0, 240.0, c(0xffdca0).with_alpha(0.5), true);
    d.parts.push(Part::Lamp { cx: 594.0, cy: 420.0, r: 640.0, hit: [524.0, 300.0, 142.0, 136.0] });
    steam(&mut d, 850.0, 856.0, 34.0);
    d
}

// ------------------------------------------------------------------ Strandhaus

pub fn beach(w: i32, h: i32, f: Fit, s: &Sky) -> Draft {
    let mut d = Draft::new(w, h, f, c(0x14243c));
    let win = [360.0, 100.0, 1200.0, 540.0];
    paint_sky(&mut d.out, s, win, 7);
    let [x, y, ww, hh] = win;
    let night = 1.0 - s.day;
    let o = &mut d.out;
    let tone = |n: u32, t: u32| c(n).mix(c(t), s.day);
    let sea = y + 292.0;
    // Inseln am Horizont
    for (ix, iw, ih) in [(x + 150.0, 190.0, 54.0), (x + 830.0, 260.0, 76.0), (x + 1010.0, 170.0, 40.0)] {
        o.wash(&curve(&[(ix - iw / 2.0, sea + 2.0), (ix - iw * 0.3, sea - ih * 0.6), (ix - iw * 0.05, sea - ih), (ix + iw * 0.2, sea - ih * 0.55), (ix + iw * 0.36, sea - ih * 0.4), (ix + iw / 2.0, sea + 2.0)], true), tone(0x2c3a78, 0x7cb0c0).mix(s.low, 0.25), tone(0x2c3a78, 0x7cb0c0).mix(s.low, 0.45));
    }
    o.wash(&[(x, sea), (x + ww, sea), (x + ww, y + 450.0), (x, y + 450.0)], tone(0x2a3c88, 0x3f9ccc).mix(s.low, 0.35), tone(0x1c4a86, 0x58c8cc));
    // Widerschein der Sonne oder des Mondes
    let ha = if s.elev < -4.0 { if s.ha > 0.0 { s.ha - 180.0 } else { s.ha + 180.0 } } else { s.ha };
    let gx = x + ww * (0.5 + 0.38 * (ha / 115.0).clamp(-1.0, 1.0));
    for i in 0..46 {
        let v = i as f32 / 46.0;
        let half = (14.0 + 90.0 * v) * (0.3 + 0.7 * o.rnd());
        let off = (o.rnd() - 0.5) * (18.0 + 60.0 * v);
        let gy = sea + 4.0 + v * 140.0;
        o.line_raw(&[(gx + off - half, gy), (gx + off + half, gy)], false, 1.6 + 2.4 * v, s.low.mix(Color::WHITE, 0.5).with_alpha(0.5 - 0.25 * v));
    }
    for i in 0..36 {
        let (wx, v, r) = (x + o.rnd() * ww, o.rnd(), o.rnd());
        let wy = sea + 10.0 + v * 130.0;
        let l = (16.0 + 40.0 * r) * (0.5 + v);
        o.line_raw(&curve(&[(wx - l, wy), (wx - l * 0.4, wy - 3.0), (wx + l * 0.2, wy), (wx + l, wy - 2.0)], false), false, 1.4 + 1.4 * v, if i % 2 == 0 { Color::WHITE.with_alpha(0.28) } else { tone(0x142c68, 0x2c88b8).with_alpha(0.5) });
    }
    // Segelboot
    let (bx, by) = (x + 700.0, sea + 34.0);
    o.flat(&curve(&[(bx - 34.0, by), (bx + 36.0, by), (bx + 24.0, by + 14.0), (bx - 24.0, by + 14.0)], true), tone(0x3c2c50, 0xc86a58));
    o.flat(&[(bx + 2.0, by - 74.0), (bx + 2.0, by - 4.0), (bx + 38.0, by - 6.0)], tone(0xa8b0e0, 0xffffff));
    o.flat(&[(bx - 3.0, by - 62.0), (bx - 3.0, by - 4.0), (bx - 28.0, by - 6.0)], tone(0x8a94cc, 0xf4e8dc));
    // Strand mit Schaumkante
    let foam = |t: f32, o: f32| (x + t * ww, y + 440.0 + (t * 9.0 + 0.4).sin() * 7.0 + (t * 4.0).sin() * 12.0 + o);
    for (off, a) in [(-9.0, 0.35), (0.0, 0.9)] {
        let mut p: Vec<P> = (0..=60).map(|i| foam(i as f32 / 60.0, off)).collect();
        p.extend([(x + ww, y + hh + 4.0), (x, y + hh + 4.0)]);
        o.flat(&p, tone(0xb4c0ec, 0xffffff).with_alpha(a));
    }
    let mut p: Vec<P> = (0..=60).map(|i| foam(i as f32 / 60.0, 11.0)).collect();
    p.extend([(x + ww, y + hh + 4.0), (x, y + hh + 4.0)]);
    o.wash(&p, tone(0x6a6496, 0xf0dcb0), tone(0x585486, 0xe4c890));
    for _ in 0..120 {
        let (px, py, r) = (x + o.rnd() * ww, y + 478.0 + o.rnd() * 60.0, o.rnd());
        o.dot(px, py, 1.0 + r, tone(0x4c4a7c, 0xc8a870).with_alpha(0.5));
    }
    // Palmen
    for (px, lean, tall) in [(x + 86.0, 46.0, 330.0), (x + 1130.0, -60.0, 290.0)] {
        let foot = y + hh - 20.0;
        let trunk = curve(&[(px, foot), (px + lean * 0.35, foot - tall * 0.5), (px + lean, foot - tall)], false);
        o.line_raw(&trunk, false, 17.0, tone(0x2c2848, 0x9a7050));
        for t in (2..trunk.len()).step_by(4) {
            o.line_raw(&[(trunk[t].0 - 8.0, trunk[t].1), (trunk[t].0 + 8.0, trunk[t].1 - 2.0)], false, 2.0, tone(0x1c1c38, 0x70503c));
        }
        let (cx, cy) = (px + lean, foot - tall);
        for i in 0..9 {
            let a = -std::f32::consts::PI * (i as f32 / 8.0 * 1.2 - 0.1);
            let len = 118.0 + 26.0 * o.rnd();
            let tip = (cx + a.cos() * len, cy + a.sin() * len * 0.55 + 52.0);
            let mid = (cx + a.cos() * len * 0.55, cy + a.sin() * len * 0.62 - 14.0);
            let g = tone(0x1c3c50, 0x3f9468).mix(tone(0x305c60, 0x8ac870), 0.35 * (i % 3) as f32);
            let spine = curve(&[(cx, cy), mid, tip], false);
            let mut leaf = spine.clone();
            leaf.extend(spine.iter().enumerate().rev().map(|(n, q)| (q.0 - 2.0, q.1 + 24.0 * (n as f32 / spine.len() as f32 * std::f32::consts::PI).sin())));
            o.flat(&leaf, g);
            o.line_raw(&spine, false, 2.4, g.mix(Color::WHITE, 0.2));
        }
    }
    d.air.push((What::Glitter, [x, sea + 4.0, ww, 138.0], s.low.mix(Color::WHITE, 0.72).with_alpha(0.75), true));

    let b = &mut d.room;
    b.wall(win, c(0xd8e8e4), c(0xc0d8d6));
    // Weiße Bretterwand
    for i in 0..13 {
        let by = i as f32 * 68.0;
        let cut = by > y - 40.0 && by < y + hh + 40.0;
        for (a, e) in if cut { [(-20.0, x - 30.0), (x + ww + 30.0, 1940.0)] } else { [(-20.0, 1940.0), (0.0, 0.0)] } {
            if e > a {
                b.line_raw(&[(a, by - 7.0), (e, by - 7.0)], false, 10.0, c(0x6a98a4).with_alpha(0.16));
                b.ink(&[(a, by), (e, by)], 1.8);
            }
        }
    }
    boards(b, 868.0, c(0xe0c09a), c(0xc49c78), &[920.0, 984.0]);
    frame(b, win, 26.0, c(0xf8f4ec), &[0.333, 0.667], &[]);
    // Leichte helle Vorhänge
    b.curtain(262.0, 392.0, 52.0, 780.0, -44.0, c(0xf4ece4));
    b.curtain(1658.0, 1528.0, 52.0, 780.0, 44.0, c(0xf4ece4));
    b.boxed(230.0, 40.0, 1460.0, 14.0, c(0xb88a60));
    b.boxed(320.0, 640.0, 1280.0, 28.0, c(0xf0d8b4));
    // Auf der Fensterbank
    cat_sitting(b, 890.0, 640.0, 1.15, c(0xd0a070), c(0xfff0dc), &mut d.parts);
    b.plant(480.0, 640.0, 90.0, 7, c(0x58a0b0), c(0x58a878));
    b.shape(&curve(&[(1120.0, 640.0), (1108.0, 612.0), (1130.0, 590.0), (1160.0, 598.0), (1172.0, 622.0), (1160.0, 640.0)], true), c(0xffd8c8), c(0xf0a898));
    for i in 0..4 {
        b.ink(&curve(&[(1140.0, 636.0), (1118.0 + i as f32 * 15.0, 604.0 + (i as f32 - 1.5).abs() * 4.0)], false), 1.8);
    }
    b.shape(&curve(&[(1230.0, 640.0), (1224.0, 590.0), (1236.0, 566.0), (1262.0, 566.0), (1274.0, 590.0), (1268.0, 640.0)], true), c(0xb8e4e4).with_alpha(0.88), c(0x88c8cc));
    b.boxed(1234.0, 552.0, 30.0, 16.0, c(0xc89a68));
    b.shape(&curve(&[(1234.0, 638.0), (1236.0, 620.0), (1264.0, 616.0), (1266.0, 638.0)], true), c(0xf4dcac), c(0xe4c48c));
    for (i, (v, bw)) in [(0xe88a70u32, 112.0), (0x58a8b8, 96.0)].into_iter().enumerate() {
        b.boxed(1400.0 - bw / 2.0, 624.0 - i as f32 * 16.0, bw, 16.0, c(v));
    }
    // Surfbrett links, Bild, Rettungsring rechts
    let board = curve(&[(118.0, 900.0), (76.0, 780.0), (66.0, 520.0), (96.0, 300.0), (138.0, 214.0), (180.0, 300.0), (206.0, 520.0), (190.0, 780.0), (152.0, 900.0)], true);
    b.wash(&board, c(0xff9a78), c(0xf4c470));
    b.line_raw(&board, true, 3.0, b.ink);
    b.line_raw(&curve(&[(138.0, 220.0), (136.0, 560.0), (134.0, 894.0)], false), false, 5.0, c(0xfff8ec));
    b.line_raw(&curve(&[(74.0, 620.0), (136.0, 570.0), (202.0, 620.0)], false), false, 14.0, c(0x4fa8b8));
    b.line_raw(&curve(&[(76.0, 660.0), (136.0, 610.0), (200.0, 660.0)], false), false, 8.0, c(0xfff8ec));
    let ring = (1790.0, 250.0);
    for (r, col) in [(82.0, b.ink), (79.0, c(0xfff4ec)), (42.0, b.ink), (39.0, c(0xd0e2e0))] {
        b.dot(ring.0, ring.1, r, col);
    }
    for i in 0..4 {
        let a = i as f32 * std::f32::consts::FRAC_PI_2 + 0.5;
        let arc: Vec<P> = (0..8).map(|j| a + j as f32 * 0.09).map(|t| (ring.0 + t.cos() * 60.5, ring.1 + t.sin() * 60.5)).collect();
        b.line_raw(&arc, false, 35.0, c(0xf07060));
    }
    // Korbsessel rechts mit Kissen, Lampe, Tischchen
    b.shape(&curve(&[(1560.0, 960.0), (1530.0, 760.0), (1580.0, 640.0), (1720.0, 590.0), (1860.0, 640.0), (1910.0, 760.0), (1880.0, 960.0)], true), c(0xd8a878), c(0xb08050));
    for i in 0..7 {
        let t = i as f32 / 6.0;
        b.line_raw(&curve(&[(1552.0 + 336.0 * t, 800.0), (1610.0 + 220.0 * t, 680.0 + 50.0 * (t - 0.5).abs()), (1690.0 + 60.0 * t, 606.0)], false), false, 3.0, c(0x8a5c38).with_alpha(0.6));
    }
    b.pillow(1720.0, 760.0, 220.0, 150.0, 0.04, c(0x68b8c0));
    b.shape(&curve(&[(1548.0, 870.0), (1720.0, 836.0), (1892.0, 870.0), (1884.0, 966.0), (1556.0, 966.0)], true), c(0xfff0e0), c(0xe8d0b8));
    // Teppich
    let rug = oval(900.0, 988.0, 430.0, 66.0);
    b.wash(&rug, c(0x7cc4c4), c(0x5aa4ac));
    b.line_raw(&rug, true, 2.8, b.ink);
    for k in [0.86, 0.62, 0.36] {
        b.line_raw(&oval(900.0, 988.0, 430.0 * k, 66.0 * k), true, 6.0, c(0xfff4e4).with_alpha(0.9));
    }
    // Sitzkissen und Tischchen mit Limonade
    b.shape(&curve(&[(390.0, 900.0), (400.0, 850.0), (520.0, 832.0), (640.0, 850.0), (652.0, 900.0), (630.0, 964.0), (520.0, 976.0), (410.0, 964.0)], true), c(0xf4b880), c(0xd89060));
    b.ink(&curve(&[(520.0, 834.0), (470.0, 890.0), (462.0, 964.0)], false), 2.0);
    b.ink(&curve(&[(520.0, 834.0), (570.0, 890.0), (580.0, 964.0)], false), 2.0);
    b.shape(&oval(1240.0, 880.0, 92.0, 22.0), c(0xf8f0e4), c(0xdcccb8));
    b.shape(&[(1172.0, 888.0), (1184.0, 888.0), (1176.0, 990.0), (1164.0, 990.0)], c(0xd8b890), c(0xb89468));
    b.shape(&[(1296.0, 888.0), (1308.0, 888.0), (1316.0, 990.0), (1304.0, 990.0)], c(0xd8b890), c(0xb89468));
    b.shape(&[(1206.0, 812.0), (1250.0, 812.0), (1244.0, 878.0), (1212.0, 878.0)], c(0xfff0b0).with_alpha(0.92), c(0xffd870));
    b.dot(1250.0, 812.0, 17.0, b.ink);
    b.dot(1250.0, 812.0, 14.5, c(0xffe060));
    b.line_raw(&[(1220.0, 850.0), (1236.0, 780.0)], false, 5.0, c(0xf07060));
    // Hängelampe aus Korb
    b.ink(&[(1440.0, -10.0), (1440.0, 150.0)], 3.0);
    b.shape(&curve(&[(1422.0, 150.0), (1458.0, 150.0), (1504.0, 206.0), (1512.0, 256.0), (1368.0, 256.0), (1376.0, 206.0)], true), c(0xf4d0a0), c(0xd8a468));
    for t in [170.0, 194.0, 220.0, 242.0] {
        let half = 22.0 + (t - 150.0) * 0.46;
        b.ink(&[(1440.0 - half, t), (1440.0 + half, t)], 1.8);
    }
    b.vine(300.0, -10.0, 170.0, 16.0, c(0x58a884));
    b.vine(1640.0, -10.0, 210.0, -16.0, c(0x4a9a78));
    let l = b.garland(&[(230.0, 46.0), (440.0, 88.0), (660.0, 56.0), (880.0, 90.0), (1100.0, 56.0), (1320.0, 88.0), (1520.0, 60.0), (1690.0, 46.0)], 62.0);
    d.fairy(l, night);
    d.light(960.0, 360.0, 1050.0, s.window, false);
    d.light(1440.0, 270.0, 640.0, [0.90, 0.56, 0.30], true);
    d.glow(1440.0, 250.0, 230.0, c(0xffd8a0).with_alpha(0.48), true);
    d.parts.push(Part::Lamp { cx: 1440.0, cy: 270.0, r: 640.0, hit: [1364.0, 146.0, 152.0, 116.0] });
    d
}
