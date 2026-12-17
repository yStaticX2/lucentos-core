//! Leeres FAT32-Dateisystem anlegen (Microsoft FAT-Spezifikation). Dateien kopiert danach
//! der Kernel hinein (vfat einhängen) – hier geht es nur um Bootsektor, FSInfo und FAT.

/// Alle Schreibvorgänge (Position relativ zum Partitionsanfang, Daten)
pub fn format(ss: u32, sectors: u64, hidden: u64, label: &str, volume_id: u32) -> Result<Vec<(u64, Vec<u8>)>, String> {
    let sectors = u32::try_from(sectors).map_err(|_| "Partition zu groß für FAT32")?;
    // Cluster von 4 KiB (bei 4K-Sektoren: ein Sektor)
    let spc = (4096 / ss).max(1);
    let reserved = 32u32;
    let mut fatsz = 1u32;
    for _ in 0..4 {
        let data = sectors - reserved - 2 * fatsz;
        let clusters = data / spc;
        fatsz = ((clusters as u64 + 2) * 4).div_ceil(ss as u64) as u32;
    }
    let clusters = (sectors - reserved - 2 * fatsz) / spc;
    if clusters < 65525 {
        return Err("Partition zu klein für FAT32".into());
    }
    let b = ss as usize;
    let mut boot = vec![0u8; b];
    boot[0..3].copy_from_slice(&[0xEB, 0x58, 0x90]);
    boot[3..11].copy_from_slice(b"MSWIN4.1");
    boot[11..13].copy_from_slice(&(ss as u16).to_le_bytes());
    boot[13] = spc as u8;
    boot[14..16].copy_from_slice(&(reserved as u16).to_le_bytes());
    boot[16] = 2;
    boot[21] = 0xF8;
    boot[24..26].copy_from_slice(&63u16.to_le_bytes());
    boot[26..28].copy_from_slice(&255u16.to_le_bytes());
    boot[28..32].copy_from_slice(&(hidden.min(u32::MAX as u64) as u32).to_le_bytes());
    boot[32..36].copy_from_slice(&sectors.to_le_bytes());
    boot[36..40].copy_from_slice(&fatsz.to_le_bytes());
    boot[44..48].copy_from_slice(&2u32.to_le_bytes()); // Wurzelverzeichnis in Cluster 2
    boot[48..50].copy_from_slice(&1u16.to_le_bytes()); // FSInfo
    boot[50..52].copy_from_slice(&6u16.to_le_bytes()); // Sicherungskopie
    boot[64] = 0x80;
    boot[66] = 0x29;
    boot[67..71].copy_from_slice(&volume_id.to_le_bytes());
    let mut l = [b' '; 11];
    for (i, c) in label.bytes().take(11).enumerate() {
        l[i] = c.to_ascii_uppercase();
    }
    boot[71..82].copy_from_slice(&l);
    boot[82..90].copy_from_slice(b"FAT32   ");
    boot[b - 2] = 0x55;
    boot[b - 1] = 0xAA;

    let mut info = vec![0u8; b];
    info[0..4].copy_from_slice(&0x4161_5252u32.to_le_bytes());
    info[484..488].copy_from_slice(&0x6141_7272u32.to_le_bytes());
    info[488..492].copy_from_slice(&(clusters - 1).to_le_bytes());
    info[492..496].copy_from_slice(&3u32.to_le_bytes());
    info[508..512].copy_from_slice(&0xAA55_0000u32.to_le_bytes());

    let ssu = ss as u64;
    let mut w = vec![(0, vec![0u8; reserved as usize * b])];
    w.push((0, boot.clone()));
    w.push((ssu, info.clone()));
    w.push((6 * ssu, boot));
    w.push((7 * ssu, info));
    // Beide FATs: alles frei bis auf die ersten drei Einträge (Cluster 2 = Wurzel, Ende)
    let mut fat = vec![0u8; fatsz as usize * b];
    fat[0..4].copy_from_slice(&0x0FFF_FFF8u32.to_le_bytes());
    fat[4..8].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes());
    fat[8..12].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes());
    let fat_at = reserved as u64 * ssu;
    w.push((fat_at, fat.clone()));
    w.push((fat_at + fatsz as u64 * ssu, fat));
    // Wurzelverzeichnis leeren
    let data_at = fat_at + 2 * fatsz as u64 * ssu;
    w.push((data_at, vec![0u8; spc as usize * b]));
    Ok(w)
}

#[cfg(test)]
mod tests {
    #[test]
    fn groesse() {
        // 512 MiB: genug Cluster für FAT32, Prüfzeichen an der richtigen Stelle
        let w = super::format(512, 1 << 20, 2048, "LucentOS", 1).unwrap();
        let boot = &w[1].1;
        assert_eq!(&boot[510..512], &[0x55, 0xAA]);
        let fatsz = u32::from_le_bytes(boot[36..40].try_into().unwrap());
        let clusters = ((1u32 << 20) - 32 - 2 * fatsz) / 8;
        assert!((clusters as u64 + 2) * 4 <= fatsz as u64 * 512);
        assert!(super::format(512, 60_000, 0, "x", 1).is_err());
    }
}
