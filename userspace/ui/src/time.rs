//! Ortszeit ohne libc: liest /etc/localtime (TZif) selbst und rechnet Kalenderdaten aus.

/// Versatz, wenn /etc/localtime fehlt (Browser-Vorschau: vom Browser gemeldet)
pub static FALLBACK_OFFSET: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// Uhr für Animationen in Apps (ms seit dem Start). Im Browser stellt sie die Vorschau.
#[cfg(not(target_arch = "wasm32"))]
pub fn ticks() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

#[cfg(target_arch = "wasm32")]
pub static TICKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(target_arch = "wasm32")]
pub fn ticks() -> u64 {
    TICKS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Sekunden seit 1970. Die Vorschau im Browser zeigt immer denselben Abend.
pub fn now_unix() -> i64 {
    #[cfg(target_arch = "wasm32")]
    return 1_797_883_200;
    #[cfg(not(target_arch = "wasm32"))]
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub struct Zone {
    /// (ab Unix-Zeit, Versatz in Sekunden)
    transitions: Vec<(i64, i32)>,
    default_offset: i32,
}

impl Zone {
    pub fn load() -> Zone {
        std::fs::read("/etc/localtime")
            .ok()
            .and_then(|d| Zone::parse(&d))
            .unwrap_or(Zone { transitions: Vec::new(), default_offset: FALLBACK_OFFSET.load(std::sync::atomic::Ordering::Relaxed) })
    }

    pub fn parse(d: &[u8]) -> Option<Zone> {
        if d.get(0..4)? != b"TZif" {
            return None;
        }
        let be32 = |o: usize| -> Option<i32> { Some(i32::from_be_bytes(d.get(o..o + 4)?.try_into().ok()?)) };
        let header = |o: usize| -> Option<[usize; 6]> {
            let mut c = [0usize; 6];
            for (i, v) in c.iter_mut().enumerate() {
                *v = be32(o + 20 + i * 4)? as usize;
            }
            Some(c) // isutcnt, isstdcnt, leapcnt, timecnt, typecnt, charcnt
        };
        let version = *d.get(4)?;
        let h1 = header(0)?;
        let v1_len = h1[3] * 5 + h1[4] * 6 + h1[5] + h1[2] * 8 + h1[1] + h1[0];
        // Version 2+: 64-Bit-Teil nach dem 32-Bit-Teil verwenden.
        let (base, h, tsize) = if version >= b'2' {
            let o = 44 + v1_len;
            (o, header(o)?, 8usize)
        } else {
            (0, h1, 4usize)
        };
        let timecnt = h[3];
        let typecnt = h[4];
        let mut p = base + 44;
        let times: Vec<i64> = (0..timecnt)
            .map(|i| {
                let o = p + i * tsize;
                if tsize == 8 {
                    i64::from_be_bytes(d[o..o + 8].try_into().unwrap_or([0; 8]))
                } else {
                    i32::from_be_bytes(d[o..o + 4].try_into().unwrap_or([0; 4])) as i64
                }
            })
            .collect();
        p += timecnt * tsize;
        let idx: Vec<u8> = d.get(p..p + timecnt)?.to_vec();
        p += timecnt;
        let offsets: Vec<i32> = (0..typecnt).map(|i| be32(p + i * 6).unwrap_or(0)).collect();
        let transitions = times.iter().zip(idx.iter()).map(|(t, i)| (*t, *offsets.get(*i as usize).unwrap_or(&0))).collect();
        Some(Zone { transitions, default_offset: *offsets.first().unwrap_or(&0) })
    }

    pub fn offset_at(&self, unix: i64) -> i32 {
        match self.transitions.binary_search_by(|(t, _)| t.cmp(&unix)) {
            Ok(i) => self.transitions[i].1,
            Err(0) => self.default_offset,
            Err(i) => self.transitions[i - 1].1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime {
    pub year: i32,
    pub month: u32, // 1..12
    pub day: u32,
    pub weekday: u32, // 0 = Montag
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl DateTime {
    pub fn from_unix(t: i64) -> DateTime {
        let days = t.div_euclid(86400);
        let secs = t.rem_euclid(86400) as u32;
        // Algorithmus „days from civil“ (Howard Hinnant), rückwärts.
        let z = days + 719468;
        let era = z.div_euclid(146097);
        let doe = z.rem_euclid(146097);
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        DateTime {
            year: (if m <= 2 { y + 1 } else { y }) as i32,
            month: m,
            day: d,
            weekday: ((days + 3).rem_euclid(7)) as u32, // 1.1.1970 war ein Donnerstag
            hour: secs / 3600,
            minute: secs / 60 % 60,
            second: secs % 60,
        }
    }

    /// „Di. 15. Dez.“
    pub fn date_de(&self) -> String {
        const WD: [&str; 7] = ["Mo.", "Di.", "Mi.", "Do.", "Fr.", "Sa.", "So."];
        const MO: [&str; 12] = ["Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.", "Nov.", "Dez."];
        format!("{} {}. {}", WD[self.weekday as usize], self.day, MO[(self.month - 1) as usize])
    }

    /// „Mittwoch, 16. Dezember“
    pub fn date_long_de(&self) -> String {
        const WD: [&str; 7] = ["Montag", "Dienstag", "Mittwoch", "Donnerstag", "Freitag", "Samstag", "Sonntag"];
        const MO: [&str; 12] = ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"];
        format!("{}, {}. {}", WD[self.weekday as usize], self.day, MO[(self.month - 1) as usize])
    }

    pub fn time_hm(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kalender() {
        // 16.12.2026 03:13:00 UTC, Mittwoch
        let d = DateTime::from_unix(1_797_390_780);
        assert_eq!((d.year, d.month, d.day, d.weekday, d.hour, d.minute), (2026, 12, 16, 2, 3, 13));
        assert_eq!(d.date_de(), "Mi. 16. Dez.");
        let d = DateTime::from_unix(951_782_400); // 29.02.2000
        assert_eq!((d.year, d.month, d.day), (2000, 2, 29));
    }
}
