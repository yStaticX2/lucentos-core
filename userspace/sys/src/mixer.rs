//! Lautstärke über die ALSA-Steuerschnittstelle des Kernels (/dev/snd/controlC*).
//!
//! Kein alsa-lib, kein Tondienst: nur drei ioctls (INFO, READ, WRITE) auf die
//! Mixer-Elemente „Master/PCM/Speaker … Playback Volume/Switch“.

use std::fs::File;
use std::os::unix::io::AsRawFd;

const IFACE_MIXER: i32 = 2;
const TYPE_BOOLEAN: i32 = 1;
const TYPE_INTEGER: i32 = 2;

const ID_SIZE: usize = 64;
const INFO_SIZE: usize = 272;
const VALUE_SIZE: usize = 1224;

const fn iowr(nr: usize, size: usize) -> usize {
    (3 << 30) | (size << 16) | (0x55 << 8) | nr
}
const ELEM_INFO: usize = iowr(0x11, INFO_SIZE);
const ELEM_READ: usize = iowr(0x12, VALUE_SIZE);
const ELEM_WRITE: usize = iowr(0x13, VALUE_SIZE);

/// Bevorzugte Regler, der erste vorhandene gilt.
const NAMES: [&str; 5] = ["Master", "PCM", "Speaker", "Headphone", "Digital"];

#[repr(C, align(8))]
struct Buf<const N: usize>([u8; N]);

impl<const N: usize> Buf<N> {
    fn new(name: &str) -> Self {
        let mut b = Buf([0u8; N]);
        // snd_ctl_elem_id: numid, iface, device, subdevice, name[44], index
        b.0[4..8].copy_from_slice(&IFACE_MIXER.to_ne_bytes());
        let n = name.as_bytes();
        b.0[16..16 + n.len().min(43)].copy_from_slice(&n[..n.len().min(43)]);
        b
    }
    fn i32_at(&self, o: usize) -> i32 {
        i32::from_ne_bytes(self.0[o..o + 4].try_into().unwrap())
    }
    fn u32_at(&self, o: usize) -> u32 {
        u32::from_ne_bytes(self.0[o..o + 4].try_into().unwrap())
    }
    fn i64_at(&self, o: usize) -> i64 {
        i64::from_ne_bytes(self.0[o..o + 8].try_into().unwrap())
    }
    fn set_i64(&mut self, o: usize, v: i64) {
        self.0[o..o + 8].copy_from_slice(&v.to_ne_bytes());
    }
}

struct Elem {
    name: String,
    count: usize,
    min: i64,
    max: i64,
}

fn info(f: &File, name: &str) -> Option<(i32, Elem)> {
    let mut b = Buf::<INFO_SIZE>::new(name);
    unsafe { crate::ioctl(f.as_raw_fd(), ELEM_INFO, b.0.as_mut_ptr() as usize).ok()? };
    let ty = b.i32_at(ID_SIZE);
    let count = b.u32_at(ID_SIZE + 8) as usize;
    // value.integer {min, max, step} ab Byte 80
    let (min, max) = if ty == TYPE_INTEGER { (b.i64_at(80), b.i64_at(88)) } else { (0, 1) };
    Some((ty, Elem { name: name.to_string(), count: count.clamp(1, 128), min, max }))
}

fn read(f: &File, e: &Elem) -> Option<Vec<i64>> {
    let mut b = Buf::<VALUE_SIZE>::new(&e.name);
    unsafe { crate::ioctl(f.as_raw_fd(), ELEM_READ, b.0.as_mut_ptr() as usize).ok()? };
    Some((0..e.count).map(|i| b.i64_at(72 + 8 * i)).collect())
}

fn write(f: &File, e: &Elem, v: i64) -> bool {
    let mut b = Buf::<VALUE_SIZE>::new(&e.name);
    for i in 0..e.count {
        b.set_i64(72 + 8 * i, v);
    }
    unsafe { crate::ioctl(f.as_raw_fd(), ELEM_WRITE, b.0.as_mut_ptr() as usize).is_ok() }
}

/// Regler einer Soundkarte.
pub struct Mixer {
    f: File,
    vol: Option<Elem>,
    sw: Option<Elem>,
    pub card: String,
}

impl Mixer {
    /// Erste Karte mit einem Lautstärkeregler (HDMI-Karten ohne Regler werden übersprungen).
    pub fn open() -> Option<Mixer> {
        for n in 0..8 {
            let Ok(f) = std::fs::OpenOptions::new().read(true).write(true).open(format!("/dev/snd/controlC{n}")) else { continue };
            for base in NAMES {
                let vol = info(&f, &format!("{base} Playback Volume")).filter(|(t, _)| *t == TYPE_INTEGER).map(|e| e.1);
                if vol.is_none() {
                    continue;
                }
                let sw = info(&f, &format!("{base} Playback Switch")).filter(|(t, _)| *t == TYPE_BOOLEAN).map(|e| e.1);
                let card = std::fs::read_to_string(format!("/proc/asound/card{n}/id")).map(|s| s.trim().to_string()).unwrap_or_default();
                return Some(Mixer { f, vol, sw, card });
            }
        }
        None
    }

    /// Lautstärke 0–100.
    pub fn volume(&self) -> u8 {
        let Some(e) = &self.vol else { return 0 };
        let Some(v) = read(&self.f, e) else { return 0 };
        let range = (e.max - e.min).max(1);
        let avg = v.iter().sum::<i64>() / v.len().max(1) as i64;
        (((avg - e.min) * 100 + range / 2) / range).clamp(0, 100) as u8
    }

    pub fn set_volume(&self, pct: u8) -> bool {
        let Some(e) = &self.vol else { return false };
        let v = e.min + (e.max - e.min) * pct.min(100) as i64 / 100;
        write(&self.f, e, v)
    }

    pub fn muted(&self) -> bool {
        match &self.sw {
            Some(e) => read(&self.f, e).is_some_and(|v| v.iter().all(|&x| x == 0)),
            None => false,
        }
    }

    pub fn set_muted(&self, m: bool) -> bool {
        match &self.sw {
            Some(e) => write(&self.f, e, if m { 0 } else { 1 }),
            None => self.set_volume(0),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ioctl_nummern() {
        // Werte aus <sound/asound.h> (x86_64)
        assert_eq!(super::ELEM_INFO, 0xc1105511);
        assert_eq!(super::ELEM_READ, 0xc4c85512);
        assert_eq!(super::ELEM_WRITE, 0xc4c85513);
    }
}
