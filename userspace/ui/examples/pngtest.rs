fn main() {
    for p in std::env::args().skip(1) {
        let d = std::fs::read(&p).unwrap();
        match lucent_ui::png::decode(&d) {
            Some(img) => {
                println!("{p}: {}x{}", img.w, img.h);
                std::fs::write(format!("{p}.neu.png"), lucent_ui::png::encode(&img)).unwrap();
            }
            None => println!("{p}: FEHLER"),
        }
    }
}
