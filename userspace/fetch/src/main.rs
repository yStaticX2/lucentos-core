//! lucent-fetch ADRESSE [-o DATEI] – lädt über HTTP oder HTTPS (eigenes TLS 1.3).

use lucent_crypto::x509::Roots;
use std::io::{Read, Write};

fn mb(b: u64) -> String {
    format!("{:.1} MB", b as f64 / 1_048_576.0).replace('.', ",")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut url = None;
    let mut out = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" => {
                out = args.get(i + 1).cloned();
                i += 1;
            }
            "-h" | "--help" => {
                println!("lucent-fetch ADRESSE [-o DATEI]\n  ohne -o geht der Inhalt auf die Standardausgabe");
                return;
            }
            a => url = Some(a.to_string()),
        }
        i += 1;
    }
    let Some(url) = url else {
        eprintln!("lucent-fetch: Adresse fehlt (lucent-fetch --help)");
        std::process::exit(2);
    };
    let roots = Roots::load(&std::env::var("LUCENT_ROOTS").unwrap_or(lucent_fetch::ROOTS.into()));
    let res = match out {
        Some(path) => {
            let t0 = std::time::Instant::now();
            let mut last = 0u64;
            let r = lucent_fetch::download(&url, &path, &roots, |got, total| {
                if got - last < 512 * 1024 && Some(got) != total {
                    return;
                }
                last = got;
                let pct = total.map(|t| format!(" ({} %)", got * 100 / t.max(1))).unwrap_or_default();
                let all = total.map(|t| format!(" / {}", mb(t))).unwrap_or_default();
                eprint!("\r  {}{all}{pct}   ", mb(got));
            });
            if let Ok(n) = r {
                let s = t0.elapsed().as_secs_f64().max(0.001);
                eprintln!("\r  {} in {:.1} s ({}/s)        ", mb(n), s, mb((n as f64 / s) as u64));
            }
            r.map(|_| ())
        }
        None => lucent_fetch::get(&url, &roots).and_then(|(_, mut body)| {
            let mut so = std::io::stdout().lock();
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let n = body.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    return Ok(());
                }
                if so.write_all(&buf[..n]).is_err() {
                    return Ok(());
                }
            }
        }),
    };
    if let Err(e) = res {
        eprintln!("lucent-fetch: {e}");
        std::process::exit(1);
    }
}
