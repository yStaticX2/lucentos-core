fn main() {
    let p = std::env::args().nth(1).unwrap();
    let f = std::io::BufReader::new(std::fs::File::open(p).unwrap());
    let mut d = lucent_pack::zstd::Decoder::new(f);
    let t = std::time::Instant::now();
    let n = std::io::copy(&mut d, &mut std::io::stdout().lock());
    eprintln!("{n:?} in {:?}", t.elapsed());
}
