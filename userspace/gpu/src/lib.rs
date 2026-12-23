//! Nachrichten zwischen Oberfläche und Hilfsprogramm `lucent-gpu` (SOCK_SEQPACKET, eine
//! Nachricht je Paket). Beide Seiten stammen aus demselben Bau, daher feste Strukturen.

/// Prüfen, welche Modifier lesbar sind: Es folgt eine Liste von u64
pub const PROBE: u32 = 1;
/// Puffer lesen: Dateideskriptoren sind die Ebenen und zuletzt der Zielspeicher
pub const READ: u32 = 2;

/// „XR24“ und „AR24“
pub const XRGB: u32 = u32::from_le_bytes(*b"XR24");
pub const ARGB: u32 = u32::from_le_bytes(*b"AR24");

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Req {
    pub kind: u32,
    pub seq: u32,
    pub w: u32,
    pub h: u32,
    pub format: u32,
    pub planes: u32,
    pub offsets: [u32; 4],
    pub strides: [u32; 4],
    pub modifier: u64,
    /// Nummer des Zielspeichers: bekannte bleiben eingeblendet
    pub slot: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Reply {
    pub kind: u32,
    pub seq: u32,
    /// READ: 1 = gelesen. PROBE: Bit je Modifier der Anfrage
    pub ok: u64,
}

/// Nur Zahlen ohne Lücken: als Bytes verschicken
pub trait Plain: Copy + Default {
    fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self as *const Self as *const u8, std::mem::size_of::<Self>()) }
    }
    fn read(b: &[u8]) -> Option<Self> {
        let mut v = Self::default();
        let n = std::mem::size_of::<Self>();
        let src = b.get(..n)?;
        unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), &mut v as *mut Self as *mut u8, n) };
        Some(v)
    }
}
impl Plain for Req {}
impl Plain for Reply {}
