//! WPA2-Personal (IEEE 802.11i): RSN-Element, EAPOL-Key-Rahmen, Vier-Wege-Handshake.
//!
//! Unterstützt AKM PSK (00-0F-AC:2) mit CCMP; Schlüsselbeschreibung Version 2
//! (HMAC-SHA1-MIC, AES Key Wrap). Netze, die nur WPA3/SAE oder geschützte
//! Management-Rahmen (PMF) verlangen, erkennt `Rsn::supported` als nicht unterstützt.

use lucent_crypto::aes;
use lucent_crypto::sha1::{prf_sha1, Sha1};
use lucent_crypto::sha2::hmac;

pub const OUI: [u8; 3] = [0x00, 0x0f, 0xac];
pub const CIPHER_TKIP: u32 = 0x000f_ac02;
pub const CIPHER_CCMP: u32 = 0x000f_ac04;
pub const AKM_PSK: u32 = 0x000f_ac02;
pub const AKM_SAE: u32 = 0x000f_ac08;
pub const CIPHER_BIP_CMAC: u32 = 0x000f_ac06;
/// RSN-Fähigkeiten: Schutz der Verwaltungsrahmen (PMF) möglich / verlangt
pub const CAP_MFPC: u16 = 0x80;
pub const CAP_MFPR: u16 = 0x40;

/// Inhalt eines RSN-Elements (Element-ID 48)
#[derive(Clone, Debug, PartialEq)]
pub struct Rsn {
    pub group: u32,
    pub pairwise: Vec<u32>,
    pub akm: Vec<u32>,
    pub caps: u16,
}

fn suite(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

impl Rsn {
    /// Inhalt des Elements (ohne ID und Länge)
    pub fn parse(d: &[u8]) -> Option<Rsn> {
        if d.len() < 2 || u16::from_le_bytes([d[0], d[1]]) != 1 {
            return None;
        }
        let mut p = 2;
        let mut r = Rsn { group: CIPHER_CCMP, pairwise: vec![CIPHER_CCMP], akm: vec![AKM_PSK], caps: 0 };
        if d.len() >= p + 4 {
            r.group = suite(&d[p..]);
            p += 4;
        }
        let list = |p: &mut usize| -> Option<Vec<u32>> {
            if d.len() < *p + 2 {
                return None;
            }
            let n = u16::from_le_bytes([d[*p], d[*p + 1]]) as usize;
            *p += 2;
            if d.len() < *p + 4 * n {
                return None;
            }
            let v = (0..n).map(|i| suite(&d[*p + 4 * i..])).collect();
            *p += 4 * n;
            Some(v)
        };
        if let Some(v) = list(&mut p) {
            r.pairwise = v;
        }
        if let Some(v) = list(&mut p) {
            r.akm = v;
        }
        if d.len() >= p + 2 {
            r.caps = u16::from_le_bytes([d[p], d[p + 1]]);
        }
        Some(r)
    }

    /// Kann der Client sich verbinden? (PSK + CCMP, PMF nicht verlangt)
    pub fn supported(&self) -> bool {
        let mfp_required = self.caps & 0x40 != 0;
        self.akm.contains(&AKM_PSK) && self.pairwise.contains(&CIPHER_CCMP) && (self.group == CIPHER_CCMP || self.group == CIPHER_TKIP) && !mfp_required
    }

    pub fn is_sae_only(&self) -> bool {
        self.akm.contains(&AKM_SAE) && !self.akm.contains(&AKM_PSK)
    }

    /// WPA3-Personal (SAE + CCMP, PMF möglich)
    pub fn sae_supported(&self) -> bool {
        self.akm.contains(&AKM_SAE) && self.pairwise.contains(&CIPHER_CCMP) && self.group == CIPHER_CCMP && self.caps & CAP_MFPC != 0
    }

    /// Unser RSN-Element für die Anmeldung (mit ID und Länge)
    pub fn ours(group: u32) -> Vec<u8> {
        Self::ours_with(group, AKM_PSK, 0)
    }

    pub fn ours_with(group: u32, akm: u32, caps: u16) -> Vec<u8> {
        let mut e = vec![48, 20, 1, 0];
        e.extend_from_slice(&group.to_be_bytes());
        e.extend_from_slice(&[1, 0]);
        e.extend_from_slice(&CIPHER_CCMP.to_be_bytes());
        e.extend_from_slice(&[1, 0]);
        e.extend_from_slice(&akm.to_be_bytes());
        e.extend_from_slice(&caps.to_le_bytes());
        e
    }
}

/// Informationselemente (ID, Inhalt)
pub fn ies(mut b: &[u8]) -> Vec<(u8, &[u8])> {
    let mut out = Vec::new();
    while b.len() >= 2 {
        let (id, len) = (b[0], b[1] as usize);
        if b.len() < 2 + len {
            break;
        }
        out.push((id, &b[2..2 + len]));
        b = &b[2 + len..];
    }
    out
}

// Schlüsselinformation
const KI_VER2: u16 = 2;
const KI_PAIRWISE: u16 = 1 << 3;
const KI_INSTALL: u16 = 1 << 6;
const KI_ACK: u16 = 1 << 7;
const KI_MIC: u16 = 1 << 8;
const KI_SECURE: u16 = 1 << 9;
const KI_ENC: u16 = 1 << 12;

/// EAPOL-Key-Rahmen (ab dem EAPOL-Kopf)
#[derive(Clone, Debug)]
pub struct Key {
    pub info: u16,
    pub key_len: u16,
    pub replay: [u8; 8],
    pub nonce: [u8; 32],
    pub rsc: [u8; 8],
    pub mic: [u8; 16],
    pub data: Vec<u8>,
}

impl Key {
    pub fn parse(f: &[u8]) -> Option<Key> {
        // Kopf: Version, Typ 3 (Key), Länge; dann Beschreibungstyp 2 (RSN)
        if f.len() < 99 || f[1] != 3 || f[4] != 2 {
            return None;
        }
        let body_len = u16::from_be_bytes([f[2], f[3]]) as usize;
        if f.len() < 4 + body_len {
            return None;
        }
        let k = &f[4..];
        let dlen = u16::from_be_bytes([k[93], k[94]]) as usize;
        if k.len() < 95 + dlen {
            return None;
        }
        Some(Key {
            info: u16::from_be_bytes([k[1], k[2]]),
            key_len: u16::from_be_bytes([k[3], k[4]]),
            replay: k[5..13].try_into().unwrap(),
            nonce: k[13..45].try_into().unwrap(),
            rsc: k[61..69].try_into().unwrap(),
            mic: k[77..93].try_into().unwrap(),
            data: k[95..95 + dlen].to_vec(),
        })
    }

    /// Rahmen bauen (MIC zunächst null)
    pub fn build(&self) -> Vec<u8> {
        let mut k = vec![2u8];
        k.extend_from_slice(&self.info.to_be_bytes());
        k.extend_from_slice(&self.key_len.to_be_bytes());
        k.extend_from_slice(&self.replay);
        k.extend_from_slice(&self.nonce);
        k.extend_from_slice(&[0; 16]); // IV
        k.extend_from_slice(&self.rsc);
        k.extend_from_slice(&[0; 8]);
        k.extend_from_slice(&self.mic);
        k.extend_from_slice(&(self.data.len() as u16).to_be_bytes());
        k.extend_from_slice(&self.data);
        let mut f = vec![2u8, 3];
        f.extend_from_slice(&(k.len() as u16).to_be_bytes());
        f.extend_from_slice(&k);
        f
    }
}

/// MIC: HMAC-SHA1 (WPA2, Version 2) oder AES-CMAC (SAE, Version 0)
fn mic_of(kck: &[u8], frame: &[u8], cmac: bool) -> [u8; 16] {
    let mut z = frame.to_vec();
    z[81..97].fill(0);
    if cmac {
        return aes::cmac(kck[..16].try_into().unwrap(), &z);
    }
    hmac::<Sha1>(kck, &[&z])[..16].try_into().unwrap()
}

/// Gruppenschlüssel für Verwaltungsrahmen (PMF): Schlüssel, Index, IPN
pub type Igtk = Option<(Vec<u8>, u8, [u8; 6])>;

/// Ergebnis eines Handshake-Schritts
#[derive(Debug, PartialEq)]
pub enum Step {
    /// Antwort an den Zugangspunkt senden
    Send(Vec<u8>),
    /// Antwort senden, danach Schlüssel setzen: (TK, GTK, GTK-Index, GTK-RSC)
    SendAndInstall(Vec<u8>, [u8; 16], Vec<u8>, u8, [u8; 6], Igtk),
    /// Gruppenschlüssel erneuert: Antwort senden, GTK setzen
    SendAndGroup(Vec<u8>, Vec<u8>, u8, [u8; 6], Igtk),
    Ignore,
    /// MIC falsch – meist ein falsches Passwort
    BadMic,
}

/// Zustand des Handshakes für eine Verbindung
pub struct Handshake {
    pmk: [u8; 32],
    aa: [u8; 6],
    spa: [u8; 6],
    our_rsn: Vec<u8>,
    snonce: [u8; 32],
    anonce: Option<[u8; 32]>,
    ptk: Option<Vec<u8>>,
    replay: Option<[u8; 8]>,
    pub done: bool,
    /// AKM SAE: Schlüsselableitung mit SHA-256, MIC mit AES-CMAC, Deskriptor-Version 0
    sae: bool,
}

impl Handshake {
    pub fn new(pmk: [u8; 32], aa: [u8; 6], spa: [u8; 6], our_rsn: Vec<u8>, snonce: [u8; 32]) -> Handshake {
        Handshake { pmk, aa, spa, our_rsn, snonce, anonce: None, ptk: None, replay: None, done: false, sae: false }
    }

    pub fn new_sae(pmk: [u8; 32], aa: [u8; 6], spa: [u8; 6], our_rsn: Vec<u8>, snonce: [u8; 32]) -> Handshake {
        Handshake { sae: true, ..Self::new(pmk, aa, spa, our_rsn, snonce) }
    }

    /// Unsere Antwort mit der Passwort-Probe ist hinaus: Schweigt der Zugangspunkt danach oder
    /// trennt er, stimmte sie für ihn nicht. Vorher sagt ein Abbruch nichts über das Passwort.
    pub fn proven(&self) -> bool {
        self.ptk.is_some()
    }

    fn ver(&self) -> u16 {
        if self.sae { 0 } else { KI_VER2 }
    }

    fn derive(&self, anonce: &[u8; 32]) -> Vec<u8> {
        let (a1, a2) = if self.aa < self.spa { (self.aa, self.spa) } else { (self.spa, self.aa) };
        let (n1, n2) = if anonce[..] < self.snonce[..] { (anonce, &self.snonce) } else { (&self.snonce, anonce) };
        let mut data = Vec::with_capacity(76);
        data.extend_from_slice(&a1);
        data.extend_from_slice(&a2);
        data.extend_from_slice(n1);
        data.extend_from_slice(n2);
        if self.sae {
            return super::sae::kdf_sha256(&self.pmk, b"Pairwise key expansion", &data, 384);
        }
        prf_sha1(&self.pmk, b"Pairwise key expansion", &data, 48)
    }

    fn fresh(&self, replay: &[u8; 8]) -> bool {
        self.replay.is_none_or(|r| replay > &r)
    }

    /// GTK aus den (entschlüsselten) Schlüsseldaten
    fn gtk(data: &[u8]) -> Option<(Vec<u8>, u8)> {
        for (id, d) in ies(data) {
            if id == 0xdd && d.len() > 6 && d[..3] == OUI && d[3] == 1 {
                return Some((d[6..].to_vec(), d[4] & 3));
            }
        }
        None
    }

    /// IGTK-KDE (Typ 9): Index, IPN, Schlüssel
    fn igtk(data: &[u8]) -> Igtk {
        for (id, d) in ies(data) {
            if id == 0xdd && d.len() >= 4 + 8 + 16 && d[..3] == OUI && d[3] == 9 {
                let idx = u16::from_le_bytes([d[4], d[5]]) as u8;
                return Some((d[12..].to_vec(), idx, d[6..12].try_into().unwrap()));
            }
        }
        None
    }

    fn reply(&self, info: u16, replay: [u8; 8], nonce: [u8; 32], data: Vec<u8>, kck: &[u8]) -> Vec<u8> {
        let k = Key { info, key_len: 0, replay, nonce, rsc: [0; 8], mic: [0; 16], data };
        let mut f = k.build();
        let mic = mic_of(kck, &f, self.sae);
        f[81..97].copy_from_slice(&mic);
        f
    }

    /// Eingehenden EAPOL-Rahmen verarbeiten
    pub fn input(&mut self, frame: &[u8]) -> Step {
        let Some(k) = Key::parse(frame) else { return Step::Ignore };
        if k.info & 7 != self.ver() || k.info & KI_ACK == 0 || !self.fresh(&k.replay) {
            return Step::Ignore;
        }
        let pairwise = k.info & KI_PAIRWISE != 0;
        if pairwise && k.info & KI_MIC == 0 {
            // Nachricht 1: ANonce, PTK ableiten, Nachricht 2 mit unserem RSN-Element
            let ptk = self.derive(&k.nonce);
            let f = self.reply(self.ver() | KI_PAIRWISE | KI_MIC, k.replay, self.snonce, self.our_rsn.clone(), &ptk[..16]);
            self.anonce = Some(k.nonce);
            self.ptk = Some(ptk);
            self.replay = Some(k.replay);
            return Step::Send(f);
        }
        let Some(ptk) = self.ptk.clone() else { return Step::Ignore };
        if mic_of(&ptk[..16], frame, self.sae) != k.mic {
            return Step::BadMic;
        }
        self.replay = Some(k.replay);
        if k.info & KI_ENC == 0 {
            return Step::Ignore;
        }
        let Some(plain) = aes::key_unwrap(&ptk[16..32], &k.data) else { return Step::Ignore };
        let Some((gtk, idx)) = Self::gtk(&plain) else { return Step::Ignore };
        let rsc: [u8; 6] = k.rsc[..6].try_into().unwrap();
        let igtk = Self::igtk(&plain);
        if pairwise {
            // Nachricht 3: ANonce muss gleich sein, dann Nachricht 4
            if Some(k.nonce) != self.anonce || k.info & KI_INSTALL == 0 {
                return Step::Ignore;
            }
            let f = self.reply(self.ver() | KI_PAIRWISE | KI_MIC | KI_SECURE, k.replay, [0; 32], Vec::new(), &ptk[..16]);
            self.done = true;
            let tk: [u8; 16] = ptk[32..48].try_into().unwrap();
            Step::SendAndInstall(f, tk, gtk, idx, rsc, igtk)
        } else {
            // Gruppenschlüssel-Handshake (Erneuerung)
            let f = self.reply(self.ver() | KI_MIC | KI_SECURE, k.replay, [0; 32], Vec::new(), &ptk[..16]);
            Step::SendAndGroup(f, gtk, idx, rsc, igtk)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lucent_crypto::sha1::wpa_psk;

    /// Spielt den Zugangspunkt nach (gleiche Rechnung von der anderen Seite).
    struct Ap {
        pmk: [u8; 32],
        aa: [u8; 6],
        spa: [u8; 6],
        anonce: [u8; 32],
        ptk: Vec<u8>,
    }

    impl Ap {
        fn msg1(&self) -> Vec<u8> {
            Key { info: KI_VER2 | KI_PAIRWISE | KI_ACK, key_len: 16, replay: [0, 0, 0, 0, 0, 0, 0, 1], nonce: self.anonce, rsc: [0; 8], mic: [0; 16], data: vec![] }.build()
        }
        fn take2(&mut self, f: &[u8]) -> bool {
            let k = Key::parse(f).unwrap();
            let h = Handshake::new(self.pmk, self.aa, self.spa, vec![], k.nonce);
            self.ptk = h.derive(&self.anonce);
            mic_of(&self.ptk[..16], f, false) == k.mic && k.data == Rsn::ours(CIPHER_CCMP)
        }
        fn msg3(&self, gtk: &[u8]) -> Vec<u8> {
            let mut kd = Rsn::ours(CIPHER_CCMP);
            kd.extend_from_slice(&[0xdd, (6 + gtk.len()) as u8, 0, 0x0f, 0xac, 1, 1, 0]);
            kd.extend_from_slice(gtk);
            while kd.len() % 8 != 0 || kd.len() < 16 {
                kd.push(if kd.len() % 8 == 0 { 0 } else { 0xdd });
            }
            let enc = aes::key_wrap(&self.ptk[16..32], &kd);
            let k = Key { info: KI_VER2 | KI_PAIRWISE | KI_INSTALL | KI_ACK | KI_MIC | KI_SECURE | KI_ENC, key_len: 16, replay: [0, 0, 0, 0, 0, 0, 0, 2], nonce: self.anonce, rsc: [5, 0, 0, 0, 0, 0, 0, 0], mic: [0; 16], data: enc };
            let mut f = k.build();
            let m = mic_of(&self.ptk[..16], &f, false);
            f[81..97].copy_from_slice(&m);
            f
        }
    }

    #[test]
    fn vier_wege() {
        let pmk = wpa_psk("geheimes passwort", b"LucentTest");
        let (aa, spa) = ([2, 0, 0, 0, 0, 1], [2, 0, 0, 0, 1, 0]);
        let mut ap = Ap { pmk, aa, spa, anonce: [7; 32], ptk: vec![] };
        let mut sta = Handshake::new(pmk, aa, spa, Rsn::ours(CIPHER_CCMP), [9; 32]);
        let Step::Send(m2) = sta.input(&ap.msg1()) else { panic!("keine Nachricht 2") };
        assert!(ap.take2(&m2), "MIC von Nachricht 2 falsch");
        let gtk = [0x42u8; 16];
        match sta.input(&ap.msg3(&gtk)) {
            Step::SendAndInstall(m4, tk, g, idx, rsc, _) => {
                assert_eq!(tk[..], ap.ptk[32..48]);
                assert_eq!(g, gtk);
                assert_eq!(idx, 1);
                assert_eq!(rsc, [5, 0, 0, 0, 0, 0]);
                let k = Key::parse(&m4).unwrap();
                assert_eq!(mic_of(&ap.ptk[..16], &m4, false), k.mic);
            }
            s => panic!("unerwartet: {s:?}"),
        }
        // Wiederholte Nachricht 3 (gleicher Zähler) wird ignoriert
        assert_eq!(sta.input(&ap.msg3(&gtk)), Step::Ignore);
    }

    #[test]
    fn falsches_passwort() {
        let (aa, spa) = ([2, 0, 0, 0, 0, 1], [2, 0, 0, 0, 1, 0]);
        let mut ap = Ap { pmk: wpa_psk("richtig123", b"X"), aa, spa, anonce: [7; 32], ptk: vec![] };
        let mut sta = Handshake::new(wpa_psk("falsch456", b"X"), aa, spa, Rsn::ours(CIPHER_CCMP), [9; 32]);
        let Step::Send(m2) = sta.input(&ap.msg1()) else { panic!() };
        assert!(!ap.take2(&m2));
    }

    #[test]
    fn rsn_lesen() {
        let e = Rsn::ours(CIPHER_CCMP);
        let r = Rsn::parse(&e[2..]).unwrap();
        assert!(r.supported());
        let mut sae = e.clone();
        sae[2 + 14..2 + 18].copy_from_slice(&AKM_SAE.to_be_bytes());
        let r = Rsn::parse(&sae[2..]).unwrap();
        assert!(!r.supported() && r.is_sae_only());
    }
}
