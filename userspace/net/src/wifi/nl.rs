#![allow(dead_code)]
//! Generic Netlink und nl80211: Nachrichten bauen und zerlegen.

use lsys::Errno;

pub const NLM_F_REQUEST: u16 = 1;
pub const NLM_F_ACK: u16 = 4;
pub const NLM_F_DUMP: u16 = 0x300;
const NLMSG_ERROR: u16 = 2;
const NLMSG_DONE: u16 = 3;
const NETLINK_GENERIC: usize = 16;
const SOL_NETLINK: usize = 270;
const NETLINK_ADD_MEMBERSHIP: usize = 1;
const NETLINK_EXT_ACK: usize = 11;
const GENL_ID_CTRL: u16 = 0x10;
const CTRL_CMD_GETFAMILY: u8 = 3;
const CTRL_ATTR_FAMILY_ID: u16 = 1;
const CTRL_ATTR_FAMILY_NAME: u16 = 2;
const CTRL_ATTR_MCAST_GROUPS: u16 = 7;

// nl80211-Befehle
pub const CMD_GET_INTERFACE: u8 = 5;
pub const CMD_SET_KEY: u8 = 10;
pub const CMD_NEW_KEY: u8 = 11;
pub const CMD_GET_STATION: u8 = 17;
pub const CMD_SET_STATION: u8 = 18;
pub const CMD_REQ_SET_REG: u8 = 27;
pub const CMD_GET_REG: u8 = 31;
pub const CMD_GET_SCAN: u8 = 32;
pub const CMD_TRIGGER_SCAN: u8 = 33;
pub const CMD_NEW_SCAN_RESULTS: u8 = 34;
pub const CMD_SCAN_ABORTED: u8 = 35;
pub const CMD_AUTHENTICATE: u8 = 37;
pub const CMD_ASSOCIATE: u8 = 38;
pub const CMD_DEAUTHENTICATE: u8 = 39;
pub const CMD_CONNECT: u8 = 46;
pub const CMD_DISCONNECT: u8 = 48;
pub const CMD_SET_POWER_SAVE: u8 = 61;

// nl80211-Attribute
pub const ATTR_WIPHY: u16 = 1;
pub const ATTR_IFINDEX: u16 = 3;
pub const ATTR_IFNAME: u16 = 4;
pub const ATTR_IFTYPE: u16 = 5;
pub const ATTR_MAC: u16 = 6;
pub const ATTR_KEY_DATA: u16 = 7;
pub const ATTR_KEY_IDX: u16 = 8;
pub const ATTR_KEY_CIPHER: u16 = 9;
pub const ATTR_KEY_SEQ: u16 = 10;
pub const ATTR_STA_INFO: u16 = 21;
pub const ATTR_REG_ALPHA2: u16 = 33;
pub const ATTR_WIPHY_FREQ: u16 = 38;
pub const ATTR_IE: u16 = 42;
pub const ATTR_SCAN_SSIDS: u16 = 45;
pub const ATTR_BSS: u16 = 47;
pub const ATTR_SSID: u16 = 52;
pub const ATTR_AUTH_TYPE: u16 = 53;
pub const ATTR_REASON_CODE: u16 = 54;
pub const ATTR_KEY_TYPE: u16 = 55;
pub const ATTR_STA_FLAGS2: u16 = 67;
pub const ATTR_CONTROL_PORT: u16 = 68;
pub const ATTR_PRIVACY: u16 = 70;
pub const ATTR_DISCONNECTED_BY_AP: u16 = 71;
pub const ATTR_STATUS_CODE: u16 = 72;
pub const ATTR_CIPHER_SUITES_PAIRWISE: u16 = 73;
pub const ATTR_CIPHER_SUITE_GROUP: u16 = 74;
pub const ATTR_WPA_VERSIONS: u16 = 75;
pub const ATTR_AKM_SUITES: u16 = 76;
pub const ATTR_TIMED_OUT: u16 = 65;
pub const ATTR_FRAME: u16 = 51;
pub const ATTR_USE_MFP: u16 = 66;
pub const ATTR_AUTH_DATA: u16 = 156;
pub const ATTR_PS_STATE: u16 = 93;

// BSS (verschachtelt in ATTR_BSS)
pub const BSS_BSSID: u16 = 1;
pub const BSS_FREQUENCY: u16 = 2;
pub const BSS_CAPABILITY: u16 = 5;
pub const BSS_IES: u16 = 6;
pub const BSS_SIGNAL_MBM: u16 = 7;
pub const BSS_STATUS: u16 = 9;
pub const BSS_BEACON_IES: u16 = 11;

pub const NLA_F_NESTED: u16 = 0x8000;

/// Eine Netlink-Nachricht im Aufbau (Kopf wird beim Senden ergänzt)
pub struct Msg {
    ty: u16,
    flags: u16,
    body: Vec<u8>,
    nests: Vec<usize>,
}

impl Msg {
    pub fn genl(family: u16, cmd: u8, flags: u16) -> Msg {
        Msg { ty: family, flags, body: vec![cmd, 1, 0, 0], nests: Vec::new() }
    }
    pub fn body(&self) -> &[u8] {
        &self.body
    }
    pub fn put(&mut self, ty: u16, data: &[u8]) -> &mut Self {
        let len = 4 + data.len();
        self.body.extend_from_slice(&(len as u16).to_ne_bytes());
        self.body.extend_from_slice(&ty.to_ne_bytes());
        self.body.extend_from_slice(data);
        while self.body.len() % 4 != 0 {
            self.body.push(0);
        }
        self
    }
    pub fn u32(&mut self, ty: u16, v: u32) -> &mut Self {
        self.put(ty, &v.to_ne_bytes())
    }
    pub fn u16(&mut self, ty: u16, v: u16) -> &mut Self {
        self.put(ty, &v.to_ne_bytes())
    }
    pub fn u8(&mut self, ty: u16, v: u8) -> &mut Self {
        self.put(ty, &[v])
    }
    pub fn flag(&mut self, ty: u16) -> &mut Self {
        self.put(ty, &[])
    }
    pub fn begin(&mut self, ty: u16) -> &mut Self {
        self.nests.push(self.body.len());
        self.put(ty | NLA_F_NESTED, &[])
    }
    pub fn end(&mut self) -> &mut Self {
        if let Some(at) = self.nests.pop() {
            let len = (self.body.len() - at) as u16;
            self.body[at..at + 2].copy_from_slice(&len.to_ne_bytes());
        }
        self
    }
}

/// Attribute einer Nachricht (Typ ohne Flags, Inhalt)
pub fn attrs(mut b: &[u8]) -> Vec<(u16, &[u8])> {
    let mut out = Vec::new();
    while b.len() >= 4 {
        let len = u16::from_ne_bytes([b[0], b[1]]) as usize;
        let ty = u16::from_ne_bytes([b[2], b[3]]) & 0x3fff;
        if len < 4 || len > b.len() {
            break;
        }
        out.push((ty, &b[4..len]));
        let step = (len + 3) & !3;
        b = &b[step.min(b.len())..];
    }
    out
}

pub fn get<'a>(a: &[(u16, &'a [u8])], ty: u16) -> Option<&'a [u8]> {
    a.iter().find(|x| x.0 == ty).map(|x| x.1)
}

pub fn get_u32(a: &[(u16, &[u8])], ty: u16) -> Option<u32> {
    get(a, ty).filter(|d| d.len() >= 4).map(|d| u32::from_ne_bytes(d[..4].try_into().unwrap()))
}

pub fn get_u16(a: &[(u16, &[u8])], ty: u16) -> Option<u16> {
    get(a, ty).filter(|d| d.len() >= 2).map(|d| u16::from_ne_bytes(d[..2].try_into().unwrap()))
}

/// Empfangene Generic-Netlink-Nachricht
pub struct Reply {
    pub cmd: u8,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn attrs(&self) -> Vec<(u16, &[u8])> {
        attrs(&self.body)
    }
}

pub struct Genl {
    pub fd: i32,
    seq: u32,
    pub family: u16,
    groups: Vec<(String, u32)>,
}

impl Genl {
    /// Verbindung zu einer Generic-Netlink-Familie (z. B. „nl80211“)
    pub fn open(name: &str) -> Result<Genl, String> {
        let fd = lsys::socket(lsys::AF_NETLINK, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC, NETLINK_GENERIC).map_err(|e| e.to_string())?;
        let _ = lsys::bind_netlink(fd, 0);
        let _ = lsys::setsockopt_int(fd, SOL_NETLINK, NETLINK_EXT_ACK, 1);
        let _ = lsys::setsockopt_int(fd, lsys::SOL_SOCKET, 8, 1 << 20); // SO_RCVBUF
        let mut g = Genl { fd, seq: 1, family: GENL_ID_CTRL, groups: Vec::new() };
        let mut m = Msg::genl(GENL_ID_CTRL, CTRL_CMD_GETFAMILY, NLM_F_REQUEST);
        let mut n = name.as_bytes().to_vec();
        n.push(0);
        m.put(CTRL_ATTR_FAMILY_NAME, &n);
        let r = g.request(&m)?;
        let r = r.first().ok_or("keine Antwort")?;
        let a = r.attrs();
        g.family = get_u16(&a, CTRL_ATTR_FAMILY_ID).ok_or(format!("{name} gibt es nicht (Kernel ohne WLAN?)"))?;
        if let Some(gs) = get(&a, CTRL_ATTR_MCAST_GROUPS) {
            for (_, grp) in attrs(gs) {
                let ga = attrs(grp);
                let gname = get(&ga, 1).map(|n| String::from_utf8_lossy(n).trim_end_matches('\0').to_string()).unwrap_or_default();
                if let Some(id) = get_u32(&ga, 2) {
                    g.groups.push((gname, id));
                }
            }
        }
        Ok(g)
    }

    /// Multicast-Gruppe abonnieren (für nl80211: „scan“, „mlme“)
    pub fn join(&self, group: &str) -> bool {
        match self.groups.iter().find(|g| g.0 == group) {
            Some((_, id)) => lsys::setsockopt_int(self.fd, SOL_NETLINK, NETLINK_ADD_MEMBERSHIP, *id as i32).is_ok(),
            None => false,
        }
    }

    fn send(&mut self, m: &Msg) -> Result<u32, String> {
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        let len = 16 + m.body.len();
        let mut buf = Vec::with_capacity(len);
        buf.extend_from_slice(&(len as u32).to_ne_bytes());
        buf.extend_from_slice(&m.ty.to_ne_bytes());
        buf.extend_from_slice(&m.flags.to_ne_bytes());
        buf.extend_from_slice(&seq.to_ne_bytes());
        buf.extend_from_slice(&0u32.to_ne_bytes());
        buf.extend_from_slice(&m.body);
        lsys::write(self.fd, &buf).map_err(|e| e.to_string())?;
        Ok(seq)
    }

    /// Anfrage senden und Antworten bis zum Ende einsammeln. Ereignisse, die dazwischen
    /// eintreffen (seq 0), landen in `events`.
    pub fn request_ev(&mut self, m: &Msg, events: &mut Vec<Reply>) -> Result<Vec<Reply>, String> {
        let dump = m.flags & NLM_F_DUMP == NLM_F_DUMP;
        let mut m2 = Msg { ty: m.ty, flags: m.flags | NLM_F_ACK, body: m.body.clone(), nests: Vec::new() };
        if dump {
            m2.flags = m.flags;
        }
        let seq = self.send(&m2)?;
        let mut out = Vec::new();
        let mut buf = vec![0u8; 1 << 17];
        loop {
            let mut p = [lsys::PollFd::new(self.fd)];
            let _ = lsys::poll(&mut p, 5000);
            if !p[0].readable() {
                return Err("Kernel antwortet nicht".into());
            }
            let n = lsys::read(self.fd, &mut buf).map_err(|e| e.to_string())?;
            let mut b = &buf[..n];
            while b.len() >= 16 {
                let len = u32::from_ne_bytes(b[0..4].try_into().unwrap()) as usize;
                let ty = u16::from_ne_bytes([b[4], b[5]]);
                let mseq = u32::from_ne_bytes(b[8..12].try_into().unwrap());
                if len < 16 || len > b.len() {
                    break;
                }
                let payload = &b[16..len];
                if mseq != seq {
                    if mseq == 0 && ty == self.family && payload.len() >= 4 {
                        events.push(Reply { cmd: payload[0], body: payload[4..].to_vec() });
                    }
                } else if ty == NLMSG_ERROR {
                    let err = i32::from_ne_bytes(payload[0..4].try_into().unwrap());
                    if err != 0 {
                        return Err(Errno(-err).to_string());
                    }
                    return Ok(out);
                } else if ty == NLMSG_DONE {
                    return Ok(out);
                } else if payload.len() >= 4 {
                    out.push(Reply { cmd: payload[0], body: payload[4..].to_vec() });
                    if !dump {
                        // Antwort kommt vor dem ACK; weiterlesen bis zum ACK
                    }
                }
                b = &b[((len + 3) & !3).min(b.len())..];
            }
        }
    }

    pub fn request(&mut self, m: &Msg) -> Result<Vec<Reply>, String> {
        let mut ev = Vec::new();
        self.request_ev(m, &mut ev)
    }

    /// Ereignisse lesen, ohne zu warten
    pub fn events(&mut self) -> Vec<Reply> {
        let mut out = Vec::new();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let mut p = [lsys::PollFd::new(self.fd)];
            let _ = lsys::poll(&mut p, 0);
            if !p[0].readable() {
                break;
            }
            let Ok(n) = lsys::read(self.fd, &mut buf) else { break };
            let mut b = &buf[..n];
            while b.len() >= 16 {
                let len = u32::from_ne_bytes(b[0..4].try_into().unwrap()) as usize;
                let ty = u16::from_ne_bytes([b[4], b[5]]);
                if len < 16 || len > b.len() {
                    break;
                }
                let payload = &b[16..len];
                if ty == self.family && payload.len() >= 4 {
                    out.push(Reply { cmd: payload[0], body: payload[4..].to_vec() });
                }
                b = &b[((len + 3) & !3).min(b.len())..];
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verschachtelt() {
        let mut m = Msg::genl(30, 1, 0);
        m.u32(3, 7).begin(45).put(1, b"").end().put(52, b"abc");
        let a = attrs(&m.body[4..]);
        assert_eq!(get_u32(&a, 3), Some(7));
        let n = attrs(get(&a, 45).unwrap());
        assert_eq!(n.len(), 1);
        assert_eq!(get(&a, 52), Some(&b"abc"[..]));
    }
}
