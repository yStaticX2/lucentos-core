//! TLS-1.3-Client (RFC 8446): X25519, AES-GCM, Zertifikate über x509.
//!
//! Bewusst schmal: kein TLS 1.2, keine Sitzungswiederaufnahme, kein 0-RTT,
//! keine Client-Zertifikate. Das reicht für HTTPS zu allen gängigen Servern.

use crate::aes::Gcm;
use crate::rsa::HashAlg;
use crate::sha2::{self, Sha256, Sha384};
use crate::x509::{self, Key, Roots, SigAlg};
use crate::x25519;
use std::io::{self, Read, Write};

#[derive(Clone, Copy)]
enum Suite {
    Aes128,
    Aes256,
}

impl Suite {
    fn hash(self) -> HashAlg {
        match self {
            Suite::Aes128 => HashAlg::Sha256,
            Suite::Aes256 => HashAlg::Sha384,
        }
    }
    fn hlen(self) -> usize {
        self.hash().len()
    }
    fn keylen(self) -> usize {
        match self {
            Suite::Aes128 => 16,
            Suite::Aes256 => 32,
        }
    }
    fn extract(self, salt: &[u8], ikm: &[u8]) -> Vec<u8> {
        match self {
            Suite::Aes128 => sha2::hkdf_extract::<Sha256>(salt, ikm),
            Suite::Aes256 => sha2::hkdf_extract::<Sha384>(salt, ikm),
        }
    }
    fn hmac(self, key: &[u8], data: &[u8]) -> Vec<u8> {
        match self {
            Suite::Aes128 => sha2::hmac::<Sha256>(key, &[data]),
            Suite::Aes256 => sha2::hmac::<Sha384>(key, &[data]),
        }
    }
    fn expand_label(self, secret: &[u8], label: &str, ctx: &[u8], len: usize) -> Vec<u8> {
        let mut info = (len as u16).to_be_bytes().to_vec();
        info.push(6 + label.len() as u8);
        info.extend_from_slice(b"tls13 ");
        info.extend_from_slice(label.as_bytes());
        info.push(ctx.len() as u8);
        info.extend_from_slice(ctx);
        match self {
            Suite::Aes128 => sha2::hkdf_expand::<Sha256>(secret, &info, len),
            Suite::Aes256 => sha2::hkdf_expand::<Sha384>(secret, &info, len),
        }
    }
    fn derive(self, secret: &[u8], label: &str, transcript: &[u8]) -> Vec<u8> {
        let h = self.hash().digest(&[transcript]);
        self.expand_label(secret, label, &h, self.hlen())
    }
}

struct Keys {
    gcm: Gcm,
    iv: [u8; 12],
    seq: u64,
}

impl Keys {
    fn new(s: Suite, secret: &[u8]) -> Keys {
        let key = s.expand_label(secret, "key", &[], s.keylen());
        let iv = s.expand_label(secret, "iv", &[], 12);
        Keys { gcm: Gcm::new(&key), iv: iv.try_into().unwrap(), seq: 0 }
    }
    fn nonce(&mut self) -> [u8; 12] {
        let mut n = self.iv;
        for (i, b) in self.seq.to_be_bytes().iter().enumerate() {
            n[4 + i] ^= b;
        }
        self.seq += 1;
        n
    }
}

pub struct Tls<S: Read + Write> {
    sock: S,
    suite: Suite,
    rd: Keys,
    wr: Keys,
    rd_secret: Vec<u8>,
    wr_secret: Vec<u8>,
    buf: Vec<u8>,
    pos: usize,
    hs: Vec<u8>,
    eof: bool,
}

fn err(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::Other, msg.into())
}

fn u16be(b: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize)
}

fn u24be(b: &[u8], i: usize) -> Option<usize> {
    Some(((*b.get(i)? as usize) << 16) | ((*b.get(i + 1)? as usize) << 8) | *b.get(i + 2)? as usize)
}

fn vec16(v: &mut Vec<u8>, data: &[u8]) {
    v.extend_from_slice(&(data.len() as u16).to_be_bytes());
    v.extend_from_slice(data);
}

fn ext(v: &mut Vec<u8>, typ: u16, data: &[u8]) {
    v.extend_from_slice(&typ.to_be_bytes());
    vec16(v, data);
}

fn handshake(typ: u8, body: &[u8]) -> Vec<u8> {
    let mut m = vec![typ];
    m.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
    m.extend_from_slice(body);
    m
}

const HRR: [u8; 32] = [
    0xcf, 0x21, 0xad, 0x74, 0xe5, 0x9a, 0x61, 0x11, 0xbe, 0x1d, 0x8c, 0x02, 0x1e, 0x65, 0xb8, 0x91, 0xc2, 0xa2, 0x11, 0x16, 0x7a, 0xbb, 0x8c, 0x5e, 0x07, 0x9e, 0x09, 0xe2, 0xc8, 0xa8, 0x33, 0x9c,
];

/// Reihenfolge der Server-Nachrichten. Jeder Schritt ist Pflicht: Fehlte der Beweis (15), könnte sich
/// jeder mit dem öffentlichen Zertifikat eines anderen ausweisen.
/// 0 = nichts, 1 = Erweiterungen, 2 = Zertifikat angefordert, 3 = Zertifikat, 4 = bewiesen, 5 = fertig
fn step(state: u8, typ: u8) -> Option<u8> {
    Some(match (state, typ) {
        (0, 8) => 1,
        (1, 13) => 2,
        (1 | 2, 11) => 3,
        (3, 15) => 4,
        (4, 20) => 5,
        _ => return None,
    })
}

fn client_hello(host: &str, key: &[u8; 32], random: &[u8; 32], sid: &[u8; 32], http: bool) -> Vec<u8> {
    let mut b = vec![3, 3];
    b.extend_from_slice(random);
    b.push(32);
    b.extend_from_slice(sid);
    vec16(&mut b, &[0x13, 0x01, 0x13, 0x02]);
    b.extend_from_slice(&[1, 0]);
    let mut e = Vec::new();
    // server_name
    let mut sn = vec![0u8];
    vec16(&mut sn, host.as_bytes());
    let mut sl = Vec::new();
    vec16(&mut sl, &sn);
    ext(&mut e, 0, &sl);
    ext(&mut e, 43, &[2, 3, 4]); // supported_versions: TLS 1.3
    ext(&mut e, 10, &[0, 2, 0, 0x1d]); // supported_groups: x25519
    let algs: [u16; 8] = [0x0403, 0x0503, 0x0804, 0x0805, 0x0806, 0x0401, 0x0501, 0x0601];
    let mut sa = Vec::new();
    for a in algs {
        sa.extend_from_slice(&a.to_be_bytes());
    }
    let mut sa2 = Vec::new();
    vec16(&mut sa2, &sa);
    ext(&mut e, 13, &sa2);
    let mut ks = vec![0, 0x1d];
    vec16(&mut ks, key);
    let mut ks2 = Vec::new();
    vec16(&mut ks2, &ks);
    ext(&mut e, 51, &ks2);
    if http {
        ext(&mut e, 16, &[0, 9, 8, b'h', b't', b't', b'p', b'/', b'1', b'.', b'1']); // ALPN
    }
    vec16(&mut b, &e);
    handshake(1, &b)
}

impl<S: Read + Write> Tls<S> {
    /// Verbindung aufbauen und den Server prüfen (`now` = Unix-Zeit für Zertifikate).
    pub fn connect(sock: S, host: &str, roots: &Roots, now: i64) -> io::Result<Tls<S>> {
        Tls::open(sock, host, roots, now, true)
    }

    /// Für Mail und andere Dienste: ohne die Ansage „hier kommt HTTP“
    pub fn connect_plain(sock: S, host: &str, roots: &Roots, now: i64) -> io::Result<Tls<S>> {
        Tls::open(sock, host, roots, now, false)
    }

    fn open(mut sock: S, host: &str, roots: &Roots, now: i64, http: bool) -> io::Result<Tls<S>> {
        let mut secret = [0u8; 32];
        crate::random(&mut secret);
        let mut random = [0u8; 32];
        crate::random(&mut random);
        let mut sid = [0u8; 32];
        crate::random(&mut sid);
        let ch = client_hello(host, &x25519::public_key(&secret), &random, &sid, http);
        let mut rec = vec![22, 3, 1];
        rec.extend_from_slice(&(ch.len() as u16).to_be_bytes());
        rec.extend_from_slice(&ch);
        sock.write_all(&rec)?;
        let mut transcript = ch;

        // ServerHello (unverschlüsselt)
        let mut plain = Vec::new();
        let sh = loop {
            if let Some(m) = take_msg(&mut plain) {
                break m;
            }
            let (typ, body) = read_record(&mut sock)?;
            match typ {
                22 => plain.extend_from_slice(&body),
                21 => return Err(alert(&body)),
                _ => return Err(err("unerwartete Antwort statt ServerHello")),
            }
        };
        if !plain.is_empty() {
            return Err(err("unerwartete Daten nach ServerHello"));
        }
        let (suite, server_key) = parse_server_hello(&sh).ok_or_else(|| err("ServerHello unlesbar"))?;
        transcript.extend_from_slice(&sh);
        let shared = x25519::x25519(&secret, &server_key);
        if shared.iter().all(|b| *b == 0) {
            return Err(err("ungültiger Schlüssel vom Server"));
        }

        // Schlüsselableitung
        let hl = suite.hlen();
        let early = suite.extract(&[], &vec![0u8; hl]);
        let derived = suite.derive(&early, "derived", &[]);
        let hs_secret = suite.extract(&derived, &shared);
        let c_hs = suite.derive(&hs_secret, "c hs traffic", &transcript);
        let s_hs = suite.derive(&hs_secret, "s hs traffic", &transcript);
        let master = suite.extract(&suite.derive(&hs_secret, "derived", &[]), &vec![0u8; hl]);

        let mut t = Tls {
            sock,
            suite,
            rd: Keys::new(suite, &s_hs),
            wr: Keys::new(suite, &c_hs),
            rd_secret: Vec::new(),
            wr_secret: Vec::new(),
            buf: Vec::new(),
            pos: 0,
            hs: Vec::new(),
            eof: false,
        };

        // Verschlüsselter Teil des Handshakes
        let mut chain: Vec<Vec<u8>> = Vec::new();
        let mut leaf_key = None;
        let mut state = 0;
        let mut asked: Option<Vec<u8>> = None;
        loop {
            let m = t.next_handshake()?;
            state = step(state, m[0]).ok_or_else(|| err(format!("unerwartete Handshake-Nachricht {}", m[0])))?;
            match m[0] {
                8 => {}
                // Manche Server fragen, ob wir auch eins haben. Nein: leer antworten
                13 => asked = Some(m.get(5..5 + *m.get(4).unwrap_or(&0) as usize).ok_or_else(|| err("CertificateRequest unlesbar"))?.to_vec()),
                11 => {
                    chain = parse_certificates(&m).ok_or_else(|| err("Zertifikate unlesbar"))?;
                    x509::verify_chain(&chain, roots, host, now).map_err(err)?;
                    leaf_key = x509::parse(&chain[0]).map(|c| c.key);
                }
                15 => {
                    let key: Key = leaf_key.clone().ok_or_else(|| err("Signatur ohne Zertifikat"))?;
                    let alg = u16be(&m, 4).ok_or_else(|| err("CertificateVerify unlesbar"))?;
                    let len = u16be(&m, 6).ok_or_else(|| err("CertificateVerify unlesbar"))?;
                    let sig = m.get(8..8 + len).ok_or_else(|| err("CertificateVerify unlesbar"))?;
                    let sa = match (alg, &key) {
                        (0x0403, Key::Ec { curve: "P-256", .. }) => SigAlg::Ecdsa(HashAlg::Sha256),
                        (0x0503, Key::Ec { curve: "P-384", .. }) => SigAlg::Ecdsa(HashAlg::Sha384),
                        (0x0804, Key::Rsa { .. }) => SigAlg::RsaPss(HashAlg::Sha256),
                        (0x0805, Key::Rsa { .. }) => SigAlg::RsaPss(HashAlg::Sha384),
                        (0x0806, Key::Rsa { .. }) => SigAlg::RsaPss(HashAlg::Sha512),
                        _ => return Err(err(format!("Signaturverfahren {alg:#06x} nicht unterstützt"))),
                    };
                    let mut content = vec![0x20u8; 64];
                    content.extend_from_slice(b"TLS 1.3, server CertificateVerify\0");
                    content.extend_from_slice(&suite.hash().digest(&[&transcript]));
                    if !x509::verify_sig(&key, sa, &content, sig) {
                        return Err(err("Signatur des Servers ist falsch"));
                    }
                }
                20 => {
                    if chain.is_empty() {
                        return Err(err("Server hat kein Zertifikat geschickt"));
                    }
                    let fk = suite.expand_label(&s_hs, "finished", &[], hl);
                    let want = suite.hmac(&fk, &suite.hash().digest(&[&transcript]));
                    if !crate::ct_eq(&m[4..], &want) {
                        return Err(err("Finished des Servers stimmt nicht"));
                    }
                    transcript.extend_from_slice(&m);
                    break;
                }
                x => return Err(err(format!("unerwartete Handshake-Nachricht {x}"))),
            }
            transcript.extend_from_slice(&m);
        }
        let c_ap = suite.derive(&master, "c ap traffic", &transcript);
        let s_ap = suite.derive(&master, "s ap traffic", &transcript);

        // Eigenes Finished (mit ChangeCipherSpec für Middleboxen davor)
        t.sock.write_all(&[20, 3, 3, 0, 1, 1])?;
        if let Some(ctx) = asked {
            let mut body = vec![ctx.len() as u8];
            body.extend_from_slice(&ctx);
            body.extend_from_slice(&[0, 0, 0]);
            let cert = handshake(11, &body);
            t.send(22, &cert)?;
            transcript.extend_from_slice(&cert);
        }
        let fk = suite.expand_label(&c_hs, "finished", &[], hl);
        let fin = handshake(20, &suite.hmac(&fk, &suite.hash().digest(&[&transcript])));
        t.send(22, &fin)?;
        t.rd = Keys::new(suite, &s_ap);
        t.wr = Keys::new(suite, &c_ap);
        t.rd_secret = s_ap;
        t.wr_secret = c_ap;
        if !t.hs.is_empty() {
            return Err(err("Handshake-Daten über das Ende hinaus"));
        }
        Ok(t)
    }

    fn send(&mut self, typ: u8, data: &[u8]) -> io::Result<()> {
        for chunk in data.chunks(16384) {
            let mut inner = chunk.to_vec();
            inner.push(typ);
            let len = inner.len() + 16;
            let hdr = [23, 3, 3, (len >> 8) as u8, len as u8];
            let n = self.wr.nonce();
            self.wr.gcm.seal(&n, &hdr, &mut inner);
            let mut rec = hdr.to_vec();
            rec.extend_from_slice(&inner);
            self.sock.write_all(&rec)?;
        }
        Ok(())
    }

    /// Nächsten verschlüsselten Record lesen: (Inhaltstyp, Daten)
    fn recv(&mut self) -> io::Result<(u8, Vec<u8>)> {
        loop {
            let (typ, mut body) = read_record(&mut self.sock)?;
            match typ {
                20 => continue,
                21 => return Err(alert(&body)),
                23 => {}
                _ => return Err(err("unverschlüsselter Record mitten in der Verbindung")),
            }
            let len = body.len();
            let hdr = [23, 3, 3, (len >> 8) as u8, len as u8];
            let n = self.rd.nonce();
            if !self.rd.gcm.open(&n, &hdr, &mut body) {
                return Err(err("Record ließ sich nicht entschlüsseln (Daten verfälscht?)"));
            }
            while body.last() == Some(&0) {
                body.pop();
            }
            let inner = body.pop().ok_or_else(|| err("leerer Record"))?;
            return Ok((inner, body));
        }
    }

    fn next_handshake(&mut self) -> io::Result<Vec<u8>> {
        loop {
            if let Some(m) = take_msg(&mut self.hs) {
                return Ok(m);
            }
            let (typ, body) = self.recv()?;
            match typ {
                22 => self.hs.extend_from_slice(&body),
                21 => return Err(alert(&body)),
                _ => return Err(err("unerwarteter Inhalt im Handshake")),
            }
        }
    }

    /// Nachrichten nach dem Handshake (Tickets, Schlüsselwechsel)
    fn post_handshake(&mut self) -> io::Result<()> {
        while let Some(m) = take_msg(&mut self.hs) {
            match m[0] {
                4 => {} // NewSessionTicket – keine Wiederaufnahme
                24 => {
                    let s = self.suite;
                    self.rd_secret = s.expand_label(&self.rd_secret, "traffic upd", &[], s.hlen());
                    self.rd = Keys::new(s, &self.rd_secret);
                    if m.get(4) == Some(&1) {
                        self.send(22, &handshake(24, &[0]))?;
                        self.wr_secret = s.expand_label(&self.wr_secret, "traffic upd", &[], s.hlen());
                        self.wr = Keys::new(s, &self.wr_secret);
                    }
                }
                x => return Err(err(format!("unerwartete Nachricht {x} nach dem Handshake"))),
            }
        }
        Ok(())
    }

    /// Verbindung sauber beenden
    pub fn close(&mut self) {
        let _ = self.send(21, &[1, 0]);
    }
}

impl<S: Read + Write> Read for Tls<S> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.pos >= self.buf.len() {
            if self.eof {
                return Ok(0);
            }
            let (typ, body) = match self.recv() {
                Ok(r) => r,
                // Viele Server schließen ohne close_notify; HTTP prüft die Länge selbst.
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                    self.eof = true;
                    return Ok(0);
                }
                Err(e) => return Err(e),
            };
            match typ {
                23 => {
                    self.buf = body;
                    self.pos = 0;
                }
                22 => {
                    self.hs.extend_from_slice(&body);
                    self.post_handshake()?;
                }
                21 => {
                    if body.get(1) == Some(&0) {
                        self.eof = true;
                    } else {
                        return Err(alert(&body));
                    }
                }
                _ => return Err(err("unerwarteter Inhalt")),
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

impl<S: Read + Write> Write for Tls<S> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.send(23, data)?;
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.sock.flush()
    }
}

fn read_record<S: Read>(sock: &mut S) -> io::Result<(u8, Vec<u8>)> {
    let mut hdr = [0u8; 5];
    sock.read_exact(&mut hdr)?;
    let len = u16::from_be_bytes([hdr[3], hdr[4]]) as usize;
    if len > 16384 + 256 {
        return Err(err("Record zu groß"));
    }
    let mut body = vec![0u8; len];
    sock.read_exact(&mut body)?;
    Ok((hdr[0], body))
}

/// Eine vollständige Handshake-Nachricht aus dem Puffer nehmen
fn take_msg(buf: &mut Vec<u8>) -> Option<Vec<u8>> {
    let len = u24be(buf, 1)?;
    if buf.len() < 4 + len {
        return None;
    }
    let rest = buf.split_off(4 + len);
    Some(std::mem::replace(buf, rest))
}

fn alert(body: &[u8]) -> io::Error {
    let d = body.get(1).copied().unwrap_or(0);
    let what = match d {
        40 => "Handshake abgelehnt",
        42 | 43 | 44 | 45 | 46 => "Zertifikatsproblem",
        47 => "ungültiger Parameter",
        70 => "Protokollversion nicht unterstützt (Server kann kein TLS 1.3?)",
        71 => "Verschlüsselung zu schwach",
        80 => "interner Fehler beim Server",
        112 => "unbekannter Servername",
        _ => "Fehler",
    };
    err(format!("Server meldet: {what} (Alarm {d})"))
}

fn parse_server_hello(m: &[u8]) -> Option<(Suite, [u8; 32])> {
    if m[0] != 2 {
        return None;
    }
    let b = &m[4..];
    if b.get(2..34)? == HRR {
        return None; // HelloRetryRequest: Server will eine andere Kurve
    }
    let sid = *b.get(34)? as usize;
    let mut i = 35 + sid;
    let suite = match u16be(b, i)? {
        0x1301 => Suite::Aes128,
        0x1302 => Suite::Aes256,
        _ => return None,
    };
    i += 3;
    let elen = u16be(b, i)?;
    let mut e = b.get(i + 2..i + 2 + elen)?;
    let (mut version, mut key) = (false, None);
    while e.len() >= 4 {
        let typ = u16be(e, 0)?;
        let len = u16be(e, 2)?;
        let d = e.get(4..4 + len)?;
        match typ {
            43 => version = d == [3, 4],
            51 => {
                if u16be(d, 0)? == 0x1d && u16be(d, 2)? == 32 {
                    key = Some(d.get(4..36)?.try_into().ok()?);
                }
            }
            _ => {}
        }
        e = &e[4 + len..];
    }
    if !version {
        return None;
    }
    Some((suite, key?))
}

fn parse_certificates(m: &[u8]) -> Option<Vec<Vec<u8>>> {
    let b = &m[4..];
    let ctx = *b.first()? as usize;
    let mut i = 1 + ctx;
    let total = u24be(b, i)?;
    i += 3;
    let end = i + total;
    let mut out = Vec::new();
    while i < end {
        let len = u24be(b, i)?;
        out.push(b.get(i + 3..i + 3 + len)?.to_vec());
        i += 3 + len;
        let elen = u16be(b, i)?;
        i += 2 + elen;
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod order_tests {
    use super::step;

    fn run(m: &[u8]) -> bool {
        m.iter().try_fold(0, |s, t| step(s, *t)) == Some(5)
    }

    #[test]
    fn kein_schritt_darf_fehlen() {
        assert!(run(&[8, 11, 15, 20]) && run(&[8, 13, 11, 15, 20]));
        for bad in [&[8, 11, 20][..], &[8, 20], &[8, 15, 20], &[8, 11, 15, 11, 20], &[11, 15, 20], &[8, 8, 11, 15, 20], &[8, 11, 13, 15, 20], &[20]] {
            assert!(!run(bad), "{bad:?}");
        }
    }
}
