fn main() {
    let mut a = std::env::args().skip(1);
    let (src, dest) = (a.next().unwrap(), a.next().unwrap());
    let f = std::io::BufReader::new(std::fs::File::open(&src).unwrap());
    let r: Box<dyn std::io::Read> = if src.ends_with(".zst") { Box::new(lucent_pack::zstd::Decoder::new(f)) } else { Box::new(f) };
    let t = std::time::Instant::now();
    let st = lucent_pack::tar::extract(r, std::path::Path::new(&dest), 1, false, |_, _| {});
    eprintln!("{st:?} in {:?}", t.elapsed().as_secs_f32());
}
