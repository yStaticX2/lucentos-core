//! Testprogramm für den Rechner des Entwicklers: `cargo run --example hol -- host [pfad]`
use std::io::{Read, Write};

fn main() {
    let mut a = std::env::args().skip(1);
    let host = a.next().expect("host");
    let path = a.next().unwrap_or("/".into());
    let roots = lucent_crypto::x509::Roots::load(&std::env::var("ROOTS").unwrap_or("/etc/ssl/cert.pem".into()));
    eprintln!("{} Wurzelzertifikate", roots.certs.len());
    let now = std::env::var("NOW").ok().and_then(|v| v.parse().ok()).unwrap_or(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64);
    let sni = std::env::var("SNI").unwrap_or(host.clone());
    let sock = std::net::TcpStream::connect((host.as_str(), 443)).unwrap();
    let t0 = std::time::Instant::now();
    let mut t = match lucent_crypto::tls::Tls::connect(sock, &sni, &roots, now) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("FEHLER: {e}");
            std::process::exit(1);
        }
    };
    eprintln!("Handshake ok in {:?}", t0.elapsed());
    write!(t, "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nUser-Agent: lucent\r\n\r\n").unwrap();
    let mut out = Vec::new();
    t.read_to_end(&mut out).unwrap();
    let s = String::from_utf8_lossy(&out);
    println!("{}", s.lines().next().unwrap_or(""));
    eprintln!("{} Bytes", out.len());
}
