//! lucent-shell – Compositor und Desktop von LucentOS Core.
//!
//! Aufruf:
//!   lucent-shell                               normaler Betrieb (DRM + evdev)
//!   lucent-shell --preview bild.png 1920x1080 [desktop|search|menu|windows] [schriftordner]
//!                                              Vorschaubild rendern (ohne Grafikkarte)
//!   lucent-shell --headless 1280x800 ausgabeordner [schriftordner]
//!                                              Wayland-Server ohne Grafikkarte (Tests)
//!   lucent-shell --keymap de|us                xkb-Belegung ausgeben
//!
//! Die Hauptschleife wartet in poll() auf Ereignisse. Ohne Eingaben und Animationen wird
//! nichts gezeichnet – die CPU-Last im Leerlauf ist null.

mod apps;
mod calc;
mod cursor;
mod desktop;
mod gpu;
mod drm;
mod input;
mod lock;
mod notify;
mod system;
mod tidy;
mod xkb;
mod vt;
mod xwm;
mod wl;

use desktop::{Action, Desktop};
use lucent_ui::Image;
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("--preview") {
        preview(&args[2..]);
        return;
    }
    if args.get(1).map(|s| s.as_str()) == Some("--headless") {
        lsys::ignore_signal(lsys::SIGCHLD);
        if let Err(e) = headless(&args[2..]) {
            eprintln!("lucent-shell: {e}");
            std::process::exit(1);
        }
        return;
    }
    // Alle Zeigerformen als Bild (zum Ansehen): --zeiger datei.png
    if args.get(1).map(|s| s.as_str()) == Some("--zeiger") {
        let mut img = Image::new(64 * 12, 64 * 3);
        img.canvas().clear(lucent_ui::Color::rgb(0x50, 0x50, 0x58));
        for (row, style) in ["hell", "dunkel", "akzent"].iter().enumerate() {
            for (col, n) in [1u32, 9, 4, 13, 26, 27, 28, 29, 8, 15, 6, 0].iter().enumerate() {
                let (px, hx, hy) = cursor::image(*n, style, 1.6, lucent_ui::Color::rgb(0x0A, 0x84, 0xFF));
                let c = Image { w: 64, h: 64, px };
                img.canvas().draw_image(&c, col as i32 * 64, row as i32 * 64, 1.0);
                img.canvas().fill_rect(lucent_ui::Rect::new(col as i32 * 64 + hx, row as i32 * 64 + hy, 1, 1), lucent_ui::Color::rgb(255, 0, 0));
            }
        }
        std::fs::write(&args[2], lucent_ui::png::encode(&img)).expect("PNG");
        return;
    }
    if args.get(1).map(|s| s.as_str()) == Some("--bench") {
        bench(&args[2..]);
        return;
    }
    if args.get(1).map(|s| s.as_str()) == Some("--keymap") {
        print!("{}", xkb::keymap(lucent_ui::keymap::Layout::parse(args.get(2).map(|s| s.as_str()).unwrap_or("de"))));
        return;
    }
    if let Err(e) = run() {
        eprintln!("lucent-shell: {e}");
        std::process::exit(1);
    }
}

fn preview(args: &[String]) {
    let out = args.first().cloned().unwrap_or_else(|| "preview.png".into());
    let (w, h) = args
        .get(1)
        .and_then(|s| s.split_once('x'))
        .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
        .unwrap_or((1920, 1080));
    let scene = args.get(2).map(|s| s.as_str()).unwrap_or("desktop");
    let fonts = args.get(3).map(|s| s.as_str()).unwrap_or(desktop::FONT_DIR);
    let mut d = Desktop::new(w, h, fonts);
    match scene {
        // Rechtsklick auf eine App im Infobereich, oben in der Menüleiste und in der klassischen Liste
        "infobereich" | "infobereich-klassisch" => {
            let app = |k: &str, n: &str| desktop::TrayApp { key: k.into(), id: n.into(), name: n.into(), image: None };
            d.set_tray(vec![app("a", "Discord"), app("b", "Steam")]);
            d.preview_context(scene != "infobereich");
        }
        "search" => {
            d.open_search(0);
            d.preview_query("te");
        }
        "calc" => {
            d.open_search(0);
            d.preview_query("12*(3+4)");
        }
        "menu" => d.preview_menu(),
        "foto" => {
            d.preview_clips();
            d.add_window("Dateien", "files", 900, 560, true, 0);
            d.preview_shot();
        }
        "kontrolle-text" => {
            let id = d.add_window("Terminal", "terminal", 1100, 560, true, 0);
            let mut img = Image::new(1100, 560);
            if let Some(f) = lucent_ui::font::Fonts::load(fonts).mono {
                for i in 0..24 {
                    f.draw(&mut img.canvas(), 12.0, 24.0 + i as f32 * 22.0, &"VitreOS ❯ lucent-files --laufwerk sda sdb ".repeat(3), 15.0, lucent_ui::Color::WHITE);
                }
            }
            d.set_content(id, img);
            d.finish_animations();
            d.preview_quick(desktop::QuickKind::Control);
        }
        // Bewegung: „auf-120“ = 120 ms nach dem Öffnen, „wlan-120“ und „zurueck-120“ = Seitenwechsel
        s if s.starts_with("auf-") || s.starts_with("wlan-") || s.starts_with("zurueck-") => {
            let (what, ms) = s.split_once('-').unwrap();
            let ms: u64 = ms.parse().unwrap_or(0);
            let start = 10_000u64.saturating_sub(ms);
            d.preview_motion(what, start);
        }
        s if s.starts_with("leiste-") => {
            d.settings.set("bar.height", &s[7..]);
            d.add_window("Dateien", "files", 900, 560, true, 0);
        }
        // Hintergrund: „bild=winterhuette“ oder „bild=/pfad.png“
        s if s.starts_with("bild=") => d.load_wall(s[5..].to_string()),
        "kontrolle" => d.preview_quick(desktop::QuickKind::Control),
        "wlan" => d.preview_quick(desktop::QuickKind::Wifi),
        // „musik“ = Player unten links, „musik=winterhuette“ mit diesem Hintergrund
        s if s.starts_with("musik") => {
            d.load_wall(s.strip_prefix("musik=").unwrap_or("aurora").to_string());
            d.finish_animations();
            d.preview_player(true);
            d.finish_animations();
        }
        "bluetooth" => d.preview_quick(desktop::QuickKind::Bluetooth),
        "ton" => d.preview_quick(desktop::QuickKind::Sound),
        "ablage" => d.preview_quick(desktop::QuickKind::Clipboard),
        "neu" => {
            let text = "## 17.12.2026\n- Neuer Dateimanager „Dateien“: kopieren, verschieben, umbenennen, Papierkorb und Archive entpacken (zip, tar, tar.gz, tar.zst)\n- Schnellmenüs für WLAN und Lautstärke in der Leiste\n- Fenster lassen sich minimieren und maximieren\n- Neue Einstellungsseiten: Bildschirm, Ton, Maus & Tastatur\n- Weichere Animationen beim Wechseln der Arbeitsflächen\n- Terminal: schlichter Prompt, wahlweise fish\n";
            if let Some(n) = desktop::News::parse("202612172100", "0.1 (2026-12-17, abc1234)", text) {
                d.show_news(n);
            }
        }
        // „neuig-150“ = 150 ms nach dem Öffnen des Fensters
        s if s.starts_with("neuig-") => {
            d.animating(10_000u64.saturating_sub(s[6..].parse().unwrap_or(0)));
            d.show_news(desktop::News::parse("1", "0.6.2", "## 20.12.2026\n- Erster Punkt\n- Zweiter Punkt\n- Dritter Punkt\n").unwrap());
        }
        // „start-900“ = 900 ms nach Beginn der Start-Animation
        s if s.starts_with("start-") => d.start_splash(10_000u64.saturating_sub(s[6..].parse().unwrap_or(0))),
        // „hinein-900“ = 900 ms nach dem Anmelden
        s if s.starts_with("hinein-") => d.preview_enter(10_000u64.saturating_sub(s[7..].parse().unwrap_or(0))),
        // „lampe-200“ = 200 ms nach dem Öffnen, „weg-200“ nach dem Schließen, „dock-100“ = eine App kommt ins Dock
        s if s.starts_with("lampe-") || s.starts_with("weg-") || s.starts_with("dock-") => {
            let (what, ms) = s.split_once('-').unwrap();
            let at = 10_000u64.saturating_sub(ms.parse().unwrap_or(0));
            let id = d.add_window("Dateien – Downloads", "files", 900, 560, true, 0);
            d.set_content(id, lucent_ui::wallpaper::builtin("lagune", 900, 560));
            d.finish_animations();
            d.animating(at);
            let (app, bg) = if what == "dock" { ("monitor", "nebel") } else { ("terminal", "ozean") };
            let id = d.add_window("Terminal", app, 1000, 600, true, if what == "weg" { 0 } else { at });
            d.set_content(id, lucent_ui::wallpaper::builtin(bg, 1000, 600));
            if what == "weg" {
                d.remove_window(id, at);
            }
        }
        // Aufbau mit Menüleiste und Dock
        "desk" | "mission" | "vorschau" | "zentrale" | "menue" | "mission-200" | "klassisch" => {
            if scene == "klassisch" {
                d.settings.set("bar.design", "classic");
            }
            for (t, a, bg, ww, hh) in [("Dateien – Downloads", "files", "lagune", 900, 560), ("Aufgabenmanager", "monitor", "nebel", 560, 620), ("Einstellungen", "settings", "graphit", 1000, 640), ("Terminal", "terminal", "ozean", 760, 480)] {
                let id = d.add_window(t, a, ww, hh, true, 0);
                d.set_content(id, lucent_ui::wallpaper::builtin(bg, ww, hh));
            }
            d.finish_animations();
            match scene {
                "mission" => d.preview_overview(0),
                "mission-200" => d.preview_overview(9_850),
                "vorschau" => d.preview_peek("terminal"),
                "menue" => d.preview_menu_of(3),
                "zentrale" => {
                    for (a, t, b) in [("firefox", "Download fertig", "vitreos-hintergrund.png"), ("terminal", "Build fertig", "lucentos-core.img wurde erstellt"), ("Discord", "Kim", "Spielen wir heute Abend?"), ("Discord", "Alex", "Bin um 20 Uhr da")] {
                        d.notify(a, t, b, 0);
                    }
                    d.notes.list.clear();
                    d.preview_quick(desktop::QuickKind::Center);
                }
                _ => {}
            }
        }
        // App-Register: „register“, „register=liste“, „register=themen“, „register=waben“,
        // „register=kacheln:st“ mit Suche, „register-200“ = 200 ms nach dem Öffnen
        s if s.starts_with("register") => {
            for (t, a, bg, ww, hh) in [("Dateien – Downloads", "files", "lagune", 900, 560), ("Terminal", "terminal", "ozean", 760, 480)] {
                let id = d.add_window(t, a, ww, hh, true, 0);
                d.set_content(id, lucent_ui::wallpaper::builtin(bg, ww, hh));
            }
            d.finish_animations();
            let ms: u64 = s.strip_prefix("register-").and_then(|m| m.parse().ok()).unwrap_or(9_000);
            let rest = s.split_once('=').map_or("kacheln", |x| x.1);
            let (view, query) = rest.split_once(':').unwrap_or((rest, ""));
            d.preview_register(view, query, 10_000 - ms);
        }
        // Bedenkzeit: „aus-1200“ = 1,2 s nach dem Klick auf Ausschalten, „neustart-1500“
        s if s.starts_with("aus-") || s.starts_with("neustart-") => {
            let (what, ms) = s.split_once('-').unwrap();
            let id = d.add_window("Dateien – Downloads", "files", 900, 560, true, 0);
            d.set_content(id, lucent_ui::wallpaper::builtin("lagune", 900, 560));
            d.finish_animations();
            let at = 10_000u64.saturating_sub(ms.parse().unwrap_or(0));
            d.preview_power(if what == "aus" { desktop::Power::Off } else { desktop::Power::Reboot }, at);
        }
        // Suche beim Tippen: „tippen-60“ = 60 ms nach dem letzten Buchstaben
        s if s.starts_with("tippen-") => {
            let ms: u64 = s[7..].parse().unwrap_or(0);
            let id = d.add_window("Dateien – Downloads", "files", 900, 560, true, 0);
            d.set_content(id, lucent_ui::wallpaper::builtin("lagune", 900, 560));
            d.finish_animations();
            d.open_search(0);
            let last = 10_000 - ms;
            d.preview_typed("ter", &[last - 360, last - 180, last]);
        }
        "lock" => d.preview_lock(),
        "login" => d.preview_login(),
        "notify" => d.preview_notes(),
        "windows" => {
            for (t, a, ww, hh) in [("Einstellungen", "settings", 660, 520), ("Terminal", "terminal", 640, 400)] {
                let id = d.add_window(t, a, ww, hh, true, 0);
                let mut img = Image::new(ww, hh);
                img.canvas().clear(lucent_ui::Color::rgba(28, 28, 30, 0.0));
                d.set_content(id, img);
            }
        }
        "apps" => {
            let f = d.add_window("Dateien", "files", 600, 400, true, 0);
            d.windows.iter_mut().for_each(|w| w.ws = 1);
            let _ = f;
            for (t, a, ww, hh) in [("Einstellungen", "settings", 660, 520), ("Terminal", "terminal", 640, 400)] {
                let id = d.add_window(t, a, ww, hh, true, 0);
                let mut img = Image::new(ww, hh);
                img.canvas().clear(lucent_ui::Color::rgba(28, 28, 30, 0.0));
                d.set_content(id, img);
            }
            d.preview_quick(desktop::QuickKind::Apps);
        }
        "wechsler" => {
            // Fensterwechsler: fünf Fenster, Alt gehalten, zweimal Tab
            for (t, a, bg) in [("Dateien – Downloads", "files", "lagune"), ("Firefox", "firefox", "abendrot"), ("Einstellungen", "settings", "graphit"), ("Steam", "steam", "nebel"), ("Terminal", "terminal", "ozean")] {
                let id = d.add_window(t, a, 760, 480, true, 0);
                d.set_content(id, lucent_ui::wallpaper::builtin(bg, 760, 480));
            }
            for (c, p) in [(56, true), (15, true), (15, false), (15, true), (15, false)] {
                d.key(c, p, 0);
            }
        }
        "tiling" => {
            // Tiling wie Hyprland mit durchgehender Leiste oben
            d.settings.set("bar.style", "full");
            d.settings.set("windows.tiling", "true");
            for (t, a, bg) in [("Dateien – Downloads", "files", "lagune"), ("Terminal", "terminal", "ozean"), ("Einstellungen", "settings", "graphit")] {
                let id = d.add_window(t, a, 760, 480, true, 0);
                d.set_content(id, lucent_ui::wallpaper::builtin(bg, 760, 480));
            }
        }
        "tiles" => {
            // Zwei angedockte Fenster, ein drittes auf Arbeitsfläche 2
            let other = d.add_window("Dateien", "files", 600, 400, true, 0);
            d.windows.iter_mut().for_each(|w| w.ws = 1);
            let _ = other;
            for (t, a, tile) in [("Einstellungen", "settings", desktop::Tile::Left), ("Terminal", "terminal", desktop::Tile::Right)] {
                let id = d.add_window(t, a, 600, 400, true, 0);
                d.set_tile(id, tile);
                let body = d.body_rect(d.windows.iter().find(|w| w.id == id).unwrap());
                let mut img = Image::new(body.w, body.h);
                img.canvas().clear(lucent_ui::Color::rgba(28, 28, 30, 0.0));
                d.set_content(id, img);
            }
        }
        _ => {}
    }
    if !["auf-", "wlan-", "zurueck-", "mission-", "hinein-", "lampe-", "weg-", "dock-", "neuig-", "register-", "aus-", "neustart-", "tippen-"].iter().any(|p| scene.starts_with(p)) {
        d.finish_animations();
    }
    let mut img = Image::new(w, h);
    let mut cv = img.canvas();
    // Suche: Zeilen gleiten erst herein, also schon vorher einmal zeichnen
    if ["search", "calc", "tippen-"].iter().any(|p| scene.starts_with(p)) {
        d.render(&mut cv, lucent_ui::Rect::new(0, 0, w, h), 9_300);
    }
    d.render(&mut cv, lucent_ui::Rect::new(0, 0, w, h), 10_000);
    std::fs::write(&out, lucent_ui::png::encode(&img)).expect("PNG schreiben");
    println!("{out} geschrieben ({w}x{h}, Szene {scene})");
}

fn run() -> Result<(), String> {
    lsys::ignore_signal(lsys::SIGCHLD); // beendete Apps sammelt der Kernel ein
    let start = Instant::now();
    let now_ms = || start.elapsed().as_millis() as u64;

    let _vt = vt::Vt::take();
    // Grafikkarte: kurz warten, falls der Treiber noch lädt.
    let mut drm = None;
    let mut last_err = String::new();
    let wanted = lucent_ui::settings::Settings::load().get("display.mode").to_string();
    for _ in 0..50 {
        match drm::Drm::open(&wanted) {
            Ok(d) => {
                drm = Some(d);
                break;
            }
            Err(e) => last_err = e,
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let mut drm = drm.ok_or(last_err)?;
    eprintln!("lucent-shell: {}x{} @ {} Hz", drm.width, drm.height, drm.refresh);
    write_display_info(&drm);

    let mut desk = Desktop::new(drm.width, drm.height, desktop::FONT_DIR);
    // Nach einem Update einmal zeigen, was neu ist
    if let Some(n) = pending_news() {
        eprintln!("lucent-shell: Neuigkeiten für Build {} gezeigt", n.build);
        desk.show_news(n);
    }
    // Neuer Bildschirmmodus: 15 Sekunden zum Bestätigen, sonst zurück
    if desk.settings.get("display.confirm") == "1" {
        desk.ask_mode_confirm(&drm.current, now_ms());
    }
    let mut quit = false;
    let mut input = input::Input::new();
    apply_input_prefs(&desk, &mut input);

    // Einstellungen beobachten
    let settings_path = lucent_ui::settings::Settings::path();
    let settings_dir = std::path::Path::new(&settings_path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let _ = std::fs::create_dir_all(&settings_dir);
    let notify = lsys::inotify_init().unwrap_or(-1);
    let _ = lsys::inotify_add_watch(notify, &settings_dir, lsys::IN_CLOSE_WRITE | lsys::IN_MOVED_TO);
    // Netzwerkzustand von lucent-net (/run/lucent/net)
    let _ = lsys::inotify_add_watch(notify, "/run/lucent", lsys::IN_CLOSE_WRITE | lsys::IN_MOVED_TO);

    // Neu installierte oder entfernte Apps (lucent-box schreibt zuletzt „.fertig“)
    let _ = lsys::inotify_add_watch(notify, apps::BOX_DIR, lsys::IN_CLOSE_WRITE);

    // Uhr: einmal pro Minute wecken
    let clock = lsys::timerfd_create().unwrap_or(-1);
    let secs = desk.refresh_status();
    lsys::timerfd_set(clock, secs * 1_000_000_000);

    apps::own_logs();
    lucent_ui::par::enable(3);
    let mut server = wl::Server::new(drm.width, drm.height, drm.refresh)?;
    // GPU-Puffer: Das Hilfsprogramm läuft im Arch-Container, dort sind die Grafiktreiber
    if desk.settings.bool("graphics.dmabuf") && std::path::Path::new("/bin/lucent-gpu").exists() && std::path::Path::new("/data/arch/usr/lib/libgbm.so.1").exists() {
        if let Some(card) = drm.card.clone() {
            server.start_gpu(vec!["/bin/lucent-box".into(), "run".into(), "lucent-gpu".into()], card);
            server.scan = true;
        }
    }
    // X11-Programme (Steam …) als eigene Fenster: Xwayland aus dem Arch-Container, bei Bedarf
    if std::path::Path::new("/data/arch/usr/bin/Xwayland").exists() {
        server.start_x(vec!["/bin/lucent-box".into(), "run".into(), "Xwayland".into()]);
    }
    // Gekoppelte Bluetooth-Geräte (Controller, Kopfhörer) sollen sich von selbst verbinden
    if std::path::Path::new("/data/arch/usr/bin/bluetoothctl").exists() {
        apps::launch("/bin/lucent-box bt bereit");
    }
    server.set_repeat(desk.settings.num("input.repeat_rate", 30.0) as i32, desk.settings.num("input.repeat_delay", 300.0) as i32);
    server.set_layout(lucent_ui::keymap::Layout::parse(desk.settings.get("input.keyboard")));
    let s = desk.s;
    server.set_scale(s, &mut desk);
    server.record = true;
    let mut system = system::System::start(desk.levels());
    // Mitteilungen: Datagramme an $XDG_RUNTIME_DIR/lucent-notify
    let notes_fd = notify_socket();
    // Einträge der Apps nach einem Systemupdate erneuern (Symbole, Fensterklassen)
    if std::path::Path::new("/data/arch/.lucent-box").exists() {
        apps::launch("/bin/lucent-box apps --neu");
    }
    let mut look = apps::look(&desk.settings);
    apps::tell_look(&look);
    // Mit Passwort beginnt die Sitzung gesperrt – der Sperrbildschirm ist zugleich die Anmeldung.
    // Ausnahme: Neustart nur für einen neuen Bildschirmmodus in dieser Sitzung (Marke in /run,
    // nach einem echten Neustart also nie) – sonst ließe sich „Behalten“ nicht rechtzeitig klicken.
    let switched = std::fs::remove_file(mode_marker()).is_ok();
    // Anmeldebildschirm beim Start – auch ohne Passwort (abschaltbar), mit Passwort immer
    if !switched {
        let has = init_request("haspass").as_deref() == Some("yes");
        if has || desk.settings.bool("session.login") {
            desk.lock(has, now_ms(), false);
        }
        desk.start_splash(now_ms());
    }
    let mut autostart = true;
    let mut on_screen = false;
    // Zeigerform: (Form, Stil, Größe) des gerade gezeigten Bildes
    let mut cursor_state = (u32::MAX, String::new(), 0.0f32);
    let mut frame = Image::new(drm.width, drm.height);
    let mut direct = false;
    // GPU-Puffer direkt auf dem Bildschirm; Ablehnungen der Karte
    let mut scanning = false;
    let mut scan_fails = 0;
    // Zuletzt gezeigtes Bild im direkten Vollbild und Zeigerbild, für die Bildschirmübertragung
    let mut shown: Option<std::rc::Rc<Image>> = None;
    let mut pointer = (Image::new(64, 64), 0, 0);
    let mut pointer_at = (0, 0);
    let mut events = Vec::new();
    drm.move_cursor(desk.pointer.0 as i32, desk.pointer.1 as i32);
    // Letzte Stelle von Tablets und USB-Zeigern, für die Bewegung bei Maussperre
    let mut abs_last = desk.pointer;

    // Bis dahin gelten Tastendrücke als Wecken aus dem Ruhemodus
    let mut wake_until = 0u64;
    // Dauer eines Bildes; wann die Apps zuletzt weiterzeichnen durften
    let frame_ms = (1000 / drm.refresh.max(30)) as u64;
    let mut last_done = 0u64;
    let mut watch = Watch::new(drm.refresh);
    let mut recorder = desktop::Recorder::default();
    loop {
        let now = now_ms();
        watch.turn();
        let animating = desk.animating(now);
        if let Some(s) = &system {
            s.listen(desk.listening());
        }
        // Angemeldet und der Schriftzug ist weg: gewählte Apps starten, einmal je Einschalten
        if autostart && desk.lock.is_none() && !desk.splash_open() && !desk.entering() {
            autostart = false;
            run_autostart(&desk);
        }
        // Zeigerform nachführen (Rand → Größenpfeile, Textfeld → Textcursor …)
        {
            let shape = desk.cursor_shape(server.pointer_shape);
            let style = desk.settings.get("cursor.style").to_string();
            let size = desk.settings.num("cursor.size", 1.0);
            if (shape, &style, size) != (cursor_state.0, &cursor_state.1, cursor_state.2) {
                let (img, hx, hy) = cursor::image(shape, &style, size, desk.pal.accent);
                pointer = (Image { w: 64, h: 64, px: img.clone() }, hx, hy);
                if drm.has_hw_cursor() {
                    drm.set_cursor_hot(&img, hx, hy);
                    drm.move_cursor(desk.pointer.0 as i32, desk.pointer.1 as i32);
                } else {
                    desk.use_software_cursor_hot(img, hx, hy);
                }
                cursor_state = (shape, style, size);
                server.cap_changed = true;
            }
        }

        let mut idle_frames = false;
        // Übertragung braucht die Bilder im Arbeitsspeicher
        recorder.check(&mut desk);
        desk.no_scan = server.sharing() || recorder.on();
        let waiting = server.waits_for_image(&mut desk, now);
        desk.shot_resume(now);
        if waiting {
            // Kurz das alte Bild stehen lassen
        } else if desk.has_damage() && !drm.flip_pending && drm.screen_on {
            let mut dmg = desk.take_damage();
            if let Some(u) = desk.direct_scan(now) {
                // Vollbild aus dem Grafikspeicher: gar keine Kopie
                match drm.scan(&u) {
                    Ok(()) if !std::mem::replace(&mut scanning, true) => eprintln!("lucent-shell: Vollbild aus dem Grafikspeicher ({:#x})", u.dma.modifier),
                    Ok(()) => {}
                    Err(e) => {
                        eprintln!("lucent-shell: GPU-Puffer nicht direkt anzeigbar: {e}");
                        u.dma.no_scan.set(true);
                        scan_fails += 1;
                        server.scan = scan_fails < 6;
                        desk.damage_all();
                    }
                }
                direct = true;
                shown = None;
            } else if let Some(img) = desk.direct(now) {
                // Vollbild: das Bild der App ohne Umweg in den Bildschirmpuffer
                drm.present(&img, lucent_ui::Rect::new(0, 0, drm.width, drm.height));
                if !direct {
                    eprintln!("lucent-shell: Vollbild direkt");
                }
                direct = true;
                scanning = false;
                shown = Some(img);
            } else {
                if std::mem::take(&mut direct) {
                    // `frame` ist veraltet: einmal alles neu zeichnen
                    dmg = lucent_ui::Rect::new(0, 0, drm.width, drm.height);
                }
                let mut cv = frame.canvas();
                let from = Instant::now();
                desk.render(&mut cv, dmg, now);
                drm.present(&frame, dmg);
                watch.frame(from.elapsed());
                scanning = false;
                shown = None;
            }
            server.cap_changed = true;
            server.frame_done();
            last_done = now;
        } else if !desk.has_damage() && server.has_pending_frames() && !drm.flip_pending {
            // Nichts Sichtbares geändert: Apps trotzdem weiterzeichnen lassen, aber höchstens im
            // Takt des Bildschirms
            if now >= last_done + frame_ms {
                server.frame_done();
                last_done = now;
            } else {
                idle_frames = true;
            }
        }

        watch.lap("Zeichnen");
        let at = (desk.pointer.0 as i32, desk.pointer.1 as i32);
        server.cap_changed |= std::mem::replace(&mut pointer_at, at) != at;
        recorder.changed |= server.cap_changed;
        let cur = drm.has_hw_cursor().then_some((&pointer.0, at.0 - pointer.1, at.1 - pointer.2));
        if recorder.due(now) {
            let film = desk.film(now);
            recorder.frame(film.as_deref().or(shown.as_deref()).unwrap_or(&frame), cur, now);
            watch.lap("Aufnahme");
        }
        let sharing = server.share_tick(&mut desk, now);
        if !sharing {
            server.cap_changed = false;
        } else if server.share_due(now) {
            server.share_frame(shown.as_deref().unwrap_or(&frame), cur, now);
        }

        // Fds: drm, input-hotplug, settings, clock, geräte…
        let dev_fds = input.fds();
        let mut fds = vec![
            lsys::PollFd::new(drm.fd),
            lsys::PollFd::new(input.notify_fd),
            lsys::PollFd::new(notify),
            lsys::PollFd::new(clock),
            lsys::PollFd::new(notes_fd),
            lsys::PollFd::new(system.as_ref().map(|s| s.fd()).unwrap_or(-1)),
        ];
        fds.extend(dev_fds.iter().map(|&fd| lsys::PollFd::new(fd)));
        let wl_start = fds.len();
        server.sync_x(&desk);
        fds.extend(server.poll_fds());
        // Mit laufender Animation, aber ohne Page-Flip-Ereignis: nach einem Bild weiterzeichnen.
        let mut timeout = if animating && !drm.flip_pending || idle_frames { frame_ms as i32 } else { -1 };
        if let Some(t) = desk.next_deadline() {
            let ms = t.saturating_sub(now_ms()).min(60_000) as i32;
            timeout = if timeout < 0 { ms } else { timeout.min(ms) };
        }
        if sharing {
            timeout = if desk.has_damage() && !drm.flip_pending { 0 } else if timeout < 0 { 250 } else { timeout.min(250) };
        }
        if let Some(ms) = recorder.wait(now_ms()) {
            timeout = if timeout < 0 { ms } else { timeout.min(ms) };
        }
        // Falls das Hilfsprogramm nicht antwortet, trotzdem weitermachen
        if waiting || server.gpu_busy() {
            let ms = if waiting { 20 } else { 250 };
            timeout = if timeout < 0 { ms } else { timeout.min(ms) };
        }
        if let Some(ms) = server.resize_tick() {
            timeout = if timeout < 0 { ms } else { timeout.min(ms) };
        }
        watch.lap("Übertragung");
        let ready = lsys::poll(&mut fds, timeout);
        watch.woke();
        if ready.is_err() {
            continue;
        }
        let now = now_ms();
        desk.tick(now);

        let mut minute = false;
        if fds[0].readable() && drm.handle_events() && !std::mem::replace(&mut on_screen, true) {
            desk.splash_visible(now);
        }
        if fds[1].readable() {
            input.device_hotplug();
        }
        if fds[2].readable() {
            let names = lsys::inotify_drain(notify);
            if names.iter().any(|n| n == "net") {
                desk.refresh_status();
            }
            if names.iter().any(|n| n == ".fertig") {
                desk.apps_changed();
            }
            if names.iter().any(|n| n == "wifi") {
                desk.wifi_changed();
            }
            if names.iter().any(|n| n == "settings.conf") {
                desk.reload_settings();
                if apps::look(&desk.settings) != look {
                    look = apps::look(&desk.settings);
                    apps::tell_look(&look);
                }
                // Anderer Bildschirmmodus gewählt: Desktop mit dem neuen Modus neu starten
                let m = desk.settings.get("display.mode").trim().to_string();
                let target = if m.is_empty() || m == "auto" { drm.preferred.clone() } else { m };
                if target != drm.current && drm.modes.contains(&target) {
                    eprintln!("lucent-shell: Bildschirmmodus {} → {target}, Neustart", drm.current);
                    if desk.lock.is_none() {
                        let _ = std::fs::write(mode_marker(), b"1");
                    }
                    return Ok(());
                }
                server.set_layout(lucent_ui::keymap::Layout::parse(desk.settings.get("input.keyboard")));
                let s = desk.s;
                server.set_scale(s, &mut desk);
                apply_input_prefs(&desk, &mut input);
                server.set_repeat(desk.settings.num("input.repeat_rate", 30.0) as i32, desk.settings.num("input.repeat_delay", 300.0) as i32);
            }
        }
        if fds[3].readable() {
            let mut b = [0u8; 8];
            let _ = lsys::read(clock, &mut b);
            minute = true;
            apps::trim_logs();
            let secs = desk.refresh_status();
            lsys::timerfd_set(clock, secs.max(1) * 1_000_000_000);
        }
        if fds[4].readable() {
            let mut buf = [0u8; 1024];
            while let Ok(m) = lsys::recvmsg(notes_fd, &mut buf) {
                for f in m.fds {
                    lsys::close(f);
                }
                if buf[..m.len].starts_with(b"!tray") {
                    desk.set_tray(read_tray());
                    continue;
                }
                if let Some(id) = buf[..m.len].strip_prefix(b"!kuerzel ") {
                    desk.capture_shortcut(std::str::from_utf8(id).unwrap_or(""));
                    continue;
                }
                if buf[..m.len].starts_with(b"!neuigkeiten") {
                    // Einstellungen → Über VitreOS → „Was ist neu?“
                    if let Some(n) = latest_news() {
                        desk.show_news(n);
                    }
                    continue;
                }
                if let Some((app, title, body)) = notify::parse(&buf[..m.len]) {
                    desk.notify(&app, &title, &body, now);
                }
            }
        }
        watch.lap("Dienste");
        server.dispatch(&fds[wl_start..], &mut desk, now);
        watch.lap("Apps");
        for (fd, image) in std::mem::take(&mut server.captures) {
            match &system {
                Some(s) => s.capture(fd, image),
                None => lsys::close(fd),
            }
        }
        if fds[5].readable() {
            if let Some(v) = system.as_mut().and_then(|s| s.drain(&mut desk, now)) {
                if !drm.set_gamma(v) {
                    desk.control_brightness_off();
                }
            }
        }
        for pfd in &fds[6..wl_start] {
            if pfd.readable() || pfd.hangup() {
                input.read(pfd.fd, now, &mut events);
            }
        }

        let mut moved = false;
        if let Some((x, y)) = server.take_warp() {
            // Spiel gibt die Maus frei: Zeiger dorthin, wo es ihn haben will
            moved = true;
            desk.pointer_motion(x, y);
            drm.move_cursor(desk.pointer.0 as i32, desk.pointer.1 as i32);
        }
        if !events.is_empty() && desk.activity(now) {
            drm.set_screen(true);
            drm.move_cursor(desk.pointer.0 as i32, desk.pointer.1 as i32);
        }
        for ev in events.drain(..) {
            match ev {
                input::Event::Motion(dx, dy, rx, ry) => {
                    if !move_pointer(&mut desk, &mut server, (dx, dy), (rx, ry)) {
                        continue;
                    }
                    moved = true;
                    drm.move_cursor(desk.pointer.0 as i32, desk.pointer.1 as i32);
                }
                input::Event::Absolute(nx, ny) => {
                    let to = (nx * desk.w as f32, ny * desk.h as f32);
                    let (px, py) = std::mem::replace(&mut abs_last, to);
                    let d = (to.0 - px, to.1 - py);
                    server.moved_by(d.0, d.1, d.0, d.1);
                    server.sync_hold(&desk);
                    if server.locked_motion() {
                        continue;
                    }
                    moved = true;
                    let (x, y) = server.confine(&desk, to.0, to.1);
                    desk.pointer_motion(x, y);
                    drm.move_cursor(desk.pointer.0 as i32, desk.pointer.1 as i32);
                }
                input::Event::Button(code, pressed) => {
                    // Linkshänder: linke und rechte Taste tauschen
                    let code = match (code, desk.settings.bool("input.left_handed")) {
                        (0x110, true) => 0x111,
                        (0x111, true) => 0x110,
                        (c, _) => c,
                    };
                    desk.button(code, pressed, now)
                }
                input::Event::Scroll(dx, dy) => desk.scroll(dx, dy),
                input::Event::Key(_, true) if now < wake_until => {}
                input::Event::Key(code, pressed) => {
                    // Notausgang: Strg+Alt+Rücktaste beendet die Shell (init startet sie neu).
                    if pressed && code == 14 && desk.mods.ctrl && desk.mods.alt {
                        return Ok(());
                    }
                    desk.key(code, pressed, now);
                }
            }
        }

        watch.lap("Eingabe");
        let over_window = handle_actions(&mut desk, &mut server, now, &mut |desk, a| match a {
            Action::Launch(exec) => apps::launch(&exec),
            Action::Shot => desk.shot_begin(now_ms()),
            Action::ShotSave => {
                if let (Some(s), Some((img, name))) = (&system, desk.shot_result()) {
                    s.save_shot(img, name);
                }
            }
            Action::Record => {
                if let Some(s) = &system {
                    recorder.toggle(desk, now_ms(), s.recorded());
                }
            }
            Action::ControlOpened => {
                if let Some(s) = &system {
                    s.refresh(desk);
                }
            }
            Action::Tray(key) => tray_click(&key),
            Action::TrayQuit(key) => tray_click(&format!("!ende {key}")),
            Action::Bt(cmd) => {
                if let Some(s) = &system {
                    s.bt(&cmd);
                }
            }
            Action::Output(id) => {
                if let Some(s) = &system {
                    s.outputs(Some(id));
                }
            }
            Action::Media(what) => {
                if let Some(s) = &system {
                    s.media(what);
                }
            }
            Action::Brightness(v, done) => {
                if let Some(v) = system.as_ref().and_then(|s| s.brightness(v)) {
                    drm.set_gamma(v);
                }
                if done {
                    desk.settings.set("display.brightness", &v.to_string());
                    let _ = desk.settings.save();
                }
            }
            // Erst drei Sekunden Bedenkzeit, dann `PowerNow`
            Action::PowerOff => desk.ask_power(desktop::Power::Off, now_ms()),
            Action::Reboot => desk.ask_power(desktop::Power::Reboot, now_ms()),
            Action::Bios => desk.ask_power(desktop::Power::Bios, now_ms()),
            Action::PowerNow(desktop::Power::Off) => init_command("poweroff"),
            Action::PowerNow(desktop::Power::Reboot) => init_command("reboot"),
            Action::PowerNow(desktop::Power::Bios) => {
                if init_request("bios").as_deref() != Some("ok") {
                    desk.notify("system", "Neustart ins BIOS", "Das BIOS hat es nicht angenommen. Beim Einschalten Entf oder F2 drücken.", now_ms());
                }
            }
            Action::Sleep => {
                if desk.lock.is_none() && init_request("haspass").as_deref() == Some("yes") {
                    desk.lock(true, now_ms(), false);
                }
                desk.sleep_soon(now_ms());
            }
            Action::Lock => {
                let has = init_request("haspass").as_deref() == Some("yes");
                desk.lock(has, now_ms(), true);
            }
            Action::Unlock(mut pw) => {
                let answer = init_request(&format!("auth\n{pw}")).unwrap_or_default();
                lock::clear(&mut pw);
                desk.unlock_result(&answer, now_ms());
            }
            Action::NewsSeen(build) => {
                let p = news_seen_path();
                if let Some(d) = std::path::Path::new(&p).parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                // Gesehene Punkte merken: beim nächsten Update nur noch das Neue zeigen
                let text = std::fs::read_to_string("/usr/share/lucent/neuigkeiten.txt").unwrap_or_default();
                let mut out = format!("{build}\n");
                for (_, items) in desktop::News::sections(&text) {
                    for i in items {
                        out.push_str(&i);
                        out.push('\n');
                    }
                }
                let _ = std::fs::write(&p, out);
            }
            Action::ModeKeep => {
                desk.settings.set("display.confirm", "0");
                let _ = desk.settings.save();
            }
            Action::ModeRevert => {
                let prev = desk.settings.get("display.mode_prev").to_string();
                desk.settings.set("display.mode", if prev.is_empty() { "auto" } else { &prev });
                desk.settings.set("display.confirm", "0");
                let _ = desk.settings.save();
                quit = true;
            }
            _ => {}
        });
        if quit {
            // lucent-init startet den Desktop mit dem vorherigen Modus neu
            return Ok(());
        }
        // Ein Video oder eine Aufnahme läuft: nicht abdunkeln, nicht ausschalten, nicht schlafen
        if desk.idle_due(now_ms()) && (recorder.on() || server.awake(&desk)) {
            desk.activity(now_ms());
        }
        // Ruhezustand: nach der eingestellten Zeit Bildschirm aus und (mit Passwort) sperren
        if desk.idle_tick(now_ms()) {
            if desk.lock.is_none() && init_request("haspass").as_deref() == Some("yes") {
                desk.lock(true, now_ms(), false);
            }
            drm.set_screen(false);
        }
        if desk.sleep_due(now_ms()) {
            recorder.stop();
            drm.set_screen(false);
            // Die Antwort kommt erst nach dem Aufwachen (die Uhr der Frist steht solange)
            let answer = lsys::request("/run/lucent/init.sock", b"ruhe", 90_000).map(|b| String::from_utf8_lossy(&b).into_owned());
            watch.woke();
            // Die Taste zum Wecken soll nicht im Passwortfeld landen
            wake_until = now_ms() + 700;
            desk.activity(now_ms());
            desk.damage_all();
            drm.set_screen(true);
            drm.move_cursor(desk.pointer.0 as i32, desk.pointer.1 as i32);
            if let Some(who) = answer.as_ref().ok().and_then(|a| a.strip_prefix("geweckt ")) {
                desk.notify("system", "PC wurde sofort wieder geweckt", &format!("Von: {who}"), now_ms());
            } else if let Some(why) = answer.as_ref().ok().and_then(|a| a.strip_prefix("ok nur-netzschalter ")) {
                desk.notify("system", "Nur der Netzschalter konnte wecken", &format!("Tastatur als Wecker abgeschaltet: {why}"), now_ms());
            } else if answer.as_deref() != Ok("ok") {
                desk.notify("system", "Ruhemodus nicht möglich", "Ein Gerät oder Programm hat das Einschlafen verhindert", now_ms());
            }
        }
        if moved && !over_window {
            server.pointer_leave_all();
        }
        if tidy::tick(server.any_windows(), minute) {
            server.slim();
            desk.slim();
        }
        server.sync_hold(&desk);
        server.flush_all();
        watch.lap("Aufträge");
    }
}

/// Für die Fehlersuche: schreibt mit, wenn die Oberfläche hängt oder Bilder zu spät kommen,
/// und woran es lag
struct Watch {
    woke: Instant,
    last: Instant,
    /// Längster Abschnitt seit dem Aufwachen
    worst: (&'static str, Duration),
    /// Zeit je Bild; Bilder, zu späte und das langsamste seit der letzten Meldung
    budget: Duration,
    frames: (u32, u32, Duration),
    told: Instant,
}

impl Watch {
    fn new(refresh: u32) -> Watch {
        let now = Instant::now();
        Watch { woke: now, last: now, worst: ("", Duration::ZERO), budget: Duration::from_secs(1) / refresh.max(30), frames: (0, 0, Duration::ZERO), told: now }
    }

    fn woke(&mut self) {
        self.woke = Instant::now();
        self.last = self.woke;
        self.worst = ("", Duration::ZERO);
    }

    fn lap(&mut self, what: &'static str) {
        let now = Instant::now();
        let took = now - std::mem::replace(&mut self.last, now);
        if took > self.worst.1 {
            self.worst = (what, took);
        }
    }

    fn turn(&mut self) {
        let hung = self.woke.elapsed();
        if hung > Duration::from_millis(100) {
            eprintln!("lucent-shell: hing {} ms, davon {} ms {}", hung.as_millis(), self.worst.1.as_millis(), self.worst.0);
        }
    }

    fn frame(&mut self, took: Duration) {
        self.frames.0 += 1;
        self.frames.2 = self.frames.2.max(took);
        self.frames.1 += (took > self.budget) as u32;
        // Höchstens jede halbe Minute eine Zeile, und nur, wenn etwas zu spät kam
        if self.told.elapsed() > Duration::from_secs(30) {
            if self.frames.1 > 0 {
                eprintln!("lucent-shell: {} von {} Bildern zu spät, das langsamste brauchte {:.1} ms", self.frames.1, self.frames.0, self.frames.2.as_secs_f32() * 1000.0);
            }
            self.frames = (0, 0, Duration::ZERO);
            self.told = Instant::now();
        }
    }
}

/// Aufträge des Desktops an den Wayland-Server weitergeben; Systemaktionen (Starten,
/// Ausschalten, Sperren) erledigt `sys`. Gibt zurück, ob der Zeiger über einem Fenster ist.
/// (Frist, Fenster, Prozesse) – siehe Action::QuitApp
static QUIT_LATER: std::sync::Mutex<Vec<(u64, Vec<u32>, Vec<i32>)>> = std::sync::Mutex::new(Vec::new());

/// Normal geschlossene Fenster (X-Knopf, Super+Q): (Frist, Prozess, Startzeit, Client).
/// Läuft der Prozess nach der Frist noch und hat keine Fenster mehr offen, wird er beendet –
/// Apps, die ihr Fenster schließen, aber im Hintergrund weiterlaufen, bleiben sonst zurück.
static CLOSE_LATER: std::sync::Mutex<Vec<(u64, i32, u64, u32)>> = std::sync::Mutex::new(Vec::new());

/// Startzeit eines Prozesses aus /proc/<pid>/stat (Feld 22), um ihn eindeutig zu erkennen.
fn proc_start(pid: i32) -> Option<u64> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let b = s.rfind(')')?;
    s.get(b + 2..)?.split_whitespace().nth(19)?.parse().ok()
}

fn handle_actions(desk: &mut Desktop, server: &mut wl::Server, now: u64, sys: &mut dyn FnMut(&mut Desktop, Action)) -> bool {
    let mut over_window = false;
    // Beim Ziehen entstehen viele Größenänderungen: nur die letzte je Fenster senden.
    let mut acts = std::mem::take(&mut desk.actions);
    let mut seen = Vec::new();
    for i in (0..acts.len()).rev() {
        if let Action::Configure(id, ..) = acts[i] {
            if seen.contains(&id) {
                acts.remove(i);
            } else {
                seen.push(id);
            }
        }
    }
    // Beendete Apps, die nach 3 s noch Fenster haben: Prozess beenden
    if let Ok(mut q) = QUIT_LATER.lock() {
        q.retain(|(due, ids, pids)| {
            if now < *due {
                return true;
            }
            if ids.iter().any(|&id| server.window_pid(id).is_some()) {
                for &p in pids {
                    eprintln!("lucent-shell: App reagiert nicht, beende Prozess {p}");
                    let _ = lsys::kill(p, 15);
                }
            }
            false
        });
    }
    // Normal geschlossene Apps, die nach 3 s weiterlaufen, ohne ein Fenster zu haben: beenden.
    if let Ok(mut q) = CLOSE_LATER.lock() {
        q.retain(|(due, pid, start, cid)| {
            if now < *due {
                return true;
            }
            // Prozess lebt noch, ist derselbe, und der Client hat kein Fenster mehr offen
            if proc_start(*pid) == Some(*start) && !server.client_has_windows(*cid) {
                eprintln!("lucent-shell: App lief nach dem Schließen weiter, beende Prozess {pid}");
                let _ = lsys::kill(*pid, 15);
            }
            false
        });
    }
    for a in acts {
        match a {
            Action::QuitApp(ids) => {
                let pids: Vec<i32> = ids.iter().filter_map(|&id| server.window_pid(id)).collect();
                if let Ok(mut q) = QUIT_LATER.lock() {
                    q.push((now + 3000, ids, pids));
                }
            }
            Action::Close(id) => {
                // Prozess merken: Schließt die App nur ihr Fenster, läuft aber weiter, wird sie beendet.
                if let (Some(pid), Some(cid)) = (server.toplevel_pid(id), server.window_client(id)) {
                    if let Some(start) = proc_start(pid) {
                        if let Ok(mut q) = CLOSE_LATER.lock() {
                            q.push((now + 3000, pid, start, cid));
                        }
                    }
                }
                if !server.close(id) {
                    desk.remove_window(id, now);
                }
            }
            Action::KeyToClient(id, code, pressed) => server.key(id, code, pressed),
            Action::ModKey(code, pressed) => server.mod_key(code, pressed),
            Action::NetCommand(cmd) => net_command(&cmd),
            Action::PointerToClient(id, x, y) => {
                over_window = true;
                server.motion(id, x, y)
            }
            Action::ButtonToClient(id, b, pressed) => server.button(id, b, pressed),
            Action::ScrollToClient(id, dx, dy) => server.scroll(id, dx, dy),
            Action::Focus(id) => server.set_keyboard_focus(id),
            Action::Configure(id, w, h, tile) => server.configure(id, w, h, tile),
            Action::DismissPopups => server.dismiss_popups(),
            Action::Share(yes) => server.share_answer(yes, desk, now),
            Action::Clip(data, image, pick) => server.set_clip(data, image, pick),
            other => sys(desk, other),
        }
    }
    over_window
}

/// Maus bewegen. Hält ein Spiel den Zeiger fest, bekommt es nur die Bewegung (false: er steht still).
fn move_pointer(desk: &mut Desktop, server: &mut wl::Server, d: (f32, f32), raw: (f32, f32)) -> bool {
    server.moved_by(d.0, d.1, raw.0, raw.1);
    // Vorher prüfen: Eine Taste im selben Schwung kann gerade ein Menü geöffnet haben
    server.sync_hold(desk);
    if server.locked_motion() {
        return false;
    }
    let (x, y) = desk.pointer;
    let (x, y) = server.confine(desk, x + d.0, y + d.1);
    desk.pointer_motion(x, y);
    true
}

/// Kopfloser Betrieb für Tests: Wayland-Server ohne Grafikkarte und Eingabegeräte.
/// Befehle kommen zeilenweise über stdin:
///   shot NAME | move X Y | rel DX DY | pos | click X Y | press | release | key CODE | down CODE | up CODE | quit
fn headless(args: &[String]) -> Result<(), String> {
    let (w, h) = args
        .first()
        .and_then(|s| s.split_once('x'))
        .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
        .unwrap_or((1280, 800));
    let outdir = args.get(1).cloned().unwrap_or_else(|| ".".into());
    let fonts = args.get(2).cloned().unwrap_or_else(|| desktop::FONT_DIR.into());
    let start = Instant::now();
    let now_ms = || start.elapsed().as_millis() as u64;
    let mut desk = Desktop::new(w, h, &fonts);
    let mut server = wl::Server::new(w, h, 60)?;
    // Test: LUCENT_GPU="Hilfsprogramm" bietet GPU-Puffer an (Karte aus LUCENT_KARTE, sonst card0);
    // LUCENT_DIREKT tut im Vollbild so, als zeigte ein Bildschirm sie mit 165 Hz direkt an
    let sim = std::env::var_os("LUCENT_DIREKT").is_some();
    if let Ok(x) = std::env::var("LUCENT_GPU") {
        let mut card = drm::probe_card(&std::env::var("LUCENT_KARTE").unwrap_or_else(|_| "/dev/dri/card0".into())).ok_or("keine Karte für GPU-Puffer")?;
        // LUCENT_KACHELN=200000000082405,0 bietet nur diese Kachelarten an
        if let Ok(k) = std::env::var("LUCENT_KACHELN") {
            card.modifiers.retain(|m| k.split(',').any(|x| u64::from_str_radix(x, 16) == Ok(*m)));
        }
        server.start_gpu(x.split_whitespace().map(String::from).collect(), card);
        server.scan = sim;
    }
    if !sim {
        desk.use_software_cursor(drm::cursor_image(1.0));
    }
    let tick = if sim { 6 } else { 16 };
    let mut screen: Option<std::rc::Rc<gpu::Use>> = None;
    let mut counts = (0u32, 0u32);
    // Nimmt die echte Karte die Puffer an? Anmelden geht auch ohne eigenen Bildschirm.
    let mut tried: Vec<u64> = Vec::new();
    // Test: LUCENT_XWAYLAND=Xwayland bietet X11 an
    if let Ok(x) = std::env::var("LUCENT_XWAYLAND") {
        server.start_x(x.split_whitespace().map(String::from).collect());
    }
    server.set_layout(lucent_ui::keymap::Layout::parse(desk.settings.get("input.keyboard")));
    let s = desk.s;
    server.set_scale(s, &mut desk);
    server.record = true;
    let mut system = system::System::start(desk.levels());
    let mut recorder = desktop::Recorder::default();
    eprintln!("lucent-shell: kopflos {w}x{h}, Wayland-Socket bereit");
    let mut frame = Image::new(w, h);
    let mut stdin_buf = String::new();
    let mut last_frame = 0u64;
    loop {
        let now = now_ms();
        let animating = desk.animating(now);
        if let Some(s) = &system {
            s.listen(desk.listening());
        }
        recorder.check(&mut desk);
        desk.no_scan = server.sharing() || recorder.on();
        let waiting = server.waits_for_image(&mut desk, now);
        desk.shot_resume(now);
        if waiting || sim && now < last_frame + tick {
            // Bild fehlt noch, oder der gedachte Bildschirm ist noch nicht so weit
        } else if desk.has_damage() {
            let dmg = desk.take_damage();
            if let Some(u) = desk.direct_scan(now) {
                if !tried.contains(&u.dma.serial) {
                    tried.push(u.dma.serial);
                    let r = drm::probe_fb(&std::env::var("LUCENT_KARTE").unwrap_or_else(|_| "/dev/dri/card0".into()), &u.dma);
                    eprintln!("lucent-shell: Puffer {} ({:#x}) bei der Karte anmelden: {r:?}", u.dma.serial, u.dma.modifier);
                }
                screen = Some(u); // gibt den vorigen Puffer frei
                counts.0 += 1;
            } else {
                screen = None;
                counts.1 += 1;
                if sim && desk.direct(now).is_some() {
                    frame.px.copy_from_slice(&desk.direct(now).unwrap().px);
                } else {
                    let all = lucent_ui::Rect::new(0, 0, w, h);
                    desk.render(&mut frame.canvas(), if sim { all } else { dmg }, now);
                }
            }
            server.cap_changed = true;
            server.frame_done();
            last_frame = now;
        } else if server.has_pending_frames() && now >= last_frame + tick {
            server.frame_done();
            last_frame = now;
        }
        recorder.changed |= server.cap_changed;
        if recorder.due(now) {
            let film = desk.film(now);
            recorder.frame(film.as_deref().unwrap_or(&frame), None, now);
        }
        if !server.share_tick(&mut desk, now) {
            server.cap_changed = false;
        } else if server.share_due(now) {
            let (px, hx, hy) = cursor::image(desk.cursor_shape(server.pointer_shape), "", 1.0, desk.pal.accent);
            let (x, y) = (desk.pointer.0 as i32 - hx, desk.pointer.1 as i32 - hy);
            server.share_frame(&frame, Some((&Image { w: 64, h: 64, px }, x, y)), now);
        }
        if let Some(sys) = &mut system {
            for (fd, image) in std::mem::take(&mut server.captures) {
                sys.capture(fd, image);
            }
            sys.drain(&mut desk, now);
        }
        let mut fds = vec![lsys::PollFd::new(0)];
        server.sync_x(&desk);
        server.resize_tick();
        fds.extend(server.poll_fds());
        let timeout = if sim && (desk.has_damage() || server.has_pending_frames()) { 1 } else if animating || waiting || desk.has_damage() || server.has_pending_frames() { 16 } else { 200 };
        let timeout = recorder.wait(now).map_or(timeout, |ms| timeout.min(ms));
        if lsys::poll(&mut fds, timeout).is_err() {
            continue;
        }
        let now = now_ms();
        let mut moved = false;
        if fds[0].readable() || fds[0].hangup() {
            let mut b = [0u8; 1024];
            match lsys::read(0, &mut b) {
                Ok(0) | Err(_) if fds[0].hangup() => return Ok(()),
                Ok(n) => stdin_buf.push_str(&String::from_utf8_lossy(&b[..n])),
                Err(_) => {}
            }
            while let Some(nl) = stdin_buf.find('\n') {
                let line: String = stdin_buf.drain(..=nl).collect();
                let p: Vec<&str> = line.split_whitespace().collect();
                let num = |i: usize| p.get(i).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
                match p.first().copied() {
                    Some("shot") => {
                        desk.finish_animations();
                        desk.damage_all();
                        let dmg = desk.take_damage();
                        desk.render(&mut frame.canvas(), dmg, now_ms());
                        let path = format!("{outdir}/{}.png", p.get(1).unwrap_or(&"shot"));
                        let _ = std::fs::write(&path, lucent_ui::png::encode(&frame));
                        eprintln!("lucent-shell: {path} geschrieben ({} Fenster)", desk.windows.iter().filter(|w| !w.closing).count());
                    }
                    Some("scale") => {
                        if let Some(v) = p.get(1).and_then(|v| v.parse::<f32>().ok()) {
                            desk.set_scale(v);
                            server.set_scale(v, &mut desk);
                        }
                    }
                    Some("move") => {
                        moved = true;
                        desk.pointer_motion(num(1), num(2));
                    }
                    // Wie eine echte Maus: relative Bewegung
                    Some("rel") => moved |= move_pointer(&mut desk, &mut server, (num(1), num(2)), (num(1), num(2))),
                    Some("bilder") => eprintln!("lucent-shell: Bilder direkt {}, gezeichnet {}, GPU-Puffer auf dem Schirm: {}", counts.0, counts.1, screen.is_some()),
                    Some("wach") => eprintln!("lucent-shell: Bildschirm wach halten: {}", server.awake(&desk)),
                    Some("pos") => eprintln!("lucent-shell: Zeiger {} {}, Form {}", desk.pointer.0, desk.pointer.1, desk.cursor_shape(server.pointer_shape)),
                    Some("click") => {
                        moved = true;
                        desk.pointer_motion(num(1), num(2));
                        desk.button(0x110, true, now);
                        desk.button(0x110, false, now);
                    }
                    // Linke Maustaste halten und loslassen (zum Ziehen)
                    Some(p @ ("press" | "release")) => {
                        moved = true;
                        desk.button(0x110, p == "press", now);
                    }
                    Some("key") => {
                        let c = num(1) as u16;
                        desk.key(c, true, now);
                        desk.key(c, false, now);
                    }
                    Some("down") => {
                        desk.key(num(1) as u16, true, now);
                    }
                    Some("up") => {
                        desk.key(num(1) as u16, false, now);
                    }
                    Some("medien") => {
                        if let Some(s) = &system {
                            s.media(p.get(1).unwrap_or(&"PlayPause"));
                        }
                    }
                    Some("quit") => return Ok(()),
                    _ => {}
                }
            }
        }
        server.dispatch(&fds[1..], &mut desk, now);
        if let Some((x, y)) = server.take_warp() {
            moved = true;
            desk.pointer_motion(x, y);
        }
        let over = handle_actions(&mut desk, &mut server, now, &mut |desk, a| match a {
            Action::Launch(exec) => apps::launch(&exec),
            Action::Shot => desk.shot_begin(now),
            Action::ShotSave => {
                if let (Some(s), Some((img, name))) = (&system, desk.shot_result()) {
                    s.save_shot(img, name);
                }
            }
            Action::Record => {
                if let Some(s) = &system {
                    recorder.toggle(desk, now, s.recorded());
                }
            }
            _ => {}
        });
        if moved && !over {
            server.pointer_leave_all();
        }
        server.sync_hold(&desk);
        server.flush_all();
    }
}

/// Befehl an init schicken (Herunterfahren, Neustart).
fn notify_socket() -> i32 {
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".into());
    let path = format!("{dir}/lucent-notify");
    let _ = std::fs::remove_file(&path);
    let Ok(fd) = lsys::socket(lsys::AF_UNIX, lsys::SOCK_DGRAM | lsys::SOCK_NONBLOCK | lsys::SOCK_CLOEXEC, 0) else { return -1 };
    if lsys::bind_unix(fd, &path).is_err() {
        lsys::close(fd);
        return -1;
    }
    fd
}

/// Anfrage an lucent-init mit Antwort (Passwortprüfung). None, wenn init nicht antwortet.
fn init_request(cmd: &str) -> Option<String> {
    lsys::request("/run/lucent/init.sock", cmd.as_bytes(), 3000).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn net_command(cmd: &str) {
    if let Ok(fd) = lsys::socket(lsys::AF_UNIX, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC, 0) {
        let _ = lsys::setsockopt_int(fd, lsys::SOL_SOCKET, lsys::SO_PASSCRED, 1);
        let _ = lsys::sendto_unix(fd, cmd.as_bytes(), "/run/lucent/net.sock");
        lsys::close(fd);
    }
}

/// Marke „Desktop startet nur für einen Moduswechsel neu“ (tmpfs, verschwindet beim Neustart)
fn mode_marker() -> String {
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".into());
    format!("{dir}/lucent-mode-switch")
}

/// Modi des Bildschirms für die Einstellungen ($XDG_RUNTIME_DIR/lucent-display)
fn write_display_info(drm: &drm::Drm) {
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".into());
    let mut t = format!("current={}\npreferred={}\n", drm.current, drm.preferred);
    for m in &drm.modes {
        t.push_str(&format!("mode={m}\n"));
    }
    let tmp = format!("{dir}/lucent-display.tmp");
    if std::fs::write(&tmp, t).is_ok() {
        let _ = std::fs::rename(&tmp, format!("{dir}/lucent-display"));
    }
}

fn apply_input_prefs(desk: &Desktop, input: &mut input::Input) {
    input.natural_scroll = desk.settings.bool("input.natural_scroll");
    input.speed = 1.0 + desk.settings.num("input.pointer_speed", 0.0).clamp(-0.9, 2.0);
    let accel = desk.settings.get("input.accel") != "false";
    input::set_prefs(accel, desk.settings.num("input.scroll_speed", 1.0));
}

fn init_command(cmd: &str) {
    if let Ok(fd) = lsys::socket(lsys::AF_UNIX, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC, 0) {
        let _ = lsys::setsockopt_int(fd, lsys::SOL_SOCKET, lsys::SO_PASSCRED, 1);
        let _ = lsys::sendto_unix(fd, cmd.as_bytes(), "/run/lucent/init.sock");
        lsys::close(fd);
    }
}

fn news_seen_path() -> String {
    let base = std::env::var("XDG_CONFIG_HOME").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| format!("{}/.config", std::env::var("HOME").unwrap_or_else(|_| "/home/lucent".into())));
    format!("{base}/lucent/neuigkeiten-gesehen")
}

fn tray_dir() -> String {
    format!("{}/lucent-tray", std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".into()))
}

/// Apps im Infobereich, wie sie der Dateidienst gesammelt hat
fn read_tray() -> Vec<desktop::TrayApp> {
    let dir = tray_dir();
    let text = std::fs::read_to_string(format!("{dir}/liste")).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let mut p = l.split('\t');
            let key = p.next().filter(|k| k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))?.to_string();
            let image = std::fs::read(format!("{dir}/{key}.png")).ok().and_then(|d| lucent_ui::png::decode(&d));
            Some(desktop::TrayApp { key, id: p.next()?.into(), name: p.next()?.into(), image })
        })
        .take(12)
        .collect()
}

fn tray_click(key: &str) {
    if let Ok(s) = std::os::unix::net::UnixDatagram::unbound() {
        let _ = s.send_to(key.as_bytes(), format!("{}/klick", tray_dir()));
    }
}

/// Apps aus „session.autostart“ nacheinander starten. Die Marke liegt in /run: Startet nur der
/// Desktop neu (anderer Bildschirmmodus), laufen sie ja noch.
fn run_autostart(desk: &Desktop) {
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".into());
    let mark = format!("{dir}/lucent-autostart");
    if std::path::Path::new(&mark).exists() {
        return;
    }
    let _ = std::fs::write(&mark, "1\n");
    let list: Vec<String> = desk.settings.get("session.autostart").split(',').filter_map(|id| desk.apps.iter().find(|a| a.id == id.trim()).map(|a| a.exec.clone())).collect();
    if list.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for exec in list {
            eprintln!("lucent-shell: Autostart {exec}");
            apps::launch(&exec);
            std::thread::sleep(std::time::Duration::from_millis(600));
        }
    });
}

/// Die Neuigkeiten der laufenden Fassung noch einmal (aus den Einstellungen)
fn latest_news() -> Option<desktop::News> {
    let os = std::fs::read_to_string("/etc/os-release").ok()?;
    let field = |k: &str| os.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.trim_matches('"').to_string()).unwrap_or_default();
    let text = std::fs::read_to_string("/usr/share/lucent/neuigkeiten.txt").ok()?;
    let n = desktop::News::parse(&field("BUILD_ID="), &field("VERSION="), &text)?;
    Some(desktop::News { again: true, ..n })
}

/// Neuigkeiten, wenn dieser Build noch nicht bestätigt wurde
fn pending_news() -> Option<desktop::News> {
    let os = std::fs::read_to_string("/etc/os-release").ok()?;
    let field = |k: &str| os.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.trim_matches('"').to_string());
    let build = field("BUILD_ID=")?;
    let version = field("VERSION=").unwrap_or_default();
    let seen = std::fs::read_to_string(news_seen_path()).unwrap_or_default();
    let mut lines = seen.lines();
    if lines.next().map(str::trim) == Some(build.as_str()) {
        return None;
    }
    let seen_items: Vec<String> = lines.map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
    let text = std::fs::read_to_string("/usr/share/lucent/neuigkeiten.txt").ok()?;
    if seen_items.is_empty() {
        // Noch nichts gemerkt (älterer Stand): wie bisher den neuesten Abschnitt
        return desktop::News::parse(&build, &version, &text);
    }
    desktop::News::parse_unseen(&build, &version, &text, &seen_items)
}

/// `lucent-shell --bench 2560x1440 [schriftordner] [glas]`: Fenster ziehen und je Bild messen
fn bench(args: &[String]) {
    lucent_ui::par::enable(3);
    let (w, h) = args
        .first()
        .and_then(|s| s.split_once('x'))
        .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
        .unwrap_or((2560, 1440));
    let fonts = args.get(1).map(|s| s.as_str()).unwrap_or(desktop::FONT_DIR);
    let mut d = Desktop::new(w, h, fonts);
    // Wie die eigenen Apps: Inhalt durchsichtig, darauf Schrift und halb deckende Flächen
    let glas = args.get(2).map(|s| s.as_str()) == Some("glas");
    if glas {
        d.settings.set("glass.windows", "true");
    }
    let page = |w: i32, h: i32| {
        let mut img = Image::new(w, h);
        if !glas {
            img.canvas().clear(lucent_ui::Color::rgb(40, 40, 44));
            return img;
        }
        for y in (20..h - 20).step_by(40) {
            img.canvas().fill_rect(lucent_ui::Rect::new(12, y, w - 24, 30), lucent_ui::Color::WHITE.with_alpha(0.06));
            for x in (20..w / 2).step_by(9) {
                img.canvas().fill_rect(lucent_ui::Rect::new(x, y + 9, 5, 12), lucent_ui::Color::WHITE.with_alpha(0.9));
            }
        }
        img
    };
    for (t, a, ww, hh) in [("Einstellungen", "settings", 900, 640), ("Dolphin", "org.kde.dolphin", 1100, 720)] {
        let id = d.add_window(t, a, ww, hh, true, 0);
        let body = d.body_rect(d.windows.iter().find(|w| w.id == id).unwrap());
        d.set_content(id, page(body.w, body.h));
    }
    d.finish_animations();
    let mut frame = Image::new(w, h);
    {
        let mut cv = frame.canvas();
        d.render(&mut cv, lucent_ui::Rect::new(0, 0, w, h), 10_000);
    }
    let _ = d.take_damage();
    let f = d.windows.last().unwrap().frame;
    let (mut x, mut y) = ((f.x + f.w / 2) as f32, (f.y + 15) as f32);
    let mut now = 20_000u64;
    d.pointer_motion(x, y);
    d.button(0x110, true, now);
    let mut times = Vec::new();
    let mut areas = Vec::new();
    let n: usize = std::env::var("BENCH_N").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    for i in 0..n {
        now += 6;
        let step = if (i / 60) % 2 == 0 { 7.0 } else { -7.0 };
        x += step;
        y += step * 0.4;
        d.pointer_motion(x, y);
        let _ = d.animating(now);
        let t0 = std::time::Instant::now();
        let dmg = d.take_damage();
        let mut cv = frame.canvas();
        d.render(&mut cv, dmg, now);
        times.push(t0.elapsed().as_secs_f64() * 1000.0);
        areas.push(dmg.w as f64 * dmg.h as f64 / (w as f64 * h as f64) * 100.0);
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let avg = times.iter().sum::<f64>() / times.len() as f64;
    let area = areas.iter().sum::<f64>() / areas.len() as f64;
    println!("{w}x{h}: Bild beim Ziehen Ø {avg:.2} ms, Median {:.2} ms, 95 % {:.2} ms, max {:.2} ms, neu gezeichnet Ø {area:.0} % des Bildschirms", times[n / 2], times[n * 95 / 100], times[n - 1]);
    d.button(0x110, false, now);
    now += 1000;
    // Größe ändern: in jedem Bild ein neuer Inhalt in der neuen Größe
    {
        let (id, f) = d.windows.last().map(|w| (w.id, w.frame)).unwrap();
        let mut t = Vec::new();
        for i in 0..120 {
            now += 6;
            let k = if i < 60 { i } else { 120 - i };
            d.set_frame(id, lucent_ui::Rect::new(f.x, f.y, f.w - k * 5, f.h - k * 3));
            let body = d.body_rect(d.windows.iter().find(|w| w.id == id).unwrap());
            let img = page(body.w, body.h);
            let t0 = std::time::Instant::now();
            d.set_content(id, img);
            let dmg = d.take_damage();
            d.render(&mut frame.canvas(), dmg, now);
            t.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        t.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!("{w}x{h}: Größe ändern: Ø {:.2} ms, 95 % {:.2} ms", t.iter().sum::<f64>() / t.len() as f64, t[t.len() * 95 / 100]);
        now += 1000;
    }
    // Kontrollzentrum: Regler ziehen (alle Scheiben werden neu gezeichnet)
    {
        d.preview_quick(desktop::QuickKind::Control);
        d.damage_all();
        let mut t = Vec::new();
        let rounds: usize = std::env::var("BENCH_CC").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
        for _ in 0..rounds {
            now += 6;
            d.overlay_damage();
            let dmg = d.take_damage();
            let t0 = std::time::Instant::now();
            d.render(&mut frame.canvas(), dmg, now);
            t.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        println!("{w}x{h}: Kontrollzentrum: Ø {:.2} ms", t[1..].iter().sum::<f64>() / (t.len() - 1).max(1) as f64);
        for (name, what) in [("Kontrollzentrum öffnen", "auf"), ("Unterseite öffnen", "wlan"), ("Unterseite zurück", "zurueck")] {
            now += 2000;
            d.preview_motion(what, now);
            let mut t = Vec::new();
            for _ in 0..400 {
                now += 6;
                if !d.animating(now) && !t.is_empty() {
                    break;
                }
                let dmg = d.take_damage();
                let t0 = std::time::Instant::now();
                d.render(&mut frame.canvas(), dmg, now);
                t.push(t0.elapsed().as_secs_f64() * 1000.0);
            }
            t.sort_by(|a, b| a.partial_cmp(b).unwrap());
            println!("{w}x{h}: {name}: Ø {:.2} ms, 95 % {:.2} ms, max {:.2} ms ({} Bilder)", t.iter().sum::<f64>() / t.len() as f64, t[t.len() * 95 / 100], t[t.len() - 1], t.len());
        }
        d.key(1, true, now);
        now += 1000;
        let _ = d.animating(now);
        d.damage_all();
        let dmg = d.take_damage();
        d.render(&mut frame.canvas(), dmg, now);
    }
    // Animationen: Bilder rendern, bis sie vorbei sind
    let mut run = |d: &mut Desktop, now: &mut u64, name: &str| {
        let mut t = Vec::new();
        for _ in 0..400 {
            *now += 6;
            if !d.animating(*now) && !t.is_empty() {
                break;
            }
            let t0 = std::time::Instant::now();
            let dmg = d.take_damage();
            let mut cv = frame.canvas();
            d.render(&mut cv, dmg, *now);
            t.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        t.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let avg = t.iter().sum::<f64>() / t.len() as f64;
        println!("{w}x{h}: {name}: Ø {avg:.2} ms, 95 % {:.2} ms, max {:.2} ms ({} Bilder)", t[t.len() * 95 / 100], t[t.len() - 1], t.len());
        *now += 1000;
    };
    let id = d.windows.last().unwrap().id;
    d.bench_input(now);
    d.set_tile(id, desktop::Tile::Max);
    run(&mut d, &mut now, "Maximieren");
    d.bench_input(now);
    d.set_tile(id, desktop::Tile::Free);
    run(&mut d, &mut now, "Verkleinern");
    d.minimize(id, now);
    run(&mut d, &mut now, "Minimieren");
    d.restore(id, now);
    run(&mut d, &mut now, "Wiederherstellen");
    let nid = d.add_window("Terminal", "terminal", 900, 600, true, now);
    let body = d.body_rect(d.windows.iter().find(|w| w.id == nid).unwrap());
    d.set_content(nid, page(body.w, body.h));
    run(&mut d, &mut now, "App öffnen");
    d.remove_window(nid, now);
    run(&mut d, &mut now, "App schließen");
    d.bench_input(now);
    d.refresh_status();
    d.preview_overview(now);
    run(&mut d, &mut now, "Mission Control öffnen");
    d.bench_input(now);
    d.preview_overview(now);
    run(&mut d, &mut now, "Mission Control schließen");
    d.preview_enter(now);
    run(&mut d, &mut now, "Anmelden");
    // Alle Fenster auf einen Blick, acht große; zwei davon zeichnen laufend neu (Browser, Video)
    let mut second = Image::new(w, h);
    let many: Vec<u32> = (0..6).map(|i| d.add_window(&format!("Fenster {i}"), "files", w * 9 / 10, h * 8 / 10, true, now)).collect();
    for &m in &many {
        let body = d.body_rect(d.windows.iter().find(|w| w.id == m).unwrap());
        d.set_content(m, page(body.w, body.h));
    }
    d.finish_animations();
    // Das vorderste über die anderen ziehen, dann seine Größe ändern
    {
        let id = *many.last().unwrap();
        let small = lucent_ui::Rect::new(w / 6, h / 6, w / 2, h / 2);
        d.set_frame(id, small);
        let body = d.body_rect(d.windows.iter().find(|w| w.id == id).unwrap());
        d.set_content(id, page(body.w, body.h));
        d.damage_all();
        let dmg = d.take_damage();
        d.render(&mut second.canvas(), dmg, now);
        let (mut x, mut y) = ((small.x + small.w / 2) as f32, (small.y + 15) as f32);
        d.pointer_motion(x, y);
        d.button(0x110, true, now);
        for (name, grow) in [("Ziehen mit 8 Fenstern", false), ("Größe ändern mit 8 Fenstern", true)] {
            let mut t = Vec::new();
            for i in 0..150i32 {
                now += 6;
                let step = if (i / 40) % 2 == 0 { 7 } else { -7 };
                let t0 = std::time::Instant::now();
                if grow {
                    let f = d.windows.iter().find(|w| w.id == id).unwrap().frame;
                    let img = page(f.w + step, d.body_rect(d.windows.iter().find(|w| w.id == id).unwrap()).h + step / 2);
                    let t1 = t0.elapsed();
                    d.set_frame(id, lucent_ui::Rect::new(f.x, f.y, f.w + step, f.h + step / 2));
                    d.set_content(id, img);
                    let _ = d.animating(now);
                    let dmg = d.take_damage();
                    d.render(&mut second.canvas(), dmg, now);
                    t.push((t0.elapsed() - t1).as_secs_f64() * 1000.0);
                } else {
                    x += step as f32;
                    y += step as f32 * 0.4;
                    d.pointer_motion(x, y);
                    let _ = d.animating(now);
                    let dmg = d.take_damage();
                    d.render(&mut second.canvas(), dmg, now);
                    t.push(t0.elapsed().as_secs_f64() * 1000.0);
                }
            }
            t.sort_by(|a, b| a.partial_cmp(b).unwrap());
            println!("{w}x{h}: {name}: Ø {:.2} ms, 95 % {:.2} ms, max {:.2} ms", t.iter().sum::<f64>() / t.len() as f64, t[t.len() * 95 / 100], t[t.len() - 1]);
            d.button(0x110, false, now);
            now += 2000;
            let _ = d.animating(now);
        }
    }
    d.bench_input(now);
    d.preview_overview(now);
    run(&mut d, &mut now, "Übersicht mit 8 Fenstern öffnen");
    {
        let mut t = Vec::new();
        for i in 0..300u64 {
            now += 6;
            if i % 3 == 0 {
                for &m in &many[..2] {
                    let body = d.body_rect(d.windows.iter().find(|w| w.id == m).unwrap());
                    d.set_content(m, page(body.w, body.h));
                }
            }
            let t0 = std::time::Instant::now();
            d.pointer_motion((i * 13 % w as u64) as f32, (h / 3 + (i as i32 * 5) % (h / 2)) as f32);
            let _ = d.animating(now);
            if d.has_damage() {
                let dmg = d.take_damage();
                d.render(&mut second.canvas(), dmg, now);
            }
            t.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        t.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!("{w}x{h}: Übersicht, Maus bewegen: Ø {:.2} ms, 95 % {:.2} ms, max {:.2} ms, zu spät {} von 300", t.iter().sum::<f64>() / 300.0, t[285], t[299], t.iter().filter(|x| **x > 6.06).count());
    }
    d.bench_input(now);
    d.preview_overview(now);
    run(&mut d, &mut now, "Übersicht mit 8 Fenstern schließen");
    for m in many {
        d.remove_window(m, now);
    }
    now += 2000;
    let _ = d.animating(now);
    d.damage_all();
    let dmg = d.take_damage();
    d.render(&mut second.canvas(), dmg, now);
    for (name, what) in [("Alt+Tab öffnen", "auf"), ("Alt+Tab weiter", "weiter"), ("Alt+Tab zurück", "weiter"), ("Alt+Tab schließen", "zu")] {
        d.bench_input(now);
        d.bench_switcher(what, now);
        run(&mut d, &mut now, name);
    }
    d.focus(id);
    // Spiel im Vollbild: ganzer Desktop gezeichnet gegen den direkten Weg
    d.set_full(id, true);
    d.finish_animations();
    now += 5000;
    let spiel = std::rc::Rc::new({
        let mut i = Image::new(w, h);
        i.px.fill(0xff20_3040);
        i
    });
    let mut screen = Image::new(w, h);
    let mut t = [0.0f64; 2];
    for _ in 0..100 {
        d.set_content(id, spiel.clone());
        let dmg = d.take_damage();
        let t0 = std::time::Instant::now();
        d.render(&mut frame.canvas(), dmg, now);
        screen.px.copy_from_slice(&frame.px);
        t[0] += t0.elapsed().as_secs_f64() * 10.0;
        let t0 = std::time::Instant::now();
        match d.direct(now) {
            Some(i) => screen.px.copy_from_slice(&i.px),
            None => println!("FEHLER: kein direkter Weg"),
        }
        t[1] += t0.elapsed().as_secs_f64() * 10.0;
    }
    println!("{w}x{h}: Vollbild: gezeichnet Ø {:.2} ms, direkt Ø {:.2} ms", t[0], t[1]);
}
