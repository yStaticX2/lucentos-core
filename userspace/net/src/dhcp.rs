//! DHCP-Pakete (RFC 2131/2132) bauen und lesen – samt IPv4- und UDP-Kopf, weil der
//! Dienst über einen Paket-Socket sendet, solange die Schnittstelle noch keine Adresse hat.

pub const DISCOVER: u8 = 1;
pub const OFFER: u8 = 2;
pub const REQUEST: u8 = 3;
pub const ACK: u8 = 5;
pub const NAK: u8 = 6;
pub const RELEASE: u8 = 7;

const MAGIC: [u8; 4] = [99, 130, 83, 99];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reply {
    pub kind: u8,
    pub xid: u32,
    pub yiaddr: [u8; 4],
    pub server: Option<[u8; 4]>,
    pub mask: Option<[u8; 4]>,
    pub router: Option<[u8; 4]>,
    pub dns: Vec<[u8; 4]>,
    pub lease: Option<u32>,
    pub renew: Option<u32>,
    pub chaddr: [u8; 6],
}

pub struct Request<'a> {
    pub kind: u8,
    pub xid: u32,
    pub mac: [u8; 6],
    pub ciaddr: [u8; 4],
    pub requested: Option<[u8; 4]>,
    pub server: Option<[u8; 4]>,
    pub hostname: &'a str,
}

/// Nur der DHCP-Teil (ab BOOTP-Kopf).
pub fn build(r: &Request) -> Vec<u8> {
    let mut p = vec![0u8; 236];
    p[0] = 1; // BOOTREQUEST
    p[1] = 1; // Ethernet
    p[2] = 6;
    p[4..8].copy_from_slice(&r.xid.to_be_bytes());
    if r.ciaddr == [0; 4] {
        p[10] = 0x80; // Antwort bitte als Broadcast – wir haben noch keine Adresse
    }
    p[12..16].copy_from_slice(&r.ciaddr);
    p[28..34].copy_from_slice(&r.mac);
    p.extend_from_slice(&MAGIC);
    p.extend_from_slice(&[53, 1, r.kind]);
    p.extend_from_slice(&[61, 7, 1]);
    p.extend_from_slice(&r.mac);
    if r.kind != RELEASE {
        let name = r.hostname.as_bytes();
        if !name.is_empty() && name.len() < 64 {
            p.extend_from_slice(&[12, name.len() as u8]);
            p.extend_from_slice(name);
        }
        // Gewünscht: Netzmaske, Router, DNS, Domain, Lease, T1, Broadcast
        p.extend_from_slice(&[55, 7, 1, 3, 6, 15, 51, 58, 28]);
    }
    if let Some(ip) = r.requested {
        p.extend_from_slice(&[50, 4]);
        p.extend_from_slice(&ip);
    }
    if let Some(s) = r.server {
        p.extend_from_slice(&[54, 4]);
        p.extend_from_slice(&s);
    }
    p.push(255);
    // Manche alten Server erwarten mindestens 300 Byte.
    if p.len() < 300 {
        p.resize(300, 0);
    }
    p
}

fn checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    for c in data.chunks(2) {
        let w = if c.len() == 2 { u16::from_be_bytes([c[0], c[1]]) } else { (c[0] as u16) << 8 };
        sum += w as u32;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// IPv4- und UDP-Kopf (Port 68 → 67) um eine DHCP-Nachricht legen.
pub fn wrap(src: [u8; 4], dst: [u8; 4], payload: &[u8]) -> Vec<u8> {
    let total = 20 + 8 + payload.len();
    let mut p = Vec::with_capacity(total);
    p.extend_from_slice(&[0x45, 0x10]);
    p.extend_from_slice(&(total as u16).to_be_bytes());
    p.extend_from_slice(&[0, 0, 0, 0, 64, 17, 0, 0]);
    p.extend_from_slice(&src);
    p.extend_from_slice(&dst);
    let c = checksum(&p[..20]);
    p[10..12].copy_from_slice(&c.to_be_bytes());
    p.extend_from_slice(&68u16.to_be_bytes());
    p.extend_from_slice(&67u16.to_be_bytes());
    p.extend_from_slice(&((8 + payload.len()) as u16).to_be_bytes());
    p.extend_from_slice(&[0, 0]); // UDP-Prüfsumme ist bei IPv4 freiwillig
    p.extend_from_slice(payload);
    p
}

/// IPv4/UDP-Paket prüfen und die DHCP-Antwort darin lesen.
pub fn parse_ip(pkt: &[u8]) -> Option<Reply> {
    if pkt.len() < 28 || pkt[0] >> 4 != 4 || pkt[9] != 17 {
        return None;
    }
    let ihl = (pkt[0] & 0xf) as usize * 4;
    let udp = pkt.get(ihl..)?;
    if udp.len() < 8 || u16::from_be_bytes([udp[2], udp[3]]) != 68 {
        return None;
    }
    let len = (u16::from_be_bytes([udp[4], udp[5]]) as usize).min(udp.len());
    parse(udp.get(8..len)?)
}

pub fn parse(p: &[u8]) -> Option<Reply> {
    if p.len() < 240 || p[0] != 2 || p[236..240] != MAGIC {
        return None;
    }
    let mut r = Reply {
        xid: u32::from_be_bytes(p[4..8].try_into().ok()?),
        yiaddr: p[16..20].try_into().ok()?,
        chaddr: p[28..34].try_into().ok()?,
        ..Default::default()
    };
    let ip4 = |v: &[u8]| -> Option<[u8; 4]> { v.get(..4)?.try_into().ok() };
    let mut i = 240;
    while i < p.len() {
        let code = p[i];
        if code == 255 {
            break;
        }
        if code == 0 {
            i += 1;
            continue;
        }
        let len = *p.get(i + 1)? as usize;
        let v = p.get(i + 2..i + 2 + len)?;
        match code {
            53 => r.kind = *v.first()?,
            1 => r.mask = ip4(v),
            3 => r.router = ip4(v),
            6 => r.dns = v.chunks_exact(4).filter_map(|c| c.try_into().ok()).collect(),
            51 => r.lease = v.get(..4).map(|b| u32::from_be_bytes(b.try_into().unwrap())),
            58 => r.renew = v.get(..4).map(|b| u32::from_be_bytes(b.try_into().unwrap())),
            54 => r.server = ip4(v),
            _ => {}
        }
        i += 2 + len;
    }
    if r.kind == 0 {
        return None;
    }
    Some(r)
}

pub fn fmt_ip(ip: [u8; 4]) -> String {
    format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3])
}

pub fn prefix_len(mask: [u8; 4]) -> u32 {
    u32::from_be_bytes(mask).count_ones()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hin_und_zurueck() {
        let mac = [0x52, 0x54, 0, 0x12, 0x34, 0x56];
        let req = build(&Request { kind: DISCOVER, xid: 0xdeadbeef, mac, ciaddr: [0; 4], requested: None, server: None, hostname: "lucentos" });
        assert!(req.len() >= 300);
        let pkt = wrap([0; 4], [255; 4], &req);
        assert_eq!(checksum(&pkt[..20]), 0, "IP-Prüfsumme muss aufgehen");

        // Antwort eines Servers nachbauen: Anfrage umdrehen und Optionen setzen
        let mut ans = req.clone();
        ans[0] = 2;
        ans[16..20].copy_from_slice(&[10, 0, 2, 15]);
        ans.truncate(240);
        ans.extend_from_slice(&[53, 1, OFFER, 1, 4, 255, 255, 255, 0, 3, 4, 10, 0, 2, 2, 6, 8, 10, 0, 2, 3, 1, 1, 1, 1, 51, 4, 0, 0, 0x0e, 0x10, 54, 4, 10, 0, 2, 2, 255]);
        let mut ip = wrap([10, 0, 2, 2], [255; 4], &ans);
        ip[20..22].copy_from_slice(&67u16.to_be_bytes());
        ip[22..24].copy_from_slice(&68u16.to_be_bytes());
        let r = parse_ip(&ip).expect("Antwort lesbar");
        assert_eq!(r.kind, OFFER);
        assert_eq!(r.xid, 0xdeadbeef);
        assert_eq!(r.chaddr, mac);
        assert_eq!(fmt_ip(r.yiaddr), "10.0.2.15");
        assert_eq!(r.router, Some([10, 0, 2, 2]));
        assert_eq!(r.dns, vec![[10, 0, 2, 3], [1, 1, 1, 1]]);
        assert_eq!(r.lease, Some(3600));
        assert_eq!(prefix_len(r.mask.unwrap()), 24);
    }
}
