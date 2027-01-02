//! Spielecontroller für den Konsolen-Modus, direkt über evdev. Nie exklusiv: Spiele lesen mit.

use lsys::{ioc, ioctl};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Nav {
    Up,
    Down,
    Left,
    Right,
    Ok,
    Back,
    /// Linke oder obere Taste des Tastenkreuzes (Hersteller melden sie vertauscht)
    Alt,
    Prev,
    Next,
}

struct Pad {
    fd: i32,
    /// Ruhelage und halber Weg des linken Sticks je Achse
    axes: [(i32, i32); 2],
    /// Richtung von Stick und Steuerkreuz je Achse: -1, 0, 1
    stick: [i32; 2],
    hat: [i32; 2],
}

#[derive(Default)]
pub struct Pads {
    pads: Vec<Pad>,
    nodes: usize,
    /// Gehaltene Richtung und wann sie das nächste Mal zählt
    held: Option<(Nav, u64)>,
}

fn nodes() -> Vec<String> {
    let rd = std::fs::read_dir("/dev/input").into_iter().flatten().flatten();
    rd.map(|e| e.path().to_string_lossy().into_owned()).filter(|p| p.contains("event")).collect()
}

fn open(path: &str) -> Option<Pad> {
    let fd = lsys::open(path, lsys::O_RDONLY | lsys::O_NONBLOCK | lsys::O_CLOEXEC, 0).ok()?;
    let mut keys = [0u8; 96];
    let mut id = [0u16; 4];
    let axis = |code: u8| {
        let mut a = [0i32; 6];
        unsafe {
            let _ = ioctl(fd, ioc(2, b'E', 0x40 + code, 24), a.as_mut_ptr() as usize);
        }
        ((a[1] + a[2]) / 2, ((a[2] - a[1]) / 4).max(1))
    };
    unsafe {
        let _ = ioctl(fd, ioc(2, b'E', 0x21, keys.len()), keys.as_mut_ptr() as usize);
        let _ = ioctl(fd, ioc(2, b'E', 0x02, 8), id.as_mut_ptr() as usize);
    }
    // Steam legt je Controller einen zweiten, virtuellen an: sonst zählt jeder Druck doppelt
    if keys[0x130 / 8] & 1 == 0 || (id[1], id[2]) == (0x28de, 0x11ff) {
        lsys::close(fd);
        return None;
    }
    Some(Pad { fd, axes: [axis(0), axis(1)], stick: [0; 2], hat: [0; 2] })
}

impl Pad {
    /// Ein Ereignis des Kernels. Antwort: gedrückte Taste oder neue Richtung
    fn event(&mut self, ty: u16, code: u16, value: i32) -> Option<Nav> {
        let dir = |axis: usize, v: i32| match (axis, v) {
            (0, -1) => Some(Nav::Left),
            (0, 1) => Some(Nav::Right),
            (1, -1) => Some(Nav::Up),
            (1, 1) => Some(Nav::Down),
            _ => None,
        };
        let pressed = value == 1;
        match (ty, code) {
            (1, 0x130) if pressed => Some(Nav::Ok),
            (1, 0x131) if pressed => Some(Nav::Back),
            (1, 0x133 | 0x134) if pressed => Some(Nav::Alt),
            (1, 0x136) if pressed => Some(Nav::Prev),
            (1, 0x137) if pressed => Some(Nav::Next),
            // Steuerkreuz als Tasten (Nintendo, ältere PlayStation)
            (1, 0x220..=0x223) => {
                let (axis, v) = [(1, -1), (1, 1), (0, -1), (0, 1)][code as usize - 0x220];
                self.hat[axis] = if pressed { v } else { 0 };
                dir(axis, self.hat[axis])
            }
            (3, 0 | 1) => {
                let i = code as usize;
                let (mid, half) = self.axes[i];
                // Loslassen erst bei einem Viertel, sonst flattert es an der Grenze
                let far = if self.stick[i] == 0 { half } else { half / 2 };
                let v = if (value - mid).abs() > far { (value - mid).signum() } else { 0 };
                (std::mem::replace(&mut self.stick[i], v) != v).then(|| dir(i, v)).flatten()
            }
            (3, 16 | 17) => {
                let i = code as usize - 16;
                self.hat[i] = value.signum();
                dir(i, self.hat[i])
            }
            _ => None,
        }
    }
}

impl Pads {
    pub fn close(&mut self) {
        self.pads.drain(..).for_each(|p| lsys::close(p.fd));
        (self.nodes, self.held) = (0, None);
    }

    /// Neu öffnen, wenn ein Gerät dazukam oder fehlt
    pub fn rescan(&mut self) {
        let n = nodes();
        if n.len() != self.nodes {
            self.close();
            self.nodes = n.len();
            self.pads = n.iter().filter_map(|p| open(p)).collect();
        }
    }

    pub fn fds(&self) -> Vec<i32> {
        self.pads.iter().map(|p| p.fd).collect()
    }

    pub fn any(&self) -> bool {
        !self.pads.is_empty()
    }

    pub fn holding(&self) -> bool {
        self.held.is_some()
    }

    pub fn read(&mut self, now: u64) -> Vec<Nav> {
        let mut out = Vec::new();
        let mut buf = [0u8; 24 * 64];
        for p in &mut self.pads {
            while let Ok(n) = lsys::read(p.fd, &mut buf) {
                for e in buf[..n].chunks_exact(24) {
                    let nav = p.event(u16::from_ne_bytes([e[16], e[17]]), u16::from_ne_bytes([e[18], e[19]]), i32::from_ne_bytes([e[20], e[21], e[22], e[23]]));
                    if let Some(nav) = nav {
                        if matches!(nav, Nav::Up | Nav::Down | Nav::Left | Nav::Right) {
                            self.held = Some((nav, now + 420));
                        }
                        out.push(nav);
                    }
                }
                if n < buf.len() {
                    break;
                }
            }
        }
        if self.pads.iter().all(|p| p.stick == [0; 2] && p.hat == [0; 2]) {
            self.held = None;
        }
        if let Some((nav, at)) = self.held.filter(|h| now >= h.1) {
            self.held = Some((nav, at.max(now.saturating_sub(110)) + 110));
            out.push(nav);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stick_und_kreuz() {
        let mut p = Pad { fd: -1, axes: [(0, 16000); 2], stick: [0; 2], hat: [0; 2] };
        assert_eq!(p.event(3, 0, 9000), None, "kleine Auslenkung zählt nicht");
        assert_eq!(p.event(3, 0, 20000), Some(Nav::Right));
        assert_eq!(p.event(3, 0, 15000), None, "kein Flattern an der Grenze");
        assert_eq!((p.event(3, 0, 100), p.stick), (None, [0, 0]));
        assert_eq!(p.event(3, 17, -1), Some(Nav::Up));
        assert_eq!((p.event(3, 17, 0), p.hat), (None, [0, 0]));
        assert_eq!(p.event(1, 0x221, 1), Some(Nav::Down));
        assert_eq!((p.event(1, 0x130, 1), p.event(1, 0x130, 0)), (Some(Nav::Ok), None));
    }
}
