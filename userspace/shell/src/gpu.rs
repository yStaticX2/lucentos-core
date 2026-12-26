//! GPU-Puffer (dmabuf) der Apps und das Hilfsprogramm, das sie bei Bedarf zurückliest.
//!
//! Im Vollbild zeigt die Grafikkarte den Puffer direkt an (siehe drm.rs). Sonst holt
//! `lucent-gpu` das Bild in den Arbeitsspeicher; die Oberfläche wartet nie darauf.

use lsys::Errno;
use lucent_gpu::{Plain, Reply, Req, PROBE, READ};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Instant;

/// Karte, an der der Bildschirm hängt
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    /// Render-Knoten, z. B. /dev/dri/renderD128
    pub node: String,
    /// Gerätenummer des Knotens (dev_t)
    pub dev: u64,
    /// Was die Karte direkt anzeigen kann
    pub modifiers: Vec<u64>,
}

/// Ein GPU-Puffer einer App (wl_buffer)
pub struct Dma {
    pub serial: u64,
    pub cid: u32,
    pub id: u32,
    pub w: i32,
    pub h: i32,
    pub format: u32,
    pub modifier: u64,
    pub fds: Vec<i32>,
    pub offsets: [u32; 4],
    pub strides: [u32; 4],
    /// Die Karte zeigt ihn nicht direkt an
    pub no_scan: Cell<bool>,
    live: RefCell<Weak<Use>>,
}

impl Drop for Dma {
    fn drop(&mut self) {
        for fd in self.fds.drain(..) {
            lsys::close(fd);
        }
    }
}

/// Zurückzugebende Puffer: (Client, Objekt, Seriennummer)
pub type Released = Rc<RefCell<Vec<(u32, u32, u64)>>>;

/// Solange jemand das hält (Oberfläche, Bildschirm, Rücklesen), darf die App nicht hineinzeichnen
pub struct Use {
    pub dma: Rc<Dma>,
    released: Released,
}

impl Drop for Use {
    fn drop(&mut self) {
        self.released.borrow_mut().push((self.dma.cid, self.dma.id, self.dma.serial));
    }
}

impl Dma {
    #[allow(clippy::too_many_arguments)]
    pub fn new(serial: u64, cid: u32, id: u32, size: (i32, i32), format: u32, modifier: u64, fds: Vec<i32>, offsets: [u32; 4], strides: [u32; 4]) -> Dma {
        Dma { serial, cid, id, w: size.0, h: size.1, format, modifier, fds, offsets, strides, no_scan: Cell::new(false), live: RefCell::default() }
    }

    /// In Benutzung nehmen. Gibt die App denselben Puffer noch einmal, bleibt es eine Benutzung.
    pub fn hold(self: &Rc<Dma>, released: &Released) -> Rc<Use> {
        if let Some(u) = self.live.borrow().upgrade() {
            return u;
        }
        let u = Rc::new(Use { dma: self.clone(), released: released.clone() });
        *self.live.borrow_mut() = Rc::downgrade(&u);
        u
    }
}

/// Gemeinsamer Speicher für ein zurückgelesenes Bild
pub struct Slot {
    pub num: u64,
    pub fd: i32,
    pub ptr: *mut u8,
    pub len: usize,
}

impl Slot {
    fn new(num: u64, len: usize) -> Option<Slot> {
        let fd = lsys::memfd_create("lucent-gpu", 1).ok()?;
        let ptr = lsys::ftruncate(fd, len).and_then(|_| unsafe { lsys::mmap(len, lsys::PROT_READ, lsys::MAP_SHARED, fd, 0) });
        match ptr {
            Ok(ptr) => Some(Slot { num, fd, ptr, len }),
            Err(_) => {
                lsys::close(fd);
                None
            }
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        unsafe { lsys::munmap(self.ptr, self.len) };
        lsys::close(self.fd);
    }
}

pub struct Job {
    pub seq: u32,
    pub cid: u32,
    pub sid: u32,
    pub buf: Rc<Use>,
    pub slot: Slot,
    since: Instant,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Starting,
    Ready,
    /// Mehrmals gescheitert: ab jetzt ohne GPU-Puffer
    Off,
}

pub struct Gpu {
    pub card: Card,
    pub state: State,
    /// Anzeigbar und lesbar: das bekommen die Apps angeboten
    pub modifiers: Vec<u64>,
    cmd: Vec<String>,
    pub sock: i32,
    child: Option<std::process::Child>,
    started: Instant,
    fails: u32,
    seq: u32,
    slots: u64,
    free: Vec<Slot>,
    pub jobs: Vec<Job>,
}

impl Gpu {
    pub fn start(cmd: Vec<String>, card: Card) -> Gpu {
        let mut g = Gpu {
            card,
            state: State::Starting,
            modifiers: Vec::new(),
            cmd,
            sock: -1,
            child: None,
            started: Instant::now(),
            fails: 0,
            seq: 0,
            slots: 0,
            free: Vec::new(),
            jobs: Vec::new(),
        };
        g.spawn();
        g
    }

    fn spawn(&mut self) {
        use std::os::fd::{FromRawFd, OwnedFd};
        use std::os::unix::process::CommandExt;
        const SEQPACKET: usize = 5;
        self.started = Instant::now();
        let Some((prog, pre)) = self.cmd.split_first() else { return self.lost() };
        let Ok((ours, theirs)) = lsys::socketpair(lsys::AF_UNIX, SEQPACKET | lsys::SOCK_CLOEXEC) else { return self.lost() };
        let mut c = std::process::Command::new(prog);
        c.args(pre).arg(&self.card.node);
        c.stdin(std::process::Stdio::from(unsafe { OwnedFd::from_raw_fd(theirs) }));
        unsafe {
            c.pre_exec(|| {
                lsys::default_signal(lsys::SIGCHLD);
                let _ = lsys::setsid();
                Ok(())
            });
        }
        match c.spawn() {
            Ok(ch) => self.child = Some(ch),
            Err(e) => {
                eprintln!("lucent-shell: Hilfsprogramm für GPU-Puffer: {e}");
                lsys::close(ours);
                self.state = State::Off;
                return;
            }
        }
        self.sock = ours;
        let mut m = Req { kind: PROBE, ..Default::default() }.bytes().to_vec();
        for v in self.card.modifiers.iter().take(64) {
            m.extend_from_slice(&v.to_ne_bytes());
        }
        let _ = lsys::sendmsg(ours, &m, &[]);
    }

    /// Verbindung verloren: neu starten, nach drei schnellen Fehlschlägen aufgeben
    fn lost(&mut self) {
        if self.sock >= 0 {
            lsys::close(self.sock);
            self.sock = -1;
        }
        if let Some(mut ch) = self.child.take() {
            let _ = ch.try_wait();
        }
        self.jobs.clear();
        self.fails = if self.started.elapsed().as_secs() > 30 { 1 } else { self.fails + 1 };
        // Klappt schon der erste Start nicht, fehlt etwas im Container
        if self.fails > 3 || self.state == State::Starting {
            eprintln!("lucent-shell: GPU-Puffer aus, Bilder laufen über den Arbeitsspeicher");
            self.state = State::Off;
        } else {
            eprintln!("lucent-shell: Hilfsprogramm für GPU-Puffer startet neu");
            self.spawn();
        }
    }

    /// Nichts mehr zu lesen: Das Hilfsprogramm frisch starten. Der Treiber behält sonst bis zum
    /// Ausschalten den Speicher der letzten App.
    pub fn slim(&mut self) {
        self.free.clear();
        if self.state != State::Ready || !self.jobs.is_empty() || self.sock < 0 {
            return;
        }
        lsys::close(self.sock); // daran merkt es, dass es gehen soll
        self.sock = -1;
        if let Some(mut ch) = self.child.take() {
            let _ = ch.try_wait();
        }
        self.spawn();
    }

    /// Hängt etwas? Beim Einschalten wird erst der Container
    /// eingehängt, das dauert 5 s und mehr. `lucent-box` wartet 22 s auf das Ergebnis.
    pub fn check(&mut self) -> bool {
        let stuck = match self.state {
            State::Starting => self.started.elapsed().as_secs() >= 20,
            State::Ready => self.jobs.first().is_some_and(|j| j.since.elapsed().as_secs() >= 2),
            State::Off => false,
        };
        if stuck {
            self.lost();
        }
        stuck
    }

    /// Rücklesen anstoßen; None: gerade nicht möglich
    pub fn read(&mut self, cid: u32, sid: u32, buf: &Rc<Use>) -> Option<u32> {
        if self.state != State::Ready || self.sock < 0 {
            return None;
        }
        let d = &buf.dma;
        let len = d.w as usize * d.h as usize * 4;
        let slot = match self.free.iter().position(|s| s.len == len) {
            Some(i) => self.free.swap_remove(i),
            None => {
                self.slots += 1;
                Slot::new(self.slots, len)?
            }
        };
        self.seq = self.seq.wrapping_add(1);
        let q = Req {
            kind: READ,
            seq: self.seq,
            w: d.w as u32,
            h: d.h as u32,
            format: d.format,
            planes: d.fds.len() as u32,
            offsets: d.offsets,
            strides: d.strides,
            modifier: d.modifier,
            slot: slot.num,
        };
        let mut fds = d.fds.clone();
        fds.push(slot.fd);
        if lsys::sendmsg(self.sock, q.bytes(), &fds).is_err() {
            self.free.push(slot);
            return None;
        }
        self.jobs.push(Job { seq: self.seq, cid, sid, buf: buf.clone(), slot, since: Instant::now() });
        Some(self.seq)
    }

    /// Antworten abholen: fertige Aufträge (gelesen?) und ob die Verbindung neu ist
    pub fn answers(&mut self) -> (Vec<(Job, bool)>, bool) {
        let mut done = Vec::new();
        let mut buf = [0u8; 64];
        while self.sock >= 0 {
            match lsys::recvmsg(self.sock, &mut buf) {
                Ok(m) if m.len > 0 => {
                    let Some(r) = Reply::read(&buf[..m.len]) else { continue };
                    if r.kind == PROBE {
                        let ok: Vec<u64> = self.card.modifiers.iter().take(64).enumerate().filter(|(i, _)| r.ok >> i & 1 != 0).map(|(_, m)| *m).collect();
                        if self.state == State::Starting {
                            self.state = if ok.is_empty() { State::Off } else { State::Ready };
                            self.modifiers = ok;
                        }
                    } else if let Some(i) = self.jobs.iter().position(|j| j.seq == r.seq) {
                        done.push((self.jobs.remove(i), r.ok != 0));
                    }
                }
                Err(Errno::EAGAIN) | Err(Errno::EINTR) => break,
                _ => {
                    self.lost();
                    return (done, true);
                }
            }
        }
        (done, false)
    }

    pub fn give_back(&mut self, s: Slot) {
        self.free.push(s);
        if self.free.len() > 6 {
            self.free.remove(0);
        }
    }

    /// Tabelle für zwp_linux_dmabuf_feedback_v1: je Eintrag Format, Lücke, Modifier
    pub fn table(&self) -> Vec<u8> {
        let mut t = Vec::new();
        for f in [lucent_gpu::XRGB, lucent_gpu::ARGB] {
            for m in &self.modifiers {
                t.extend_from_slice(&f.to_ne_bytes());
                t.extend_from_slice(&[0; 4]);
                t.extend_from_slice(&m.to_ne_bytes());
            }
        }
        t
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        if self.sock >= 0 {
            lsys::close(self.sock);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nach der letzten App: neues Hilfsprogramm, gleich wieder bereit, kein Fehlschlag gezählt
    #[test]
    fn frisches_hilfsprogramm() {
        let card = Card { node: "x".into(), dev: 0, modifiers: vec![0] };
        // Endet wie das echte, sobald die Oberfläche die Verbindung schließt
        let mut g = Gpu::start(vec!["/bin/sh".into(), "-c".into(), "cat > /dev/null".into()], card);
        g.slim();
        assert_eq!(g.state, State::Starting, "noch nicht fertig: in Ruhe lassen");
        g.state = State::Ready;
        g.free.push(Slot::new(1, 4096).unwrap());
        let old = g.child.as_ref().unwrap().id();
        g.slim();
        assert!(g.free.is_empty() && g.state == State::Ready && g.fails == 0 && g.sock >= 0);
        assert_ne!(g.child.as_ref().unwrap().id(), old);
        let t = Instant::now();
        while std::fs::read_to_string(format!("/proc/{old}/stat")).is_ok_and(|s| !s.contains(") Z ")) {
            assert!(t.elapsed().as_secs() < 3, "altes Hilfsprogramm läuft weiter");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
