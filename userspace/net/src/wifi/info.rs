//! `lucent-net wlan info`: wie gut die Funkverbindung wirklich ist. Liest nur, braucht kein root.

use super::nl::{self, Genl, Msg};
use crate::iface;

/// Datenrate aus NL80211_RATE_INFO: (Mbit/s, Kanalbreite)
fn rate(b: &[u8]) -> Option<(f32, u32)> {
    let a = nl::attrs(b);
    // BITRATE32, sonst das ältere 16-Bit-Feld; Einheit 100 kbit/s
    let r = nl::get_u32(&a, 5).or(nl::get_u16(&a, 1).map(u32::from))?;
    let width = [(18, 320), (10, 160), (9, 160), (8, 80), (3, 40)].iter().find(|w| nl::get(&a, w.0).is_some()).map_or(20, |w| w.1);
    Some((r as f32 / 10.0, width))
}

/// NL80211_ATTR_STA_INFO in Worten
fn station(b: &[u8]) -> String {
    let a = nl::attrs(b);
    let n = |t| nl::get_u32(&a, t).unwrap_or(0);
    let mut s = String::new();
    if let Some(v) = nl::get(&a, 7).and_then(|d| d.first()) {
        s.push_str(&format!("Signal: {} dBm\n", *v as i8));
    }
    for (name, t) in [("Senden", 8), ("Empfangen", 14)] {
        if let Some((r, w)) = nl::get(&a, t).and_then(rate) {
            s.push_str(&format!("{name}: {r:.0} Mbit/s, Kanalbreite {w} MHz\n"));
        }
    }
    s.push_str(&format!("Pakete gesendet {}, wiederholt {}, verloren {}, Funkfeuer verpasst {}\n", n(10), n(11), n(12), n(18)));
    s
}

fn read(p: String) -> String {
    std::fs::read_to_string(p).map(|t| t.trim().to_string()).unwrap_or_else(|_| "?".into())
}

pub fn text() -> String {
    let mut s = String::new();
    let mut g = match Genl::open("nl80211") {
        Ok(g) => g,
        Err(e) => return format!("Kein WLAN: {e}\n"),
    };
    let land = g.request(&Msg::genl(g.family, nl::CMD_GET_REG, nl::NLM_F_REQUEST)).ok().and_then(|r| nl::get(&r.first()?.attrs(), nl::ATTR_REG_ALPHA2).map(|c| String::from_utf8_lossy(c).trim_end_matches('\0').to_string()));
    s.push_str(&format!("Land: {}\n", land.unwrap_or_else(|| "?".into())));
    for i in iface::wireless() {
        let dev = format!("/sys/class/net/{}/device", i.name);
        let driver = std::fs::read_link(format!("{dev}/driver")).ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| "?".into());
        s.push_str(&format!("Karte: {}, Treiber {driver}, Chip {}:{}, L1-Schlaf {}\n", i.name, read(format!("{dev}/vendor")), read(format!("{dev}/device")), read(format!("{dev}/link/l1_aspm"))));
        let mut m = Msg::genl(g.family, nl::CMD_GET_STATION, nl::NLM_F_REQUEST | nl::NLM_F_DUMP);
        m.u32(nl::ATTR_IFINDEX, i.index as u32);
        for r in g.request(&m).unwrap_or_default() {
            if let Some(b) = nl::get(&r.attrs(), nl::ATTR_STA_INFO) {
                s.push_str(&station(b));
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn funkdaten_lesen() {
        let mut m = Msg::genl(0, 0, 0);
        m.u8(7, -61i8 as u8).u32(10, 900).u32(11, 40);
        m.begin(8).u32(5, 12010).flag(8).end();
        m.begin(14).u16(1, 1300).flag(3).end();
        let t = station(&m.body()[4..]);
        assert!(t.contains("Signal: -61 dBm"));
        assert!(t.contains("Senden: 1201 Mbit/s, Kanalbreite 80 MHz"));
        assert!(t.contains("Empfangen: 130 Mbit/s, Kanalbreite 40 MHz"));
        assert!(t.contains("gesendet 900, wiederholt 40, verloren 0"));
    }
}
