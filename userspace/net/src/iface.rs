//! Netzwerkschnittstellen über die klassischen ioctl-Aufrufe einstellen.

use lsys::Errno;

const SIOCGIFFLAGS: usize = 0x8913;
const SIOCSIFFLAGS: usize = 0x8914;
const SIOCSIFADDR: usize = 0x8916;
const SIOCSIFNETMASK: usize = 0x891c;
const SIOCSIFBRDADDR: usize = 0x891a;
const SIOCADDRT: usize = 0x890B;
const IFF_UP: u16 = 0x1;
const RTF_UP: u16 = 0x1;
const RTF_GATEWAY: u16 = 0x2;
const ETH_P_IP: u16 = 0x0800;
const SO_ATTACH_FILTER: usize = 26;

#[derive(Clone)]
pub struct Iface {
    pub name: String,
    pub index: i32,
    pub mac: [u8; 6],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SockaddrIn {
    family: u16,
    port: u16,
    addr: [u8; 4],
    zero: [u8; 8],
}

impl SockaddrIn {
    fn new(addr: [u8; 4]) -> SockaddrIn {
        SockaddrIn { family: lsys::AF_INET as u16, port: 0, addr, zero: [0; 8] }
    }
}

#[repr(C)]
struct IfReq {
    name: [u8; 16],
    data: [u8; 24],
}

impl IfReq {
    fn new(name: &str) -> IfReq {
        let mut r = IfReq { name: [0; 16], data: [0; 24] };
        for (i, b) in name.bytes().take(15).enumerate() {
            r.name[i] = b;
        }
        r
    }
    fn set_addr(&mut self, a: [u8; 4]) {
        let s = SockaddrIn::new(a);
        let bytes: [u8; 16] = unsafe { std::mem::transmute(s) };
        self.data[..16].copy_from_slice(&bytes);
    }
}

#[repr(C)]
struct RtEntry {
    pad1: u64,
    dst: SockaddrIn,
    gateway: SockaddrIn,
    genmask: SockaddrIn,
    flags: u16,
    pad2: i16,
    pad3: u64,
    pad4: usize,
    metric: i16,
    dev: *const u8,
    mtu: u64,
    window: u64,
    irtt: u16,
}

#[repr(C)]
struct SockaddrLl {
    family: u16,
    protocol: u16,
    ifindex: i32,
    hatype: u16,
    pkttype: u8,
    halen: u8,
    addr: [u8; 8],
}

#[repr(C)]
struct SockFilter {
    code: u16,
    jt: u8,
    jf: u8,
    k: u32,
}

#[repr(C)]
struct SockFprog {
    len: u16,
    filter: *const SockFilter,
}

fn ctl_socket() -> Result<i32, Errno> {
    lsys::socket(lsys::AF_INET, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC, 0)
}

fn ifioctl(req: usize, r: &mut IfReq) -> Result<(), Errno> {
    let fd = ctl_socket()?;
    let res = unsafe { lsys::ioctl(fd, req, r as *mut IfReq as usize) };
    lsys::close(fd);
    res.map(|_| ())
}

pub fn set_up(name: &str) {
    let mut r = IfReq::new(name);
    if ifioctl(SIOCGIFFLAGS, &mut r).is_ok() {
        let flags = u16::from_ne_bytes([r.data[0], r.data[1]]) | IFF_UP;
        r.data[..2].copy_from_slice(&flags.to_ne_bytes());
        if let Err(e) = ifioctl(SIOCSIFFLAGS, &mut r) {
            println!("lucent-net: {name} einschalten: {e}");
        }
    }
}

/// Adresse und Netzmaske setzen; 0.0.0.0 entfernt die Adresse.
pub fn set_address(name: &str, ip: [u8; 4], mask: [u8; 4]) {
    let mut r = IfReq::new(name);
    r.set_addr(ip);
    if let Err(e) = ifioctl(SIOCSIFADDR, &mut r) {
        println!("lucent-net: {name} Adresse: {e}");
        return;
    }
    if ip == [0; 4] {
        return;
    }
    let mut r = IfReq::new(name);
    r.set_addr(mask);
    let _ = ifioctl(SIOCSIFNETMASK, &mut r);
    let m = u32::from_be_bytes(mask);
    let brd = (u32::from_be_bytes(ip) & m) | !m;
    let mut r = IfReq::new(name);
    r.set_addr(brd.to_be_bytes());
    let _ = ifioctl(SIOCSIFBRDADDR, &mut r);
}

pub fn add_default_route(name: &str, gw: [u8; 4]) {
    let dev = format!("{name}\0");
    let rt = RtEntry {
        pad1: 0,
        dst: SockaddrIn::new([0; 4]),
        gateway: SockaddrIn::new(gw),
        genmask: SockaddrIn::new([0; 4]),
        flags: RTF_UP | RTF_GATEWAY,
        pad2: 0,
        pad3: 0,
        pad4: 0,
        metric: 0,
        dev: dev.as_ptr(),
        mtu: 0,
        window: 0,
        irtt: 0,
    };
    let Ok(fd) = ctl_socket() else { return };
    let res = unsafe { lsys::ioctl(fd, SIOCADDRT, &rt as *const RtEntry as usize) };
    lsys::close(fd);
    match res {
        Ok(_) => {}
        Err(e) if e.0 == 17 => {} // gibt es schon
        Err(e) => println!("lucent-net: Standardroute über {name}: {e}"),
    }
}

/// Paket-Socket, der nur UDP-Pakete an Port 68 durchlässt (klassischer BPF-Filter).
pub fn dhcp_socket(ifindex: i32) -> Result<i32, Errno> {
    let proto = ETH_P_IP.to_be();
    let fd = lsys::socket(lsys::AF_PACKET, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC | lsys::SOCK_NONBLOCK, proto as usize)?;
    let prog = [
        SockFilter { code: 0x30, jt: 0, jf: 0, k: 9 },      // ldb [9]   (Protokoll)
        SockFilter { code: 0x15, jt: 0, jf: 6, k: 17 },     // jeq UDP
        SockFilter { code: 0x28, jt: 0, jf: 0, k: 6 },      // ldh [6]   (Fragment?)
        SockFilter { code: 0x45, jt: 4, jf: 0, k: 0x1fff }, // jset → verwerfen
        SockFilter { code: 0xb1, jt: 0, jf: 0, k: 0 },      // ldxb 4*([0]&0xf)
        SockFilter { code: 0x48, jt: 0, jf: 0, k: 2 },      // ldh [x+2] (Zielport)
        SockFilter { code: 0x15, jt: 0, jf: 1, k: 68 },     // jeq 68
        SockFilter { code: 0x06, jt: 0, jf: 0, k: 0x40000 },
        SockFilter { code: 0x06, jt: 0, jf: 0, k: 0 },
    ];
    let fprog = SockFprog { len: prog.len() as u16, filter: prog.as_ptr() };
    let bytes = unsafe { std::slice::from_raw_parts(&fprog as *const SockFprog as *const u8, std::mem::size_of::<SockFprog>()) };
    if let Err(e) = lsys::setsockopt_bytes(fd, lsys::SOL_SOCKET, SO_ATTACH_FILTER, bytes) {
        lsys::close(fd);
        return Err(e);
    }
    let addr = SockaddrLl { family: lsys::AF_PACKET as u16, protocol: proto, ifindex, hatype: 0, pkttype: 0, halen: 0, addr: [0; 8] };
    if let Err(e) = lsys::bind_raw(fd, &addr) {
        lsys::close(fd);
        return Err(e);
    }
    Ok(fd)
}

pub fn send_broadcast(fd: i32, ifindex: i32, pkt: &[u8]) -> Result<usize, Errno> {
    let addr = SockaddrLl {
        family: lsys::AF_PACKET as u16,
        protocol: ETH_P_IP.to_be(),
        ifindex,
        hatype: 0,
        pkttype: 0,
        halen: 6,
        addr: [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0],
    };
    lsys::sendto_raw(fd, pkt, &addr)
}

fn read_trim(p: &str) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

pub fn carrier(name: &str) -> bool {
    read_trim(&format!("/sys/class/net/{name}/carrier")).as_deref() == Some("1")
}

pub fn fmt_mac(m: [u8; 6]) -> String {
    m.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let v: Vec<u8> = s.split(':').filter_map(|p| u8::from_str_radix(p, 16).ok()).collect();
    v.try_into().ok()
}

/// Alle kabelgebundenen Ethernet-Karten (ohne lo, WLAN und virtuelle Geräte).
pub fn wired() -> Vec<Iface> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir("/sys/class/net") else { return out };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let base = format!("/sys/class/net/{name}");
        // Typ 1 = Ethernet; echte Hardware hat einen "device"-Verweis
        if read_trim(&format!("{base}/type")).as_deref() != Some("1") || !std::path::Path::new(&format!("{base}/device")).exists() {
            continue;
        }
        if std::path::Path::new(&format!("{base}/wireless")).exists() || std::path::Path::new(&format!("{base}/phy80211")).exists() {
            continue;
        }
        if std::env::var("LUCENT_NET_ONLY").is_ok_and(|o| o != name) {
            continue;
        }
        let Some(index) = read_trim(&format!("{base}/ifindex")).and_then(|s| s.parse().ok()) else { continue };
        let Some(mac) = read_trim(&format!("{base}/address")).and_then(|s| parse_mac(&s)) else { continue };
        out.push(Iface { name, index, mac });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

const ETH_P_PAE: u16 = 0x888e;

/// Paket-Socket für EAPOL (WPA-Handshake) auf einer Schnittstelle
pub fn eapol_socket(ifindex: i32) -> Result<i32, Errno> {
    let proto = ETH_P_PAE.to_be();
    let fd = lsys::socket(lsys::AF_PACKET, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC | lsys::SOCK_NONBLOCK, proto as usize)?;
    let addr = SockaddrLl { family: lsys::AF_PACKET as u16, protocol: proto, ifindex, hatype: 0, pkttype: 0, halen: 0, addr: [0; 8] };
    if let Err(e) = lsys::bind_raw(fd, &addr) {
        lsys::close(fd);
        return Err(e);
    }
    Ok(fd)
}

pub fn send_eapol(fd: i32, ifindex: i32, dst: [u8; 6], frame: &[u8]) -> Result<usize, Errno> {
    let mut a = [0u8; 8];
    a[..6].copy_from_slice(&dst);
    let addr = SockaddrLl { family: lsys::AF_PACKET as u16, protocol: ETH_P_PAE.to_be(), ifindex, hatype: 0, pkttype: 0, halen: 6, addr: a };
    lsys::sendto_raw(fd, frame, &addr)
}

/// Alle WLAN-Karten
pub fn wireless() -> Vec<Iface> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir("/sys/class/net") else { return out };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let base = format!("/sys/class/net/{name}");
        if !std::path::Path::new(&format!("{base}/phy80211")).exists() {
            continue;
        }
        if let Ok(only) = std::env::var("LUCENT_NET_ONLY") {
            if only != name {
                continue;
            }
        }
        let Some(index) = read_trim(&format!("{base}/ifindex")).and_then(|s| s.parse().ok()) else { continue };
        let Some(mac) = read_trim(&format!("{base}/address")).and_then(|s| parse_mac(&s)) else { continue };
        out.push(Iface { name, index, mac });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}
