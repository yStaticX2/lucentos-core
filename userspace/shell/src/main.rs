//! lucent-shell – Compositor und Desktop von LucentOS Core.
//!
//! Aufruf:
//!   lucent-shell                               normaler Betrieb (DRM + evdev)
//!   lucent-shell --preview bild.png 1920x1080 [desktop|search|menu|windows] [schriftordner]
//!                                              Vorschaubild rendern (ohne Grafikkarte)
//!
//! Die Hauptschleife wartet in poll() auf Ereignisse. Ohne Eingaben und Animationen wird
//! nichts gezeichnet – die CPU-Last im Leerlauf ist null.

mod apps;
mod calc;
mod desktop;
mod drm;
mod input;
mod lock;
mod notify;
mod vt;
mod wl;

use desktop::{Action, Desktop};
use lucent_ui::Image;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("--preview") {
        preview(&args[2..]);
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
        "search" => {
            d.open_search(0);
            d.preview_query("te");
        }
        "calc" => {
            d.open_search(0);
            d.preview_query("12*(3+4)");
        }
        "menu" => d.preview_menu(),
        "lock" => d.preview_lock(),
        "notify" => d.preview_notes(),
        "windows" => {
            for (t, a, ww, hh) in [("Einstellungen", "settings", 660, 520), ("Terminal", "terminal", 640, 400)] {
                let id = d.add_window(t, a, ww, hh, 0);
                let mut img = Image::new(ww, hh);
                img.canvas().clear(lucent_ui::Color::rgba(28, 28, 30, 0.0));
                d.set_content(id, img);
            }
        }
        "tiles" => {
            // Zwei angedockte Fenster, ein drittes auf Arbeitsfläche 2
            let other = d.add_window("Dateien", "files", 600, 400, 0);
            d.windows.iter_mut().for_each(|w| w.ws = 1);
            let _ = other;
            for (t, a, tile) in [("Einstellungen", "settings", desktop::Tile::Left), ("Terminal", "terminal", desktop::Tile::Right)] {
                let id = d.add_window(t, a, 600, 400, 0);
                d.set_tile(id, tile);
                let body = d.body_rect(d.windows.iter().find(|w| w.id == id).unwrap());
                let mut img = Image::new(body.w, body.h);
                img.canvas().clear(lucent_ui::Color::rgba(28, 28, 30, 0.0));
                d.set_content(id, img);
            }
        }
        _ => {}
    }
    d.finish_animations();
    let mut img = Image::new(w, h);
    let mut cv = img.canvas();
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
    for _ in 0..50 {
        match drm::Drm::open() {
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

    let mut desk = Desktop::new(drm.width, drm.height, desktop::FONT_DIR);
    if !drm.has_hw_cursor() {
        desk.use_software_cursor(drm::cursor_image());
    }
    let mut input = input::Input::new();
    input.natural_scroll = desk.settings.bool("input.natural_scroll");
    input.speed = 1.0 + desk.settings.num("input.pointer_speed", 0.0).clamp(-0.9, 2.0);

    // Einstellungen beobachten
    let settings_path = lucent_ui::settings::Settings::path();
    let settings_dir = std::path::Path::new(&settings_path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let _ = std::fs::create_dir_all(&settings_dir);
    let notify = lsys::inotify_init().unwrap_or(-1);
    let _ = lsys::inotify_add_watch(notify, &settings_dir, lsys::IN_CLOSE_WRITE | lsys::IN_MOVED_TO);
    // Netzwerkzustand von lucent-net (/run/lucent/net)
    let _ = lsys::inotify_add_watch(notify, "/run/lucent", lsys::IN_CLOSE_WRITE | lsys::IN_MOVED_TO);

    // Uhr: einmal pro Minute wecken
    let clock = lsys::timerfd_create().unwrap_or(-1);
    let secs = desk.refresh_status();
    lsys::timerfd_set(clock, secs * 1_000_000_000);

    let mut server = wl::Server::new(drm.width, drm.height, drm.refresh)?;
    // Mitteilungen: Datagramme an $XDG_RUNTIME_DIR/lucent-notify
    let notes_fd = notify_socket();
    // Mit Passwort beginnt die Sitzung gesperrt – der Sperrbildschirm ist zugleich die Anmeldung.
    if init_request("haspass").as_deref() == Some("yes") {
        desk.lock(true, now_ms(), false);
    }
    let mut frame = Image::new(drm.width, drm.height);
    let mut events = Vec::new();
    drm.move_cursor(desk.pointer.0 as i32, desk.pointer.1 as i32);

    loop {
        let now = now_ms();
        let animating = desk.animating(now);

        if desk.has_damage() && !drm.flip_pending && drm.screen_on {
            let dmg = desk.take_damage();
            let mut cv = frame.canvas();
            desk.render(&mut cv, dmg, now);
            drm.present(&frame, dmg);
            server.frame_done();
        } else if !desk.has_damage() && server.has_pending_frames() && !drm.flip_pending {
            // Nichts Sichtbares geändert: Apps trotzdem weiterzeichnen lassen.
            server.frame_done();
        }

        // Fds: drm, input-hotplug, settings, clock, geräte…
        let dev_fds = input.fds();
        let mut fds = vec![
            lsys::PollFd::new(drm.fd),
            lsys::PollFd::new(input.notify_fd),
            lsys::PollFd::new(notify),
            lsys::PollFd::new(clock),
            lsys::PollFd::new(notes_fd),
        ];
        fds.extend(dev_fds.iter().map(|&fd| lsys::PollFd::new(fd)));
        let wl_start = fds.len();
        fds.extend(server.poll_fds());
        // Mit laufender Animation, aber ohne Page-Flip-Ereignis: nach einem Bild weiterzeichnen.
        let mut timeout = if animating && !drm.flip_pending { (1000 / drm.refresh.max(30)) as i32 } else { -1 };
        if let Some(t) = desk.next_deadline() {
            let ms = t.saturating_sub(now_ms()).min(60_000) as i32;
            timeout = if timeout < 0 { ms } else { timeout.min(ms) };
        }
        if lsys::poll(&mut fds, timeout).is_err() {
            continue;
        }
        let now = now_ms();

        if fds[0].readable() {
            drm.handle_events();
        }
        if fds[1].readable() {
            input.device_hotplug();
        }
        if fds[2].readable() {
            let names = lsys::inotify_drain(notify);
            if names.iter().any(|n| n == "net") {
                desk.refresh_status();
            }
            if names.iter().any(|n| n == "settings.conf") {
                desk.reload_settings();
                input.natural_scroll = desk.settings.bool("input.natural_scroll");
                input.speed = 1.0 + desk.settings.num("input.pointer_speed", 0.0).clamp(-0.9, 2.0);
            }
        }
        if fds[3].readable() {
            let mut b = [0u8; 8];
            let _ = lsys::read(clock, &mut b);
            let secs = desk.refresh_status();
            lsys::timerfd_set(clock, secs.max(1) * 1_000_000_000);
        }
        if fds[4].readable() {
            let mut buf = [0u8; 1024];
            while let Ok(m) = lsys::recvmsg(notes_fd, &mut buf) {
                for f in m.fds {
                    lsys::close(f);
                }
                if let Some((app, title, body)) = notify::parse(&buf[..m.len]) {
                    desk.notify(&app, &title, &body, now);
                }
            }
        }
        server.dispatch(&fds[wl_start..], &mut desk, now);
        for pfd in &fds[5..wl_start] {
            if pfd.readable() || pfd.hangup() {
                input.read(pfd.fd, now, &mut events);
            }
        }

        let mut moved = false;
        if !events.is_empty() && desk.activity(now) {
            drm.set_screen(true);
            drm.move_cursor(desk.pointer.0 as i32, desk.pointer.1 as i32);
        }
        for ev in events.drain(..) {
            match ev {
                input::Event::Motion(dx, dy) => {
                    moved = true;
                    let (x, y) = desk.pointer;
                    desk.pointer_motion(x + dx, y + dy);
                    drm.move_cursor(desk.pointer.0 as i32, desk.pointer.1 as i32);
                }
                input::Event::Absolute(nx, ny) => {
                    moved = true;
                    desk.pointer_motion(nx * desk.w as f32, ny * desk.h as f32);
                    drm.move_cursor(desk.pointer.0 as i32, desk.pointer.1 as i32);
                }
                input::Event::Button(code, pressed) => desk.button(code, pressed, now),
                input::Event::Scroll(dx, dy) => desk.scroll(dx, dy),
                input::Event::Key(code, pressed) => {
                    // Notausgang: Strg+Alt+Rücktaste beendet die Shell (init startet sie neu).
                    if pressed && code == 14 && desk.mods.ctrl && desk.mods.alt {
                        return Ok(());
                    }
                    desk.key(code, pressed, now);
                }
            }
        }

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
        for a in acts {
            match a {
                Action::Launch(exec) => apps::launch(&exec),
                Action::PowerOff => init_command("poweroff"),
                Action::Reboot => init_command("reboot"),
                Action::Lock => {
                    let has = init_request("haspass").as_deref() == Some("yes");
                    desk.lock(has, now_ms(), true);
                }
                Action::Unlock(mut pw) => {
                    let answer = init_request(&format!("auth\n{pw}")).unwrap_or_default();
                    lock::clear(&mut pw);
                    desk.unlock_result(&answer, now_ms());
                }
                Action::Close(id) => {
                    if !server.close(id) {
                        desk.remove_window(id, now);
                    }
                }
                Action::KeyToClient(id, code, pressed) => server.key(id, code, pressed),
                Action::PointerToClient(id, x, y) => {
                    over_window = true;
                    server.motion(id, x, y)
                }
                Action::ButtonToClient(id, b, pressed) => server.button(id, b, pressed),
                Action::ScrollToClient(id, dx, dy) => server.scroll(id, dx, dy),
                Action::Focus(id) => server.set_keyboard_focus(id),
                Action::Configure(id, w, h, max) => server.configure(id, w, h, max),
            }
        }
        // Ruhezustand: nach der eingestellten Zeit Bildschirm aus und (mit Passwort) sperren
        if desk.idle_tick(now_ms()) {
            if desk.lock.is_none() && init_request("haspass").as_deref() == Some("yes") {
                desk.lock(true, now_ms(), false);
            }
            drm.set_screen(false);
        }
        if moved && !over_window {
            server.pointer_leave_all();
        }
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

fn init_command(cmd: &str) {
    if let Ok(fd) = lsys::socket(lsys::AF_UNIX, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC, 0) {
        let _ = lsys::setsockopt_int(fd, lsys::SOL_SOCKET, lsys::SO_PASSCRED, 1);
        let _ = lsys::sendto_unix(fd, cmd.as_bytes(), "/run/lucent/init.sock");
        lsys::close(fd);
    }
}
