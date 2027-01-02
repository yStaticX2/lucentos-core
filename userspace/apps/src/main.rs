//! Eigene Apps von VitreOS in einem Programm:
//! `lucent-apps notizen | text [datei] | kalender | monitor | mail | bilder [datei] | laufwerke | konsole`
//!
//! `lucent-apps --preview bild.png <app> [schriftordner]` zeichnet das Fenster als PNG.

mod calendar;
mod disks;
mod editor;
mod mime;
mod post;
mod kit;
mod konsole;
mod mail;
mod media;
mod monitor;
mod notes;
mod pad;
mod text;
mod video;

use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(String::as_str);
    if arg(0) == Some("--preview") {
        return preview(arg(1).unwrap_or("app.png"), arg(2).unwrap_or(""), arg(3).unwrap_or("/usr/share/fonts/lucent"));
    }
    let r = match arg(0) {
        Some("text") => kit::run(text::Text::new(arg(1).map(PathBuf::from)), "text", 860, 620),
        Some("notizen") => kit::run(notes::Notes::new(kit::home().join("Dokumente/Notizen")), "notizen", 880, 600),
        Some("kalender") => kit::run(calendar::Calendar::new(calendar::file()), "kalender", 980, 660),
        Some("monitor") => kit::run(monitor::Monitor::new(), "monitor", 900, 640),
        Some("mail") => kit::run(mail::Mail::new(mail::file()), "mail", 1080, 680),
        Some("bilder") => kit::run(media::Media::new(arg(1).map(PathBuf::from)), "bilder", 960, 680),
        Some("laufwerke") => kit::run(disks::Disks::new(), "laufwerke", 980, 660),
        Some("konsole") => kit::run(konsole::Konsole::new(), "konsole", 1280, 720),
        _ => Err("Aufruf: lucent-apps notizen | text [datei] | kalender | monitor | mail | bilder [datei] | laufwerke | konsole".into()),
    };
    if let Err(e) = r {
        eprintln!("lucent-apps: {e}");
        std::process::exit(1);
    }
}

fn preview(out: &str, app: &str, fonts: &str) {
    let d = std::env::temp_dir().join(format!("lucent-apps-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&d);
    let put = |n: &str, t: &str| {
        let p = d.join(n);
        let _ = std::fs::write(&p, t);
        p
    };
    match app {
        "text" => {
            let p = put("Plan.md", "# VitreOS\n\nEin eigenes Betriebssystem auf dem Linux-Kernel, mit eigener Oberfläche, eigenen Apps und einem Dock, das sich federnd bewegt.\n\n## Als Nächstes\n- App-Store im neuen Design\n- Mail\n- Aufgabenmanager mit System-Monitor\n\n> Alles in Liquid Glass.\n");
            kit::preview(&mut text::Text::new(Some(p)), out, fonts, 860, 620);
        }
        "notizen" => {
            put("a.md", "# Einkauf\n- Milch\n- Brot\n- Kaffee\n");
            std::thread::sleep(std::time::Duration::from_millis(20));
            put("b.md", "Spielabend\nFreitag 20 Uhr, Rocket League mit Kim und Alex");
            std::thread::sleep(std::time::Duration::from_millis(20));
            put("c.md", "# Ideen für VitreOS\n\n- Nachtmodus für den Bildschirm\n- FPS-Anzeige in Spielen\n- Dynamic Island\n\n> Erst die Apps fertig machen.\n");
            kit::preview(&mut notes::Notes::new(d.clone()), out, fonts, 880, 600);
        }
        "kalender" => kit::preview(&mut calendar::Calendar::demo(d.join("k.ics")), out, fonts, 980, 660),
        "mail" | "mail-konto" => kit::preview(&mut mail::Mail::demo(app != "mail"), out, fonts, 1080, 680),
        "mail-auswahl" => kit::preview(&mut mail::Mail::new("/nirgends/mail.conf".into()), out, fonts, 1080, 680),
        "mail-webde" => {
            let mut m = mail::Mail::new("/nirgends/mail.conf".into());
            m.pick = Some(1);
            kit::preview(&mut m, out, fonts, 1080, 680)
        }
        // Bild aus LUCENT_BILD, sonst die leere Ansicht
        "bilder" => {
            let p = std::env::var_os("LUCENT_BILD").map(PathBuf::from);
            kit::preview(&mut media::Media::new(p).ready(), out, fonts, 960, 680)
        }
        a if a.starts_with("laufwerke") => kit::preview(&mut disks::Disks::demo(a), out, fonts, 980, 660),
        a if a.starts_with("konsole") => kit::preview(&mut konsole::Konsole::demo(a), out, fonts, 1920, 1080),
        _ => kit::preview(&mut monitor::Monitor::demo(app == "monitor-prozesse"), out, fonts, 900, 640),
    }
    let _ = std::fs::remove_dir_all(&d);
}
