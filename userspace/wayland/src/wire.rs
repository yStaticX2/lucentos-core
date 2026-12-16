//! Wayland-Übertragungsformat.
//!
//! Jede Nachricht: Objekt-ID (u32), dann Länge (obere 16 Bit) und Opcode (untere 16 Bit),
//! dann die Argumente, jeweils auf 4 Byte ausgerichtet. Dateideskriptoren reisen getrennt
//! als SCM_RIGHTS-Zusatzdaten.

use std::collections::VecDeque;

/// Festkomma 24.8
pub fn to_fixed(v: f64) -> i32 {
    (v * 256.0).round() as i32
}
pub fn from_fixed(v: i32) -> f64 {
    v as f64 / 256.0
}

#[derive(Default)]
pub struct Args {
    pub buf: Vec<u8>,
}

impl Args {
    pub fn new() -> Args {
        Args { buf: Vec::with_capacity(32) }
    }
    pub fn u(mut self, v: u32) -> Args {
        self.buf.extend_from_slice(&v.to_ne_bytes());
        self
    }
    pub fn i(mut self, v: i32) -> Args {
        self.buf.extend_from_slice(&v.to_ne_bytes());
        self
    }
    pub fn fixed(self, v: f64) -> Args {
        self.i(to_fixed(v))
    }
    pub fn s(mut self, v: &str) -> Args {
        let len = v.len() as u32 + 1;
        self.buf.extend_from_slice(&len.to_ne_bytes());
        self.buf.extend_from_slice(v.as_bytes());
        self.buf.push(0);
        while self.buf.len() % 4 != 0 {
            self.buf.push(0);
        }
        self
    }
    pub fn arr(mut self, v: &[u8]) -> Args {
        self.buf.extend_from_slice(&(v.len() as u32).to_ne_bytes());
        self.buf.extend_from_slice(v);
        while self.buf.len() % 4 != 0 {
            self.buf.push(0);
        }
        self
    }
}

pub struct Msg {
    pub obj: u32,
    pub op: u16,
    pub data: Vec<u8>,
}

impl Msg {
    pub fn reader(&self) -> Reader<'_> {
        Reader { d: &self.data, p: 0 }
    }
}

pub struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}

impl Reader<'_> {
    pub fn u(&mut self) -> u32 {
        let v = self.d.get(self.p..self.p + 4).map(|b| u32::from_ne_bytes(b.try_into().unwrap())).unwrap_or(0);
        self.p += 4;
        v
    }
    pub fn i(&mut self) -> i32 {
        self.u() as i32
    }
    pub fn fixed(&mut self) -> f64 {
        from_fixed(self.i())
    }
    pub fn s(&mut self) -> String {
        let len = self.u() as usize;
        let start = self.p;
        self.p += (len + 3) & !3;
        if len == 0 {
            return String::new();
        }
        let end = (start + len - 1).min(self.d.len());
        String::from_utf8_lossy(self.d.get(start..end).unwrap_or(&[])).into_owned()
    }
    pub fn arr(&mut self) -> Vec<u8> {
        let len = self.u() as usize;
        let start = self.p;
        self.p += (len + 3) & !3;
        self.d.get(start..start + len).unwrap_or(&[]).to_vec()
    }
}

/// Gepufferte Verbindung über einen Unix-Socket.
pub struct Conn {
    pub fd: i32,
    rbuf: Vec<u8>,
    rfds: VecDeque<i32>,
    wbuf: Vec<u8>,
    wfds: Vec<i32>,
}

impl Conn {
    pub fn new(fd: i32) -> Conn {
        Conn { fd, rbuf: Vec::new(), rfds: VecDeque::new(), wbuf: Vec::new(), wfds: Vec::new() }
    }

    /// Verfügbare Daten lesen. Gibt false zurück, wenn die Gegenseite geschlossen hat.
    pub fn fill(&mut self) -> bool {
        let mut buf = [0u8; 4096];
        loop {
            match lsys::recvmsg(self.fd, &mut buf) {
                Ok(r) => {
                    if r.len == 0 && r.fds.is_empty() {
                        return false;
                    }
                    self.rbuf.extend_from_slice(&buf[..r.len]);
                    self.rfds.extend(r.fds);
                    if r.len < buf.len() {
                        return true;
                    }
                }
                Err(e) if e == lsys::Errno::EAGAIN || e == lsys::Errno::EINTR => return true,
                Err(_) => return false,
            }
        }
    }

    /// Nächste vollständige Nachricht aus dem Lesepuffer.
    pub fn next(&mut self) -> Option<Msg> {
        if self.rbuf.len() < 8 {
            return None;
        }
        let obj = u32::from_ne_bytes(self.rbuf[0..4].try_into().unwrap());
        let w = u32::from_ne_bytes(self.rbuf[4..8].try_into().unwrap());
        let size = (w >> 16) as usize;
        if size < 8 || self.rbuf.len() < size {
            if size < 8 {
                self.rbuf.clear(); // kaputte Nachricht: Verbindung ist ohnehin verloren
            }
            return None;
        }
        let data = self.rbuf[8..size].to_vec();
        self.rbuf.drain(..size);
        Some(Msg { obj, op: (w & 0xffff) as u16, data })
    }

    pub fn take_fd(&mut self) -> Option<i32> {
        self.rfds.pop_front()
    }

    pub fn send(&mut self, obj: u32, op: u16, args: Args) {
        self.send_fds(obj, op, args, &[]);
    }

    pub fn send_fds(&mut self, obj: u32, op: u16, args: Args, fds: &[i32]) {
        let size = 8 + args.buf.len();
        self.wbuf.extend_from_slice(&obj.to_ne_bytes());
        self.wbuf.extend_from_slice(&(((size as u32) << 16) | op as u32).to_ne_bytes());
        self.wbuf.extend_from_slice(&args.buf);
        self.wfds.extend_from_slice(fds);
    }

    pub fn wants_write(&self) -> bool {
        !self.wbuf.is_empty()
    }

    /// Schreibpuffer senden. Gibt false bei einem Verbindungsfehler zurück.
    pub fn flush(&mut self) -> bool {
        while !self.wbuf.is_empty() {
            let chunk = self.wbuf.len().min(4096);
            match lsys::sendmsg(self.fd, &self.wbuf[..chunk], &self.wfds) {
                Ok(n) => {
                    self.wbuf.drain(..n);
                    // Gesendete Deskriptoren schließen (die Gegenseite hat Kopien).
                    for fd in self.wfds.drain(..) {
                        lsys::close(fd);
                    }
                }
                Err(e) if e == lsys::Errno::EAGAIN => return true,
                Err(_) => return false,
            }
        }
        true
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        for fd in self.rfds.drain(..) {
            lsys::close(fd);
        }
        lsys::close(self.fd);
    }
}
