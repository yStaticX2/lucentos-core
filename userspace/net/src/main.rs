//! lucent-net – Netzwerkdienst von LucentOS Core.
//!
//! - schaltet kabelgebundene Netzwerkkarten ein und beobachtet das Kabel (Netlink),
//! - holt sich per eigenem DHCP-Client eine Adresse, Router und DNS,
//! - schreibt den Zustand nach /run/lucent/net (die Leiste liest ihn) und /etc/resolv.conf.
//!
//! Im Ruhezustand schläft der Dienst in poll(): Pakete kommen nur während einer
//! DHCP-Anfrage an (BPF-Filter auf UDP-Port 68), sonst ist der Paket-Socket geschlossen.

mod dhcp;
mod iface;
mod ntp;
mod wifi;

use iface::Iface;
use std::time::{Duration, Instant};

/// Laufzeitordner (für Tests überschreibbar: LUCENT_RUN)
fn run_dir() -> String {
    std::env::var("LUCENT_RUN").unwrap_or_else(|_| "/run/lucent".into())
}
fn status_path() -> String {
    format!("{}/net", run_dir())
}
fn resolv_path() -> String {
    std::env::var("LUCENT_RESOLV").unwrap_or_else(|_| "/etc/resolv.conf".into())
}
/// Gespeicherte WLAN-Netze: dauerhaft auf /data, sonst nur bis zum Neustart
fn wifi_conf() -> String {
    std::env::var("LUCENT_WIFI_CONF").unwrap_or_else(|_| {
        if std::path::Path::new("/data/system").is_dir() {
            "/data/system/wifi.conf".into()
        } else {
            format!("{}/wifi.conf", run_dir())
        }
    })
}
const RTMGRP_LINK: u32 = 1;

#[derive(Debug)]
enum State {
    /// Kein Kabel
    Down,
    /// DISCOVER gesendet, warte auf OFFER
    Selecting,
    /// REQUEST gesendet, warte auf ACK
    Requesting { ip: [u8; 4], server: [u8; 4] },
    Bound(Lease),
    /// Lease wird verlängert (REQUEST mit eigener Adresse)
    Renewing(Lease),
}

#[derive(Clone, Debug)]
struct Lease {
    ip: [u8; 4],
    mask: [u8; 4],
    router: Option<[u8; 4]>,
    dns: Vec<[u8; 4]>,
    server: [u8; 4],
    renew_at: Instant,
    expires: Instant,
}

struct Link {
    ifc: Iface,
    wireless: bool,
    state: State,
    sock: Option<i32>,
    xid: u32,
    tries: u32,
    next: Option<Instant>,
}

fn log(msg: &str) {
    println!("lucent-net: {msg}");
}

fn random_u32() -> u32 {
    let mut b = [0u8; 4];
    if let Ok(fd) = lsys::open("/dev/urandom", lsys::O_RDONLY | lsys::O_CLOEXEC, 0) {
        let _ = lsys::read(fd, &mut b);
        lsys::close(fd);
    }
    u32::from_ne_bytes(b) ^ (Instant::now().elapsed().subsec_nanos())
}

fn hostname() -> String {
    std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_string()).unwrap_or_else(|_| "lucentos".into())
}

impl Link {
    fn new(ifc: Iface) -> Link {
        Link { ifc, wireless: false, state: State::Down, sock: None, xid: 0, tries: 0, next: None }
    }

    fn open_socket(&mut self) {
        if self.sock.is_none() {
            match iface::dhcp_socket(self.ifc.index) {
                Ok(fd) => self.sock = Some(fd),
                Err(e) => log(&format!("{}: Paket-Socket: {e}", self.ifc.name)),
            }
        }
    }

    fn close_socket(&mut self) {
        if let Some(fd) = self.sock.take() {
            lsys::close(fd);
        }
    }

    fn send(&mut self, kind: u8, ciaddr: [u8; 4], requested: Option<[u8; 4]>, server: Option<[u8; 4]>) {
        self.open_socket();
        let Some(fd) = self.sock else { return };
        let host = hostname();
        let msg = dhcp::build(&dhcp::Request { kind, xid: self.xid, mac: self.ifc.mac, ciaddr, requested, server, hostname: &host });
        let pkt = dhcp::wrap(ciaddr, [255; 4], &msg);
        if let Err(e) = iface::send_broadcast(fd, self.ifc.index, &pkt) {
            log(&format!("{}: senden: {e}", self.ifc.name));
        }
    }

    /// Wartezeit bis zum nächsten Versuch: 4, 8, 16, 32, 64 s
    fn backoff(&mut self) -> Instant {
        let secs = 4u64 << self.tries.min(4);
        self.tries += 1;
        Instant::now() + Duration::from_secs(secs)
    }

    fn start_discover(&mut self) {
        self.xid = random_u32();
        self.tries = 0;
        self.state = State::Selecting;
        self.send(dhcp::DISCOVER, [0; 4], None, None);
        self.next = Some(self.backoff());
    }

    fn carrier_changed(&mut self, up: bool) {
        match (&self.state, up) {
            (State::Down, true) => {
                log(&format!("{}: {}", self.ifc.name, if self.wireless { "WLAN bereit, hole Adresse" } else { "Kabel verbunden" }));
                self.start_discover();
            }
            (State::Down, false) => {}
            (_, false) => {
                log(&format!("{}: {}", self.ifc.name, if self.wireless { "WLAN getrennt" } else { "Kabel getrennt" }));
                self.unconfigure();
                self.state = State::Down;
                self.next = None;
                self.close_socket();
            }
            _ => {}
        }
    }

    fn unconfigure(&mut self) {
        if let State::Bound(_) | State::Renewing(_) = self.state {
            iface::set_address(&self.ifc.name, [0; 4], [0; 4]);
        }
    }

    fn timeout(&mut self) {
        let now = Instant::now();
        match &self.state {
            State::Selecting => {
                self.send(dhcp::DISCOVER, [0; 4], None, None);
                self.next = Some(self.backoff());
            }
            State::Requesting { ip, server } => {
                if self.tries >= 3 {
                    self.start_discover();
                } else {
                    let (ip, server) = (*ip, *server);
                    self.send(dhcp::REQUEST, [0; 4], Some(ip), Some(server));
                    self.next = Some(self.backoff());
                }
            }
            State::Bound(l) => {
                let l = l.clone();
                self.xid = random_u32();
                self.tries = 0;
                self.send(dhcp::REQUEST, l.ip, None, None);
                self.state = State::Renewing(l);
                self.next = Some(now + Duration::from_secs(30));
            }
            State::Renewing(l) => {
                if now >= l.expires {
                    log(&format!("{}: Lease abgelaufen", self.ifc.name));
                    self.unconfigure();
                    self.start_discover();
                } else {
                    let ip = l.ip;
                    let left = l.expires - now;
                    self.send(dhcp::REQUEST, ip, None, None);
                    self.next = Some(now + left.min(Duration::from_secs(60)));
                }
            }
            State::Down => self.next = None,
        }
    }

    fn receive(&mut self) -> bool {
        let Some(fd) = self.sock else { return false };
        let mut buf = [0u8; 1600];
        let mut changed = false;
        while let Ok(n) = lsys::read(fd, &mut buf) {
            let Some(r) = dhcp::parse_ip(&buf[..n]) else { continue };
            if r.xid != self.xid || r.chaddr != self.ifc.mac {
                continue;
            }
            changed |= self.handle(r);
        }
        changed
    }

    fn handle(&mut self, r: dhcp::Reply) -> bool {
        match (&self.state, r.kind) {
            (State::Selecting, dhcp::OFFER) => {
                let Some(server) = r.server else { return false };
                self.tries = 0;
                self.state = State::Requesting { ip: r.yiaddr, server };
                self.send(dhcp::REQUEST, [0; 4], Some(r.yiaddr), Some(server));
                self.next = Some(self.backoff());
                false
            }
            (State::Requesting { .. }, dhcp::ACK) | (State::Renewing(_), dhcp::ACK) => {
                self.bind(r);
                true
            }
            (State::Requesting { .. }, dhcp::NAK) | (State::Renewing(_), dhcp::NAK) => {
                log(&format!("{}: Server lehnt Adresse ab, neuer Versuch", self.ifc.name));
                self.unconfigure();
                self.start_discover();
                true
            }
            _ => false,
        }
    }

    fn bind(&mut self, r: dhcp::Reply) {
        let now = Instant::now();
        let lease_s = r.lease.unwrap_or(3600).max(60);
        let renew_s = r.renew.unwrap_or(lease_s / 2).min(lease_s);
        let mask = r.mask.unwrap_or([255, 255, 255, 0]);
        let renewing = matches!(&self.state, State::Renewing(old) if old.ip == r.yiaddr);
        let server = r.server.unwrap_or([0; 4]);
        let l = Lease {
            ip: r.yiaddr,
            mask,
            router: r.router,
            dns: r.dns.clone(),
            server,
            renew_at: now + Duration::from_secs(renew_s as u64),
            expires: now + Duration::from_secs(lease_s as u64),
        };
        if !renewing {
            iface::set_address(&self.ifc.name, l.ip, l.mask);
            if let Some(gw) = l.router {
                iface::add_default_route(&self.ifc.name, gw);
            }
            log(&format!(
                "{}: {}/{} über {} (DNS {}), gültig {} min",
                self.ifc.name,
                dhcp::fmt_ip(l.ip),
                dhcp::prefix_len(l.mask),
                l.router.map(dhcp::fmt_ip).unwrap_or_else(|| "–".into()),
                l.dns.iter().map(|d| dhcp::fmt_ip(*d)).collect::<Vec<_>>().join(", "),
                lease_s / 60
            ));
        }
        self.next = Some(l.renew_at);
        self.state = State::Bound(l);
        // Bis zur Verlängerung braucht es keine Pakete mehr.
        self.close_socket();
    }
}

fn write_status(links: &[Link], clock_ok: bool, wifi: Option<&wifi::dev::Wifi>) {
    let mut s = String::new();
    let bound = links.iter().find_map(|l| match &l.state {
        State::Bound(lease) | State::Renewing(lease) => Some((l, lease)),
        _ => None,
    });
    match bound {
        Some((l, lease)) => {
            if l.wireless {
                s.push_str("state=up\nkind=wifi\n");
                if let Some(w) = wifi {
                    if let Some(ssid) = w.current_ssid() {
                        s.push_str(&format!("ssid={}\n", wifi::dev::ssid_text(&ssid)));
                    }
                }
            } else {
                s.push_str("state=up\nkind=ethernet\n");
            }
            s.push_str(&format!("iface={}\nip={}/{}\n", l.ifc.name, dhcp::fmt_ip(lease.ip), dhcp::prefix_len(lease.mask)));
            if let Some(r) = lease.router {
                s.push_str(&format!("router={}\n", dhcp::fmt_ip(r)));
            }
            s.push_str(&format!("dns={}\n", lease.dns.iter().map(|d| dhcp::fmt_ip(*d)).collect::<Vec<_>>().join(" ")));
            s.push_str(&format!("server={}\n", dhcp::fmt_ip(lease.server)));
            if clock_ok {
                s.push_str("clock=synced\n");
            }
            let resolv: String = lease.dns.iter().map(|d| format!("nameserver {}\n", dhcp::fmt_ip(*d))).collect();
            // Die zweite Datei liest der Arch-Container (siehe lucent-box), /run sieht er immer aktuell
            for p in [resolv_path(), format!("{}/resolv.conf", run_dir())] {
                if std::fs::read_to_string(&p).ok().as_deref() != Some(resolv.as_str()) {
                    write_atomic(&p, &resolv);
                }
            }
        }
        None => {
            let connecting = links.iter().any(|l| !matches!(l.state, State::Down));
            s.push_str(if connecting { "state=connecting\n" } else { "state=down\n" });
            if let Some(l) = links.iter().find(|l| !l.wireless).or(links.first()) {
                s.push_str(&format!("iface={}\nkind={}\n", l.ifc.name, if l.wireless { "wifi" } else { "ethernet" }));
            }
        }
    }
    if std::fs::read_to_string(status_path()).ok().as_deref() != Some(s.as_str()) {
        write_atomic(&status_path(), &s);
    }
    if let Some(w) = wifi {
        let p = format!("{}/wifi", run_dir());
        let t = w.status();
        if std::fs::read_to_string(&p).ok().as_deref() != Some(t.as_str()) {
            write_atomic(&p, &t);
        }
    }
}

fn write_atomic(path: &str, text: &str) {
    let tmp = format!("{path}.neu");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// Steuer-Socket für die Einstellungen (Datagramme, nur root und der Desktop-Benutzer)
fn control_socket() -> Option<i32> {
    let path = format!("{}/net.sock", run_dir());
    let _ = std::fs::remove_file(&path);
    let fd = lsys::socket(lsys::AF_UNIX, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC | lsys::SOCK_NONBLOCK, 0).ok()?;
    lsys::bind_unix(fd, &path).ok()?;
    let _ = lsys::setsockopt_int(fd, lsys::SOL_SOCKET, lsys::SO_PASSCRED, 1);
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666));
    Some(fd)
}

/// Befehle: scan | band\nauto/5/2 | connect\nSSID\nPASSWORT | disconnect | forget\nSSID
fn control(fd: i32, w: &mut Option<wifi::dev::Wifi>) -> bool {
    let mut buf = [0u8; 512];
    let mut changed = false;
    while let Ok(msg) = lsys::recvmsg(fd, &mut buf) {
        for f in &msg.fds {
            lsys::close(*f);
        }
        if !matches!(msg.uid, Some(0) | Some(1000)) {
            continue;
        }
        let Some(w) = w.as_mut() else { continue };
        let text = String::from_utf8_lossy(&buf[..msg.len]).into_owned();
        let mut l = text.splitn(3, '\n');
        match l.next().unwrap_or("") {
            "scan" => w.request_scan(),
            "connect" => {
                let ssid = l.next().unwrap_or("").as_bytes().to_vec();
                let pass = l.next().unwrap_or("");
                if let Err(e) = w.connect_to(&ssid, pass) {
                    w.error = Some(e);
                }
            }
            "band" => w.set_band(wifi::dev::Band::parse(l.next().unwrap_or(""))),
            "disconnect" => w.disconnect_user(),
            "forget" => w.forget(l.next().unwrap_or("").as_bytes()),
            _ => continue,
        }
        buf.fill(0);
        changed = true;
    }
    changed
}

/// `lucent-net wlan …` – Befehle an den laufenden Dienst (für Tests und das Terminal)
fn cli(args: &[String]) {
    if args.first().map(String::as_str) == Some("info") {
        return print!("{}", wifi::info::text());
    }
    let cmd = match args.first().map(String::as_str) {
        Some("suchen" | "scan") => "scan".to_string(),
        Some("verbinden" | "connect") if args.len() >= 2 => format!("connect\n{}\n{}", args[1], args.get(2).map(String::as_str).unwrap_or("")),
        Some("trennen" | "disconnect") => "disconnect".to_string(),
        Some("vergessen" | "forget") if args.len() >= 2 => format!("forget\n{}", args[1]),
        Some("status") | None => {
            print!("{}", std::fs::read_to_string(format!("{}/wifi", run_dir())).unwrap_or_else(|_| "kein WLAN\n".into()));
            return;
        }
        _ => {
            eprintln!("lucent-net wlan [status | suchen | verbinden SSID [PASSWORT] | trennen | vergessen SSID]");
            std::process::exit(2);
        }
    };
    let Ok(fd) = lsys::socket(lsys::AF_UNIX, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC, 0) else { std::process::exit(1) };
    let _ = lsys::setsockopt_int(fd, lsys::SOL_SOCKET, lsys::SO_PASSCRED, 1);
    if let Err(e) = lsys::sendto_unix(fd, cmd.as_bytes(), &format!("{}/net.sock", run_dir())) {
        eprintln!("lucent-net läuft nicht? ({e})");
        std::process::exit(1);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("wlan") {
        cli(&args[1..]);
        return;
    }
    let _ = std::fs::create_dir_all(run_dir());
    iface::set_up("lo");
    let ctl = control_socket();
    let mut wifi: Option<wifi::dev::Wifi> = None;

    let nl = lsys::socket(lsys::AF_NETLINK, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC | lsys::SOCK_NONBLOCK, lsys::NETLINK_ROUTE).ok();
    if let Some(fd) = nl {
        let _ = lsys::bind_netlink(fd, RTMGRP_LINK);
    }

    let mut links: Vec<Link> = Vec::new();
    let mut rescan = true;
    // Uhrzeit: nach der ersten Adresse stellen, dann alle 12 Stunden
    let mut clock_ok = false;
    let mut ntp_at: Option<Instant> = None;
    loop {
        let mut changed = false;
        if rescan {
            rescan = false;
            if wifi.is_none() {
                if let Some(ifc) = iface::wireless().into_iter().next() {
                    match wifi::dev::Wifi::new(ifc.clone(), wifi_conf()) {
                        Ok(w) => {
                            log(&format!("{}: WLAN gefunden ({})", ifc.name, iface::fmt_mac(ifc.mac)));
                            let mut l = Link::new(ifc);
                            l.wireless = true;
                            links.push(l);
                            wifi = Some(w);
                            changed = true;
                        }
                        Err(e) => log(&format!("{}: WLAN nicht nutzbar: {e}", ifc.name)),
                    }
                }
            }
            for ifc in iface::wired() {
                if !links.iter().any(|l| l.ifc.name == ifc.name) {
                    log(&format!("{}: gefunden ({})", ifc.name, iface::fmt_mac(ifc.mac)));
                    iface::set_up(&ifc.name);
                    links.push(Link::new(ifc));
                    changed = true;
                }
            }
            // Verschwundene Karten (z. B. USB-Adapter abgezogen)
            links.retain(|l| {
                let alive = std::path::Path::new(&format!("/sys/class/net/{}", l.ifc.name)).exists();
                if !alive {
                    if let Some(fd) = l.sock {
                        lsys::close(fd);
                    }
                }
                alive
            });
            if let Some(w) = &wifi {
                if !std::path::Path::new(&format!("/sys/class/net/{}", w.ifc.name)).exists() {
                    wifi = None;
                }
            }
            for l in &mut links {
                let up = if l.wireless { wifi.as_ref().is_some_and(|w| w.ready()) } else { iface::carrier(&l.ifc.name) };
                let before = matches!(l.state, State::Down);
                l.carrier_changed(up);
                changed |= before != matches!(l.state, State::Down);
            }
        }

        if let Some(w) = &mut wifi {
            if w.tick() {
                changed = true;
                rescan = true;
            }
        }
        let now = Instant::now();
        for l in &mut links {
            if l.next.map(|t| t <= now).unwrap_or(false) {
                l.timeout();
                changed = true;
            }
        }
        if changed {
            write_status(&links, clock_ok, wifi.as_ref());
        }

        let dns: Vec<[u8; 4]> = links
            .iter()
            .find_map(|l| match &l.state {
                State::Bound(lease) | State::Renewing(lease) => Some(lease.dns.clone()),
                _ => None,
            })
            .unwrap_or_default();
        if dns.is_empty() {
            ntp_at = None;
        } else if ntp_at.is_none() {
            ntp_at = Some(Instant::now());
        }
        if ntp_at.is_some_and(|t| t <= Instant::now()) {
            match ntp::sync(&dns) {
                Ok(diff) => {
                    log(&format!("Uhrzeit über {} gestellt (Abweichung {:+.1} s)", ntp::SERVER, diff));
                    ntp_at = Some(Instant::now() + Duration::from_secs(12 * 3600));
                    if !clock_ok {
                        clock_ok = true;
                        write_status(&links, clock_ok, wifi.as_ref());
                    }
                }
                Err(e) => {
                    log(&format!("Uhrzeit nicht gestellt: {e}"));
                    ntp_at = Some(Instant::now() + Duration::from_secs(60));
                }
            }
        }

        let wifi_at = wifi.as_ref().and_then(|w| w.deadline());
        let wait = links.iter().filter_map(|l| l.next).chain(ntp_at).chain(wifi_at).min().map(|t| t.saturating_duration_since(Instant::now()).as_millis().min(i32::MAX as u128) as i32).unwrap_or(-1);
        let mut fds: Vec<lsys::PollFd> = Vec::new();
        if let Some(fd) = nl {
            fds.push(lsys::PollFd::new(fd));
        }
        let socks: Vec<usize> = links.iter().enumerate().filter(|(_, l)| l.sock.is_some()).map(|(i, _)| i).collect();
        for &i in &socks {
            fds.push(lsys::PollFd::new(links[i].sock.unwrap()));
        }
        let extra_at = fds.len();
        if let Some(fd) = ctl {
            fds.push(lsys::PollFd::new(fd));
        }
        let wifi_fds = wifi.as_ref().map(|w| w.fds()).unwrap_or_default();
        for &fd in &wifi_fds {
            fds.push(lsys::PollFd::new(fd));
        }
        if lsys::poll(&mut fds, wait).is_err() {
            continue;
        }
        let mut wchanged = false;
        if let Some(fd) = ctl {
            if fds[extra_at].readable() {
                wchanged |= control(fd, &mut wifi);
            }
        }
        if fds[extra_at + ctl.is_some() as usize..].iter().any(|f| f.readable()) {
            if let Some(w) = &mut wifi {
                wchanged |= w.process();
            }
        }
        if wchanged {
            rescan = true;
            write_status(&links, clock_ok, wifi.as_ref());
        }
        let mut k = 0;
        if let Some(fd) = nl {
            if fds[0].readable() {
                let mut buf = [0u8; 8192];
                while lsys::read(fd, &mut buf).is_ok() {}
                rescan = true;
            }
            k = 1;
        }
        let mut got = false;
        for (j, &i) in socks.iter().enumerate() {
            if fds[k + j].readable() {
                got |= links[i].receive();
            }
        }
        if got {
            write_status(&links, clock_ok, wifi.as_ref());
        }
    }
}
