//! Bildschirmausgabe über DRM/KMS – direkt per ioctl, ohne libdrm.
//!
//! * Zwei „Dumb Buffer“ im Grafikspeicher, abwechselnd angezeigt (Page Flip, ohne Tearing)
//! * Es wird nur der geänderte Bereich aus dem Arbeitsspeicher-Bild kopiert
//! * Vollbildspiele: GPU-Puffer (dmabuf) der App direkt anzeigen, ganz ohne Kopie
//! * Hardware-Mauszeiger: Mausbewegungen kosten kein Neuzeichnen

use crate::gpu::{Card, Dma, Use};
use lsys::{io, ioctl, iow, iowr, Errno};
use lucent_ui::{Image, Rect};
use std::mem::size_of;
use std::rc::{Rc, Weak};

const DRM: u8 = b'd';

#[repr(C)]
#[derive(Default)]
struct CardRes {
    fb_ptr: u64,
    crtc_ptr: u64,
    conn_ptr: u64,
    enc_ptr: u64,
    count_fbs: u32,
    count_crtcs: u32,
    count_conns: u32,
    count_encs: u32,
    min_w: u32,
    max_w: u32,
    min_h: u32,
    max_h: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ModeInfo {
    pub clock: u32,
    pub hdisplay: u16,
    pub hsync_start: u16,
    pub hsync_end: u16,
    pub htotal: u16,
    pub hskew: u16,
    pub vdisplay: u16,
    pub vsync_start: u16,
    pub vsync_end: u16,
    pub vtotal: u16,
    pub vscan: u16,
    pub vrefresh: u32,
    pub flags: u32,
    pub ty: u32,
    pub name: [u8; 32],
}

#[repr(C)]
struct GetConnector {
    enc_ptr: u64,
    modes_ptr: u64,
    props_ptr: u64,
    prop_values_ptr: u64,
    count_modes: u32,
    count_props: u32,
    count_encs: u32,
    encoder_id: u32,
    connector_id: u32,
    connector_type: u32,
    connector_type_id: u32,
    connection: u32,
    mm_w: u32,
    mm_h: u32,
    subpixel: u32,
    pad: u32,
}

#[repr(C)]
#[derive(Default)]
struct GetEncoder {
    encoder_id: u32,
    encoder_type: u32,
    crtc_id: u32,
    possible_crtcs: u32,
    possible_clones: u32,
}

#[repr(C)]
struct Crtc {
    set_conns_ptr: u64,
    count_conns: u32,
    crtc_id: u32,
    fb_id: u32,
    x: u32,
    y: u32,
    gamma_size: u32,
    mode_valid: u32,
    mode: ModeInfo,
}

#[repr(C)]
#[derive(Default)]
struct CreateDumb {
    height: u32,
    width: u32,
    bpp: u32,
    flags: u32,
    handle: u32,
    pitch: u32,
    size: u64,
}

#[repr(C)]
#[derive(Default)]
struct MapDumb {
    handle: u32,
    pad: u32,
    offset: u64,
}

#[repr(C)]
#[derive(Default)]
struct FbCmd {
    fb_id: u32,
    width: u32,
    height: u32,
    pitch: u32,
    bpp: u32,
    depth: u32,
    handle: u32,
}

#[repr(C)]
#[derive(Default)]
struct PageFlip {
    crtc_id: u32,
    fb_id: u32,
    flags: u32,
    reserved: u32,
    user_data: u64,
}

#[repr(C)]
#[derive(Default)]
struct DirtyCmd {
    fb_id: u32,
    flags: u32,
    color: u32,
    num_clips: u32,
    clips_ptr: u64,
}

#[repr(C)]
#[derive(Default)]
struct Cursor2 {
    flags: u32,
    crtc_id: u32,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    handle: u32,
    hot_x: i32,
    hot_y: i32,
}

#[repr(C)]
#[derive(Default)]
struct FbCmd2 {
    fb_id: u32,
    width: u32,
    height: u32,
    format: u32,
    flags: u32,
    handles: [u32; 4],
    pitches: [u32; 4],
    offsets: [u32; 4],
    modifiers: [u64; 4],
}

#[repr(C)]
#[derive(Default)]
struct PrimeHandle {
    handle: u32,
    flags: u32,
    fd: i32,
}

#[repr(C)]
#[derive(Default)]
struct GemClose {
    handle: u32,
    pad: u32,
}

#[repr(C)]
#[derive(Default)]
struct ClientCap {
    cap: u64,
    value: u64,
}

#[repr(C)]
#[derive(Default)]
struct PlaneRes {
    ptr: u64,
    count: u32,
}

#[repr(C)]
#[derive(Default)]
struct GetPlane {
    plane_id: u32,
    crtc_id: u32,
    fb_id: u32,
    possible_crtcs: u32,
    gamma_size: u32,
    count_formats: u32,
    formats_ptr: u64,
}

#[repr(C)]
#[derive(Default)]
struct ObjProps {
    props_ptr: u64,
    values_ptr: u64,
    count: u32,
    obj_id: u32,
    obj_type: u32,
}

#[repr(C)]
#[derive(Default)]
struct GetBlob {
    blob_id: u32,
    length: u32,
    data: u64,
}

const GEM_CLOSE: usize = iow(DRM, 0x09, size_of::<GemClose>());
const SET_CLIENT_CAP: usize = iow(DRM, 0x0d, size_of::<ClientCap>());
const PRIME_FD_TO_HANDLE: usize = iowr(DRM, 0x2e, size_of::<PrimeHandle>());
const GET_BLOB: usize = iowr(DRM, 0xAC, size_of::<GetBlob>());
const RM_FB: usize = iowr(DRM, 0xAF, size_of::<u32>());
const GET_PLANES: usize = iowr(DRM, 0xB5, size_of::<PlaneRes>());
const GET_PLANE: usize = iowr(DRM, 0xB6, size_of::<GetPlane>());
const ADD_FB2: usize = iowr(DRM, 0xB8, size_of::<FbCmd2>());
const OBJ_PROPS: usize = iowr(DRM, 0xB9, size_of::<ObjProps>());
const FB_MODIFIERS: u32 = 2;
const OBJECT_PLANE: u32 = 0xeeee_eeee;

const SET_MASTER: usize = io(DRM, 0x1e);
const GET_RESOURCES: usize = iowr(DRM, 0xA0, size_of::<CardRes>());
const GET_CRTC: usize = iowr(DRM, 0xA1, size_of::<Crtc>());
const SET_GAMMA: usize = iowr(DRM, 0xA5, size_of::<CrtcLut>());

#[repr(C)]
struct CrtcLut {
    crtc_id: u32,
    gamma_size: u32,
    red: u64,
    green: u64,
    blue: u64,
}

const SET_CRTC: usize = iowr(DRM, 0xA2, size_of::<Crtc>());
const GET_ENCODER: usize = iowr(DRM, 0xA6, size_of::<GetEncoder>());
const GET_CONNECTOR: usize = iowr(DRM, 0xA7, size_of::<GetConnector>());
const ADD_FB: usize = iowr(DRM, 0xAE, size_of::<FbCmd>());
const PAGE_FLIP: usize = iowr(DRM, 0xB0, size_of::<PageFlip>());
const DIRTY_FB: usize = iowr(DRM, 0xB1, size_of::<DirtyCmd>());
const CREATE_DUMB: usize = iowr(DRM, 0xB2, size_of::<CreateDumb>());
const MAP_DUMB: usize = iowr(DRM, 0xB3, size_of::<MapDumb>());
const GET_PROPERTY: usize = iowr(DRM, 0xAA, size_of::<GetProperty>());
const SET_CONN_PROPERTY: usize = iowr(DRM, 0xAB, size_of::<ConnSetProperty>());

#[repr(C)]
struct GetProperty {
    values_ptr: u64,
    enum_blob_ptr: u64,
    prop_id: u32,
    flags: u32,
    name: [u8; 32],
    count_values: u32,
    count_enum_blobs: u32,
}

#[repr(C)]
struct ConnSetProperty {
    value: u64,
    prop_id: u32,
    connector_id: u32,
}
const CURSOR2: usize = iowr(DRM, 0xBB, size_of::<Cursor2>());

const CURSOR_BO: u32 = 1;
const CURSOR_MOVE: u32 = 2;
const FLIP_EVENT: u32 = 1;
const EVENT_FLIP_COMPLETE: u32 = 2;
const MODE_TYPE_PREFERRED: u32 = 1 << 3;

struct Buffer {
    fb: u32,
    map: *mut u32,
    size: usize,
    pitch_px: usize,
    /// Bereich, der in diesem Puffer noch veraltet ist.
    stale: Rect,
}

pub struct Drm {
    pub fd: i32,
    pub width: i32,
    pub height: i32,
    pub refresh: u32,
    crtc: u32,
    bufs: Vec<Buffer>,
    front: usize,
    pub flip_pending: bool,
    can_flip: bool,
    cursor: Option<(u32, *mut u32, i32, i32)>, // (handle, map, hot_x, hot_y)
    conn: u32,
    /// Eigenschaft "DPMS" des Anschlusses (Bildschirm ein/aus)
    dpms: Option<u32>,
    pub screen_on: bool,
    /// Einträge der Farbtabelle (0: gibt es nicht) und eingestellte Helligkeit in Prozent
    gamma_size: u32,
    gamma: u8,
    /// Alle Modi des Bildschirms („BxH@Hz“), der bevorzugte und der aktive
    pub modes: Vec<String>,
    pub preferred: String,
    pub current: String,
    mode: ModeInfo,
    /// Render-Knoten und anzeigbare Kachelarten; None: keine GPU-Puffer
    pub card: Option<Card>,
    /// GPU-Puffer auf dem Bildschirm und der für den laufenden Seitenwechsel. Die App bekommt
    /// sie erst zurück, wenn der nächste Wechsel fertig ist.
    on: Option<Rc<Use>>,
    next: Option<Rc<Use>>,
    /// Angemeldete Puffer
    fbs: Vec<(Weak<Dma>, u32)>,
}

fn mode_name(m: &ModeInfo) -> String {
    format!("{}x{}@{}", m.hdisplay, m.vdisplay, m.vrefresh)
}

fn ioc<T>(fd: i32, req: usize, arg: &mut T) -> Result<usize, Errno> {
    unsafe { ioctl(fd, req, arg as *mut T as usize) }
}

impl Drm {
    /// Erste Grafikkarte mit angeschlossenem Bildschirm öffnen.
    /// `wanted`: Modus aus den Einstellungen („1920x1080@144“) oder leer/„auto“.
    pub fn open(wanted: &str) -> Result<Drm, String> {
        let mut cards: Vec<String> = std::fs::read_dir("/dev/dri")
            .map_err(|e| format!("/dev/dri: {e}"))?
            .flatten()
            .map(|e| e.path().to_string_lossy().into_owned())
            .filter(|p| p.contains("card"))
            .collect();
        cards.sort();
        let mut last = String::from("keine Grafikkarte gefunden");
        for c in cards {
            match Drm::open_card(&c, wanted) {
                Ok(d) => return Ok(d),
                Err(e) => last = format!("{c}: {e}"),
            }
        }
        Err(last)
    }

    fn open_card(path: &str, wanted: &str) -> Result<Drm, String> {
        let fd = lsys::open(path, lsys::O_RDWR | lsys::O_CLOEXEC, 0).map_err(|e| e.to_string())?;
        let _ = unsafe { ioctl(fd, SET_MASTER, 0) };

        // Ressourcen in zwei Schritten abfragen: erst Anzahl, dann Inhalte.
        let mut res = CardRes::default();
        ioc(fd, GET_RESOURCES, &mut res).map_err(|e| format!("Ressourcen: {e}"))?;
        let mut crtcs = vec![0u32; res.count_crtcs as usize];
        let mut conns = vec![0u32; res.count_conns as usize];
        let mut encs = vec![0u32; res.count_encs as usize];
        let mut fbs = vec![0u32; res.count_fbs as usize];
        res.crtc_ptr = crtcs.as_mut_ptr() as u64;
        res.conn_ptr = conns.as_mut_ptr() as u64;
        res.enc_ptr = encs.as_mut_ptr() as u64;
        res.fb_ptr = fbs.as_mut_ptr() as u64;
        ioc(fd, GET_RESOURCES, &mut res).map_err(|e| format!("Ressourcen: {e}"))?;

        for &conn_id in &conns {
            let Some((all, enc_id, conn_encs)) = Drm::probe_connector(fd, conn_id) else { continue };
            // Bevorzugter Modus, sonst der größte mit höchster Bildrate.
            let Some(pref) = all
                .iter()
                .find(|m| m.ty & MODE_TYPE_PREFERRED != 0)
                .or_else(|| all.iter().max_by_key(|m| (m.hdisplay as u32 * m.vdisplay as u32, m.vrefresh)))
                .copied()
            else {
                continue;
            };
            let mut names: Vec<(u32, u32, String)> = all.iter().map(|m| (m.hdisplay as u32 * m.vdisplay as u32, m.vrefresh, mode_name(m))).collect();
            names.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
            let mut modes: Vec<String> = Vec::new();
            for (_, _, n) in names {
                if !modes.contains(&n) {
                    modes.push(n);
                }
            }
            let mut tries = Vec::new();
            if let Some(m) = all.iter().find(|m| mode_name(m) == wanted.trim()) {
                tries.push(*m);
            }
            tries.push(pref);
            // Passenden CRTC finden: zuerst den des aktuellen Encoders, sonst einen möglichen.
            let mut crtc_id = 0;
            let try_enc = |eid: u32| -> Option<u32> {
                let mut e = GetEncoder { encoder_id: eid, ..Default::default() };
                ioc(fd, GET_ENCODER, &mut e).ok()?;
                if e.crtc_id != 0 {
                    return Some(e.crtc_id);
                }
                crtcs.iter().enumerate().find(|(i, _)| e.possible_crtcs & (1 << i) != 0).map(|(_, c)| *c)
            };
            if enc_id != 0 {
                crtc_id = try_enc(enc_id).unwrap_or(0);
            }
            if crtc_id == 0 {
                for e in conn_encs {
                    if let Some(c) = try_enc(e) {
                        crtc_id = c;
                        break;
                    }
                }
            }
            if crtc_id == 0 {
                continue;
            }

            // Gewünschten Modus versuchen; lehnt die Karte ihn ab, den bevorzugten.
            let mut chosen = None;
            let mut err = String::new();
            for mode in tries {
                let (w, h) = (mode.hdisplay as i32, mode.vdisplay as i32);
                let mut bufs = Vec::new();
                for _ in 0..2 {
                    bufs.push(Drm::create_buffer(fd, w, h)?);
                }
                // Ersten Puffer schwarz anzeigen.
                let mut conn = conn_id;
                let mut c = Crtc {
                    set_conns_ptr: &mut conn as *mut u32 as u64,
                    count_conns: 1,
                    crtc_id,
                    fb_id: bufs[0].fb,
                    x: 0,
                    y: 0,
                    gamma_size: 0,
                    mode_valid: 1,
                    mode,
                };
                match ioc(fd, SET_CRTC, &mut c) {
                    Ok(_) => {
                        chosen = Some((mode, bufs));
                        break;
                    }
                    Err(e) => err = format!("Modus {}: {e}", mode_name(&mode)),
                }
            }
            let Some((mode, bufs)) = chosen else { return Err(err) };
            let (w, h) = (mode.hdisplay as i32, mode.vdisplay as i32);
            let mut d = Drm {
                fd,
                width: w,
                height: h,
                refresh: mode.vrefresh.max(30),
                crtc: crtc_id,
                bufs,
                front: 0,
                flip_pending: false,
                can_flip: true,
                cursor: None,
                conn: conn_id,
                dpms: Drm::find_property(fd, conn_id, b"DPMS"),
                screen_on: true,
                gamma_size: {
                    let mut c: Crtc = lsys::zeroed_pod();
                    c.crtc_id = crtc_id;
                    ioc(fd, GET_CRTC, &mut c).map(|_| c.gamma_size).unwrap_or(0).min(4096)
                },
                gamma: 100,
                modes,
                preferred: mode_name(&pref),
                current: mode_name(&mode),
                mode,
                card: Drm::card(fd, path, crtc_id),
                on: None,
                next: None,
                fbs: Vec::new(),
            };
            d.init_cursor();
            return Ok(d);
        }
        lsys::close(fd);
        Err("kein Bildschirm angeschlossen".into())
    }

    fn find_property(fd: i32, conn: u32, name: &[u8]) -> Option<u32> {
        let mut c: GetConnector = lsys::zeroed_pod();
        c.connector_id = conn;
        ioc(fd, GET_CONNECTOR, &mut c).ok()?;
        let mut props = vec![0u32; c.count_props as usize];
        let mut vals = vec![0u64; c.count_props as usize];
        let mut modes: Vec<ModeInfo> = (0..c.count_modes).map(|_| lsys::zeroed_pod()).collect();
        let mut encs = vec![0u32; c.count_encs as usize];
        c.props_ptr = props.as_mut_ptr() as u64;
        c.prop_values_ptr = vals.as_mut_ptr() as u64;
        c.modes_ptr = modes.as_mut_ptr() as u64;
        c.enc_ptr = encs.as_mut_ptr() as u64;
        ioc(fd, GET_CONNECTOR, &mut c).ok()?;
        props.truncate(c.count_props as usize);
        props.into_iter().find(|&id| {
            let mut p: GetProperty = lsys::zeroed_pod();
            p.prop_id = id;
            ioc(fd, GET_PROPERTY, &mut p).is_ok() && p.name.split(|&b| b == 0).next() == Some(name)
        })
    }

    /// Bildschirm ein- oder ausschalten (DPMS). Solange er aus ist, wird nicht gezeichnet.
    /// Bild über die Farbtabelle der Grafikkarte abdunkeln, wenn der Bildschirm selbst nicht
    /// regelbar ist. Kostet keine Rechenzeit.
    pub fn set_gamma(&mut self, pct: u8) -> bool {
        self.gamma = pct.min(100);
        let n = self.gamma_size;
        if n < 2 {
            return false;
        }
        let f = self.gamma as u32;
        let ramp: Vec<u16> = (0..n).map(|i| (i * 65535 / (n - 1) * f / 100) as u16).collect();
        let p = ramp.as_ptr() as u64;
        let mut l = CrtcLut { crtc_id: self.crtc, gamma_size: n, red: p, green: p, blue: p };
        if let Err(e) = ioc(self.fd, SET_GAMMA, &mut l) {
            eprintln!("lucent-shell: Helligkeit über die Grafikkarte: {e}");
            return false;
        }
        true
    }

    pub fn set_screen(&mut self, on: bool) {
        if on == self.screen_on {
            return;
        }
        if let Some(prop) = self.dpms {
            let mut sp = ConnSetProperty { value: if on { 0 } else { 3 }, prop_id: prop, connector_id: self.conn };
            if let Err(e) = ioc(self.fd, SET_CONN_PROPERTY, &mut sp) {
                eprintln!("lucent-shell: Bildschirm {}: {e}", if on { "ein" } else { "aus" });
                return;
            }
        }
        self.screen_on = on;
        if let Some(u) = self.next.take() {
            self.on = Some(u);
        }
        if on && self.gamma < 100 {
            self.set_gamma(self.gamma);
        }
        // Ein ausstehender Seitenwechsel kommt bei ausgeschaltetem Bildschirm nicht mehr an.
        self.flip_pending = false;
    }

    fn probe_connector(fd: i32, id: u32) -> Option<(Vec<ModeInfo>, u32, Vec<u32>)> {
        let mut c: GetConnector = lsys::zeroed_pod();
        c.connector_id = id;
        ioc(fd, GET_CONNECTOR, &mut c).ok()?;
        if c.connection != 1 || c.count_modes == 0 {
            return None;
        }
        let mut modes: Vec<ModeInfo> = (0..c.count_modes).map(|_| lsys::zeroed_pod()).collect();
        let mut encs = vec![0u32; c.count_encs as usize];
        let mut props = vec![0u32; c.count_props as usize];
        let mut vals = vec![0u64; c.count_props as usize];
        c.modes_ptr = modes.as_mut_ptr() as u64;
        c.enc_ptr = encs.as_mut_ptr() as u64;
        c.props_ptr = props.as_mut_ptr() as u64;
        c.prop_values_ptr = vals.as_mut_ptr() as u64;
        ioc(fd, GET_CONNECTOR, &mut c).ok()?;
        modes.truncate(c.count_modes as usize);
        if modes.is_empty() {
            return None;
        }
        Some((modes, c.encoder_id, encs))
    }

    fn create_buffer(fd: i32, w: i32, h: i32) -> Result<Buffer, String> {
        let mut cd = CreateDumb { width: w as u32, height: h as u32, bpp: 32, ..Default::default() };
        ioc(fd, CREATE_DUMB, &mut cd).map_err(|e| format!("Puffer: {e}"))?;
        let mut fb = FbCmd { width: w as u32, height: h as u32, pitch: cd.pitch, bpp: 32, depth: 24, handle: cd.handle, ..Default::default() };
        ioc(fd, ADD_FB, &mut fb).map_err(|e| format!("Framebuffer: {e}"))?;
        let mut md = MapDumb { handle: cd.handle, ..Default::default() };
        ioc(fd, MAP_DUMB, &mut md).map_err(|e| format!("Puffer einblenden: {e}"))?;
        let map = unsafe { lsys::mmap(cd.size as usize, lsys::PROT_READ | lsys::PROT_WRITE, lsys::MAP_SHARED, fd, md.offset as usize) }
            .map_err(|e| format!("mmap: {e}"))? as *mut u32;
        unsafe { std::ptr::write_bytes(map, 0, cd.size as usize / 4) };
        Ok(Buffer { fb: fb.fb_id, map, size: cd.size as usize, pitch_px: cd.pitch as usize / 4, stale: Rect::new(0, 0, w, h) })
    }

    fn init_cursor(&mut self) {
        let Ok(b) = Drm::create_dumb_only(self.fd, 64, 64) else { return };
        let img = cursor_image(1.0);
        unsafe {
            for (i, p) in img.iter().enumerate() {
                *b.1.add(i) = *p;
            }
        }
        let mut c = Cursor2 { flags: CURSOR_BO, crtc_id: self.crtc, width: 64, height: 64, handle: b.0, hot_x: 1, hot_y: 1, ..Default::default() };
        if ioc(self.fd, CURSOR2, &mut c).is_ok() {
            self.cursor = Some((b.0, b.1, 1, 1));
        }
    }

    /// Bild und Hotspot des Hardware-Zeigers austauschen
    pub fn set_cursor_hot(&mut self, img: &[u32], hx: i32, hy: i32) {
        if let Some((h, map, ..)) = self.cursor {
            unsafe {
                for (i, p) in img.iter().take(64 * 64).enumerate() {
                    *map.add(i) = *p;
                }
            }
            // Gleicher Puffer: neu setzen, damit der Treiber das Bild übernimmt
            let mut c = Cursor2 { flags: CURSOR_BO, crtc_id: self.crtc, width: 64, height: 64, handle: h, hot_x: hx, hot_y: hy, ..Default::default() };
            let _ = ioc(self.fd, CURSOR2, &mut c);
            self.cursor = Some((h, map, hx, hy));
        }
    }

    fn create_dumb_only(fd: i32, w: u32, h: u32) -> Result<(u32, *mut u32), Errno> {
        let mut cd = CreateDumb { width: w, height: h, bpp: 32, ..Default::default() };
        ioc(fd, CREATE_DUMB, &mut cd)?;
        let mut md = MapDumb { handle: cd.handle, ..Default::default() };
        ioc(fd, MAP_DUMB, &mut md)?;
        let map = unsafe { lsys::mmap(cd.size as usize, lsys::PROT_READ | lsys::PROT_WRITE, lsys::MAP_SHARED, fd, md.offset as usize)? };
        Ok((cd.handle, map as *mut u32))
    }

    pub fn has_hw_cursor(&self) -> bool {
        self.cursor.is_some()
    }

    pub fn move_cursor(&mut self, x: i32, y: i32) {
        if let Some((_, _, hx, hy)) = self.cursor {
            let mut c = Cursor2 { flags: CURSOR_MOVE, crtc_id: self.crtc, x: x - hx, y: y - hy, ..Default::default() };
            let _ = ioc(self.fd, CURSOR2, &mut c);
        }
    }

    #[allow(dead_code)]
    pub fn hide_cursor(&mut self, hidden: bool) {
        if let Some((handle, _, hx, hy)) = self.cursor {
            let mut c = Cursor2 {
                flags: CURSOR_BO,
                crtc_id: self.crtc,
                width: 64,
                height: 64,
                handle: if hidden { 0 } else { handle },
                hot_x: hx,
                hot_y: hy,
                ..Default::default()
            };
            let _ = ioc(self.fd, CURSOR2, &mut c);
        }
    }

    /// Geänderten Bereich anzeigen. Mit Page Flip in den hinteren Puffer, sonst direkt.
    pub fn present(&mut self, img: &Image, damage: Rect) {
        let full = Rect::new(0, 0, self.width, self.height);
        let damage = damage.intersect(&full);
        let target = if self.can_flip { 1 - self.front } else { self.front };
        let region = damage.union(&self.bufs[target].stale).intersect(&full);
        copy_region(img, &self.bufs[target], region);
        self.bufs[target].stale = Rect::default();
        let other = 1 - target;
        self.bufs[other].stale = self.bufs[other].stale.union(&damage);

        if self.can_flip {
            let mut pf = PageFlip { crtc_id: self.crtc, fb_id: self.bufs[target].fb, flags: FLIP_EVENT, ..Default::default() };
            match ioc(self.fd, PAGE_FLIP, &mut pf) {
                Ok(_) => {
                    self.front = target;
                    self.flip_pending = true;
                    self.next = None;
                    return;
                }
                Err(Errno::EBUSY) => {
                    // Vorheriger Flip noch nicht fertig – der Bereich bleibt im Ziel aktuell,
                    // der nächste present() holt das nach.
                    self.bufs[target].stale = self.bufs[target].stale.union(&region);
                    return;
                }
                // Vom GPU-Puffer zurück geht es nicht immer mit einem Seitenwechsel
                Err(_) if self.on.is_some() => {
                    if self.set_fb(self.bufs[target].fb) {
                        self.front = target;
                        self.on = None;
                    }
                    return;
                }
                Err(_) => {
                    // Treiber kann kein Page Flip: dauerhaft auf Einzelpuffer umschalten.
                    self.can_flip = false;
                    copy_region(img, &self.bufs[self.front], full);
                }
            }
        }
        self.dirty(damage);
    }

    fn dirty(&mut self, r: Rect) {
        let clip: [u16; 4] = [r.x as u16, r.y as u16, r.right() as u16, r.bottom() as u16];
        let mut d = DirtyCmd { fb_id: self.bufs[self.front].fb, num_clips: 1, clips_ptr: clip.as_ptr() as u64, ..Default::default() };
        let _ = ioc(self.fd, DIRTY_FB, &mut d);
    }

    /// DRM-Ereignisse lesen; gibt true zurück, wenn ein Page Flip abgeschlossen ist.
    pub fn handle_events(&mut self) -> bool {
        let mut buf = [0u8; 1024];
        let mut flipped = false;
        while let Ok(n) = lsys::read(self.fd, &mut buf) {
            if n == 0 {
                break;
            }
            let mut off = 0;
            while off + 8 <= n {
                let ty = u32::from_ne_bytes(buf[off..off + 4].try_into().unwrap());
                let len = u32::from_ne_bytes(buf[off + 4..off + 8].try_into().unwrap()) as usize;
                if ty == EVENT_FLIP_COMPLETE {
                    flipped = true;
                }
                if len == 0 {
                    break;
                }
                off += len;
            }
            if n < buf.len() {
                break;
            }
        }
        if flipped {
            self.flip_pending = false;
            // Jetzt erst ist der vorige Puffer vom Bildschirm
            self.on = self.next.take();
        }
        flipped
    }

    // ---------------------------------------------------------------- GPU-Puffer

    /// GPU-Puffer einer App ohne Kopie anzeigen. Err: Die Karte nimmt ihn nicht.
    pub fn scan(&mut self, u: &Rc<Use>) -> Result<(), String> {
        self.forget_fbs();
        let fb = match self.fbs.iter().find(|(d, _)| std::ptr::eq(d.as_ptr(), Rc::as_ptr(&u.dma))) {
            Some(f) => f.1,
            None => {
                let fb = add_dma(self.fd, &u.dma)?;
                self.fbs.push((Rc::downgrade(&u.dma), fb));
                fb
            }
        };
        let mut pf = PageFlip { crtc_id: self.crtc, fb_id: fb, flags: FLIP_EVENT, ..Default::default() };
        match ioc(self.fd, PAGE_FLIP, &mut pf) {
            Ok(_) => {
                self.next = Some(u.clone());
                self.flip_pending = true;
                Ok(())
            }
            // Andere Kachelart als zuletzt: manche Karten wollen den Modus neu gesetzt haben
            Err(e) if e != Errno::EBUSY && self.set_fb(fb) => {
                self.on = Some(u.clone());
                Ok(())
            }
            Err(e) => Err(format!("Seitenwechsel: {e}")),
        }
    }

    fn set_fb(&self, fb: u32) -> bool {
        let mut conn = self.conn;
        let mut c = Crtc { set_conns_ptr: &mut conn as *mut u32 as u64, count_conns: 1, crtc_id: self.crtc, fb_id: fb, x: 0, y: 0, gamma_size: 0, mode_valid: 1, mode: self.mode };
        ioc(self.fd, SET_CRTC, &mut c).is_ok()
    }

    /// Puffer abmelden, die es nicht mehr gibt. Angezeigte leben noch: `on` und `next` halten sie.
    fn forget_fbs(&mut self) {
        let fd = self.fd;
        self.fbs.retain(|(d, fb)| {
            let keep = d.strong_count() > 0;
            if !keep {
                let _ = ioc(fd, RM_FB, &mut fb.clone());
            }
            keep
        });
    }

    /// Render-Knoten und Kachelarten der Karte `path`, an der der Bildschirm hängt
    fn card(fd: i32, path: &str, crtc: u32) -> Option<Card> {
        use std::os::unix::fs::MetadataExt;
        let dir = format!("/sys/class/drm/{}/device/drm", path.rsplit('/').next()?);
        let name = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).find(|n| n.starts_with("renderD"))?;
        let node = format!("/dev/dri/{name}");
        let dev = std::fs::metadata(&node).ok()?.rdev();
        let modifiers = plane_modifiers(fd, crtc);
        (!modifiers.is_empty()).then_some(Card { node, dev, modifiers })
    }
}

/// Karte ohne Bildschirmausgabe abfragen (kopfloser Betrieb)
pub fn probe_card(path: &str) -> Option<Card> {
    let fd = lsys::open(path, lsys::O_RDWR | lsys::O_CLOEXEC, 0).ok()?;
    let mut r = CardRes::default();
    ioc(fd, GET_RESOURCES, &mut r).ok()?;
    let mut crtcs = vec![0u32; r.count_crtcs as usize];
    r = CardRes { crtc_ptr: crtcs.as_mut_ptr() as u64, count_crtcs: r.count_crtcs, ..Default::default() };
    ioc(fd, GET_RESOURCES, &mut r).ok()?;
    let card = crtcs.iter().find_map(|&c| Drm::card(fd, path, c));
    lsys::close(fd);
    card
}

/// Probeweise anmelden und gleich wieder abmelden (kopfloser Betrieb)
pub fn probe_fb(path: &str, d: &Dma) -> Result<(), String> {
    let fd = lsys::open(path, lsys::O_RDWR | lsys::O_CLOEXEC, 0).map_err(|e| e.to_string())?;
    let r = add_dma(fd, d).map(|mut fb| {
        let _ = ioc(fd, RM_FB, &mut fb);
    });
    lsys::close(fd);
    r
}

/// GPU-Puffer bei der Karte als Bild anmelden (AddFB2). AR24 wird wie XR24 gezeigt: Im
/// Vollbild liegt nichts dahinter, und der Seitenwechsel verlangt ein gleiches Format.
fn add_dma(fd: i32, d: &Dma) -> Result<u32, String> {
    let mut f = FbCmd2 { width: d.w as u32, height: d.h as u32, format: lucent_gpu::XRGB, flags: FB_MODIFIERS, pitches: d.strides, offsets: d.offsets, ..Default::default() };
    let mut res = Ok(0);
    for (i, &p) in d.fds.iter().enumerate() {
        let mut h = PrimeHandle { fd: p, ..Default::default() };
        if let Err(e) = ioc(fd, PRIME_FD_TO_HANDLE, &mut h) {
            res = Err(format!("Übernahme: {e}"));
            break;
        }
        f.handles[i] = h.handle;
        f.modifiers[i] = d.modifier;
    }
    if res.is_ok() {
        res = ioc(fd, ADD_FB2, &mut f).map_err(|e| format!("AddFB2: {e}"));
    }
    // Das angemeldete Bild hält den Speicher selbst. Mehrere Ebenen teilen sich oft eine Nummer.
    for i in 0..4 {
        if f.handles[i] != 0 && !f.handles[..i].contains(&f.handles[i]) {
            let _ = ioc(fd, GEM_CLOSE, &mut GemClose { handle: f.handles[i], pad: 0 });
        }
    }
    res.map(|_| f.fb_id)
}

/// Kachelarten (Modifier) der Hauptebene von `crtc`, die XR24 und AR24 können (IN_FORMATS)
fn plane_modifiers(fd: i32, crtc: u32) -> Vec<u64> {
    let _ = ioc(fd, SET_CLIENT_CAP, &mut ClientCap { cap: 2, value: 1 }); // alle Ebenen zeigen
    let mut r = PlaneRes::default();
    if ioc(fd, GET_PLANES, &mut r).is_err() {
        return Vec::new();
    }
    let mut ids = vec![0u32; r.count as usize];
    r.ptr = ids.as_mut_ptr() as u64;
    if ioc(fd, GET_PLANES, &mut r).is_err() {
        return Vec::new();
    }
    for id in ids {
        let mut p = GetPlane { plane_id: id, ..Default::default() };
        if ioc(fd, GET_PLANE, &mut p).is_err() || p.crtc_id != crtc {
            continue;
        }
        let mut o = ObjProps { obj_id: id, obj_type: OBJECT_PLANE, ..Default::default() };
        if ioc(fd, OBJ_PROPS, &mut o).is_err() {
            continue;
        }
        let (mut props, mut vals) = (vec![0u32; o.count as usize], vec![0u64; o.count as usize]);
        (o.props_ptr, o.values_ptr) = (props.as_mut_ptr() as u64, vals.as_mut_ptr() as u64);
        if ioc(fd, OBJ_PROPS, &mut o).is_err() {
            continue;
        }
        let value = |name: &[u8]| {
            props.iter().zip(&vals).find_map(|(&id, &v)| {
                let mut p: GetProperty = lsys::zeroed_pod();
                p.prop_id = id;
                (ioc(fd, GET_PROPERTY, &mut p).is_ok() && p.name.split(|&b| b == 0).next() == Some(name)).then_some(v)
            })
        };
        // 1 = Hauptebene
        if value(b"type") != Some(1) {
            continue;
        }
        let Some(blob) = value(b"IN_FORMATS").filter(|&b| b != 0) else { continue };
        let mut b = GetBlob { blob_id: blob as u32, ..Default::default() };
        if ioc(fd, GET_BLOB, &mut b).is_err() {
            continue;
        }
        let mut data = vec![0u8; b.length as usize];
        b.data = data.as_mut_ptr() as u64;
        if ioc(fd, GET_BLOB, &mut b).is_ok() {
            return parse_in_formats(&data);
        }
    }
    Vec::new()
}

/// struct drm_format_modifier_blob
fn parse_in_formats(d: &[u8]) -> Vec<u64> {
    let u = |o: usize| d.get(o..o + 4).map_or(0, |b| u32::from_ne_bytes(b.try_into().unwrap()));
    let q = |o: usize| d.get(o..o + 8).map_or(0, |b| u64::from_ne_bytes(b.try_into().unwrap()));
    let (nf, fo, nm, mo) = (u(8) as usize, u(12) as usize, u(16) as usize, u(20) as usize);
    let at = |f: u32| (0..nf.min(1024)).find(|&i| u(fo + i * 4) == f);
    let (Some(x), Some(a)) = (at(lucent_gpu::XRGB), at(lucent_gpu::ARGB)) else { return Vec::new() };
    // Je Eintrag: Bitfeld der Formate ab `offset`, dann der Modifier
    let mut have: Vec<(u64, bool, bool)> = Vec::new();
    for i in 0..nm.min(1024) {
        let o = mo + i * 24;
        let (bits, off, m) = (q(o), u(o + 8) as usize, q(o + 16));
        let has = |f: usize| f >= off && f < off + 64 && bits >> (f - off) & 1 != 0;
        match have.iter_mut().find(|h| h.0 == m) {
            Some(h) => (h.1, h.2) = (h.1 | has(x), h.2 | has(a)),
            None => have.push((m, has(x), has(a))),
        }
    }
    have.into_iter().filter(|h| h.1 && h.2).map(|h| h.0).collect()
}

fn copy_region(img: &Image, b: &Buffer, r: Rect) {
    if r.is_empty() {
        return;
    }
    // Der Puffer liegt in `map`, so weit `size` reicht; niemand sonst schreibt hinein
    let screen = unsafe { std::slice::from_raw_parts_mut(b.map, b.size / 4) };
    let pitch = b.pitch_px;
    let rows = (screen.len() / pitch) as i32;
    lucent_ui::par::bands(screen, pitch, r.y..r.bottom().min(rows), r.w as usize, |ys, px| {
        for (y, row) in ys.zip(px.chunks_mut(pitch)) {
            row[r.x as usize..r.right() as usize].copy_from_slice(&img.px[(y * img.w + r.x) as usize..(y * img.w + r.right()) as usize]);
        }
    });
}

/// Mauszeiger: klassischer Pfeil, weiß mit dunklem Rand, kantengeglättet.
/// Mauszeiger (64×64), `size` 1,0 = normal, bis 2,0 = doppelt so groß
pub fn cursor_image(size: f32) -> Vec<u32> {
    use lucent_ui::path::Path;
    let arrow = "M1.5 1.5L1.5 17.5L5.6 13.6L8.4 20L11 18.9L8.3 12.6L14 12.6Z";
    let p = Path::parse(arrow);
    let scale = 1.15 * size.clamp(0.75, 2.2);
    let outline = p.stroke_mask(64, 64, scale, 0.0, 0.0, 2.2);
    let fill = p.fill_mask(64, 64, scale, 0.0, 0.0);
    let mut out = vec![0u32; 64 * 64];
    for i in 0..64 * 64 {
        let o = outline[i] as u32;
        let f = fill[i] as u32;
        // Rand dunkel, Füllung weiß (vormultipliert)
        let a = o.max(f);
        let white = f.saturating_sub(o / 2).min(a);
        out[i] = a << 24 | white << 16 | white << 8 | white;
    }
    out
}

impl Drop for Drm {
    fn drop(&mut self) {
        lsys::close(self.fd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_formats_lesen() {
        assert_eq!([size_of::<FbCmd2>(), size_of::<GetPlane>(), size_of::<ObjProps>(), size_of::<GetBlob>()], [104, 32, 32, 16]);
        // Drei Formate (NV12, XR24, AR24), drei Modifier: der mittlere kann kein AR24
        let mut d = Vec::new();
        for v in [1u32, 0, 3, 24, 3, 40] {
            d.extend_from_slice(&v.to_ne_bytes());
        }
        for f in [*b"NV12", *b"XR24", *b"AR24"] {
            d.extend_from_slice(&f);
        }
        d.resize(40, 0);
        for (bits, m) in [(0b111u64, 7u64), (0b011, 8), (0b110, 0)] {
            d.extend_from_slice(&bits.to_ne_bytes());
            d.extend_from_slice(&[0; 8]);
            d.extend_from_slice(&m.to_ne_bytes());
        }
        assert_eq!(parse_in_formats(&d), [7, 0]);
        // Abgeschnitten oder leer: nichts anbieten statt abstürzen
        assert!(parse_in_formats(&d[..30]).is_empty() && parse_in_formats(&[]).is_empty());
    }
}
