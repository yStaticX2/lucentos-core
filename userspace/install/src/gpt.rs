//! GUID-Partitionstabelle neu anlegen (UEFI-Spezifikation, Kapitel 5).

pub const TYPE_ESP: &str = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B";
pub const TYPE_LINUX: &str = "0FC63DAF-8483-4772-8E79-3D69D8477DE4";

/// CRC-32 (IEEE)
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// GUID-Text → 16 Bytes im GPT-Format (erste drei Felder little-endian)
pub fn guid(s: &str) -> [u8; 16] {
    let h: Vec<u8> = s.split('-').flat_map(|p| (0..p.len()).step_by(2).map(move |i| u8::from_str_radix(&p[i..i + 2], 16).unwrap())).collect();
    let mut g = [0u8; 16];
    g[0..4].copy_from_slice(&[h[3], h[2], h[1], h[0]]);
    g[4..6].copy_from_slice(&[h[5], h[4]]);
    g[6..8].copy_from_slice(&[h[7], h[6]]);
    g[8..16].copy_from_slice(&h[8..16]);
    g
}

/// Zufällige GUID (Version 4)
pub fn random_guid() -> [u8; 16] {
    let mut g = [0u8; 16];
    lucent_crypto::random(&mut g);
    g[7] = (g[7] & 0x0f) | 0x40; // Version im dritten Feld (little-endian: Byte 7 ist das höhere)
    g[8] = (g[8] & 0x3f) | 0x80;
    g
}

pub struct Part {
    pub type_guid: [u8; 16],
    pub guid: [u8; 16],
    pub first: u64,
    pub last: u64,
    pub name: String,
}

/// Fertige Tabelle: (Position in Bytes, Daten) – zuerst Sicherung, dann primär schreiben
pub struct Table {
    pub writes: Vec<(u64, Vec<u8>)>,
}

const ENTRIES: usize = 128;
const ESIZE: usize = 128;

/// Tabelle für eine Platte mit `sectors` Sektoren zu `ss` Bytes
pub fn build(ss: u64, sectors: u64, disk_guid: [u8; 16], parts: &[Part]) -> Table {
    let entry_bytes = ENTRIES * ESIZE;
    let entry_sectors = (entry_bytes as u64).div_ceil(ss);
    let mut entries = vec![0u8; entry_bytes];
    for (i, p) in parts.iter().enumerate() {
        let o = i * ESIZE;
        entries[o..o + 16].copy_from_slice(&p.type_guid);
        entries[o + 16..o + 32].copy_from_slice(&p.guid);
        entries[o + 32..o + 40].copy_from_slice(&p.first.to_le_bytes());
        entries[o + 40..o + 48].copy_from_slice(&p.last.to_le_bytes());
        for (k, u) in p.name.encode_utf16().take(36).enumerate() {
            entries[o + 56 + 2 * k..o + 58 + 2 * k].copy_from_slice(&u.to_le_bytes());
        }
    }
    let ecrc = crc32(&entries);
    let last_usable = sectors - 2 - entry_sectors;
    let first_usable = 2 + entry_sectors;
    let header = |my: u64, alt: u64, elba: u64| {
        let mut h = vec![0u8; ss as usize];
        h[0..8].copy_from_slice(b"EFI PART");
        h[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        h[12..16].copy_from_slice(&92u32.to_le_bytes());
        h[24..32].copy_from_slice(&my.to_le_bytes());
        h[32..40].copy_from_slice(&alt.to_le_bytes());
        h[40..48].copy_from_slice(&first_usable.to_le_bytes());
        h[48..56].copy_from_slice(&last_usable.to_le_bytes());
        h[56..72].copy_from_slice(&disk_guid);
        h[72..80].copy_from_slice(&elba.to_le_bytes());
        h[80..84].copy_from_slice(&(ENTRIES as u32).to_le_bytes());
        h[84..88].copy_from_slice(&(ESIZE as u32).to_le_bytes());
        h[88..92].copy_from_slice(&ecrc.to_le_bytes());
        let c = crc32(&h[..92]);
        h[16..20].copy_from_slice(&c.to_le_bytes());
        h
    };
    let primary = header(1, sectors - 1, 2);
    let backup = header(sectors - 1, 1, sectors - 1 - entry_sectors);
    // Schutz-MBR: eine Partition vom Typ 0xEE über die ganze Platte
    let mut mbr = vec![0u8; ss as usize];
    let p = 446;
    mbr[p + 1..p + 4].copy_from_slice(&[0x00, 0x02, 0x00]);
    mbr[p + 4] = 0xee;
    mbr[p + 5..p + 8].copy_from_slice(&[0xff, 0xff, 0xff]);
    mbr[p + 8..p + 12].copy_from_slice(&1u32.to_le_bytes());
    mbr[p + 12..p + 16].copy_from_slice(&((sectors - 1).min(u32::MAX as u64) as u32).to_le_bytes());
    mbr[510] = 0x55;
    mbr[511] = 0xaa;
    Table {
        writes: vec![
            ((sectors - 1 - entry_sectors) * ss, entries.clone()),
            ((sectors - 1) * ss, backup),
            (2 * ss, entries),
            (ss, primary),
            (0, mbr),
        ],
    }
}

/// Erster und letzter nutzbarer Sektor
pub fn usable(ss: u64, sectors: u64) -> (u64, u64) {
    let es = ((ENTRIES * ESIZE) as u64).div_ceil(ss);
    (2 + es, sectors - 2 - es)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guid_format() {
        // Typ der EFI-Systempartition, wie er auf der Platte steht
        assert_eq!(guid(TYPE_ESP), [0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b]);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn tabelle() {
        let t = build(512, 1 << 21, [1; 16], &[Part { type_guid: guid(TYPE_ESP), guid: [2; 16], first: 2048, last: 4095, name: "LucentOS".into() }]);
        let (_, hdr) = t.writes.iter().find(|w| w.0 == 512).unwrap();
        assert_eq!(&hdr[0..8], b"EFI PART");
        let mut h = hdr[..92].to_vec();
        let c = u32::from_le_bytes(h[16..20].try_into().unwrap());
        h[16..20].fill(0);
        assert_eq!(crc32(&h), c);
    }
}
