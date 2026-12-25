//! Kontaktabzug: `abzug ziel.png schrift.ttf bild1.png …` – jedes App-Symbol bunt und in „VitreOS Mono“,
//! darunter die eigenen Symbole. Zum Prüfen mit den Augen.
use lucent_ui::icons::{draw_app, shrink, AppIcon, Icon, IconCache};
use lucent_ui::{font::Font, pack, Color, Image, Rect};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let font = Font::load(&a[1]);
    let imgs: Vec<Image> = a[2..].iter().filter_map(|p| lucent_ui::png::decode(&std::fs::read(p).ok()?)).map(|i| shrink(i, 128)).collect();
    let (cols, cell) = (14, 84);
    let rows = imgs.len().div_ceil(cols) as i32;
    let mut out = Image::new(cols as i32 * cell, (rows * 2 + 5) * cell);
    let (w, h) = (out.w, out.h);
    let mut cv = out.canvas();
    cv.fill_rect(Rect::new(0, 0, w, h), Color::rgb(0x23, 0x2A, 0x3A));
    let mut s = lucent_ui::settings::Settings::default();
    for (pass, name) in ["", pack::MONO].iter().enumerate() {
        s.set("appearance.icons", name);
        pack::select(&s);
        for (i, img) in imgs.iter().enumerate() {
            let (x, y) = ((i % cols) as i32 * cell + 14, (i / cols) as i32 * cell + 14 + pass as i32 * rows * cell);
            draw_app(&mut cv, font.as_ref(), "", "x", Some(img), x, y, 56);
        }
        let y = (rows * 2 + pass as i32) * cell + 14;
        for (i, k) in AppIcon::ALL.iter().enumerate() {
            k.draw(&mut cv, i as i32 * cell + 14, y, 56);
        }
    }
    let mut ic = IconCache::new();
    let y = (rows * 2 + 2) * cell;
    for (i, n) in ["Alpha", "Beta", "Rot", "Zug", "Quer"].iter().enumerate() {
        draw_app(&mut cv, font.as_ref(), "", n, None, i as i32 * cell + 14, y + 14, 56);
    }
    let all = [Icon::Folder, Icon::File, Icon::Doc, Icon::Archive, Icon::Image, Icon::Music, Icon::Video, Icon::Home, Icon::Desktop, Icon::Trash, Icon::Usb, Icon::Drive, Icon::Eye, Icon::Star, Icon::Cloud, Icon::Download];
    for (i, k) in all.iter().enumerate() {
        ic.draw(&mut cv, *k, (i % cols) as i32 * cell + 18, y + cell + 18 + (i / cols) as i32 * cell, 48, Color::rgb(10, 132, 255));
    }
    std::fs::write(&a[0], lucent_ui::png::encode(&out)).expect("PNG");
}
