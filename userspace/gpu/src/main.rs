//! lucent-gpu: liest fertige Bilder von der Grafikkarte zurück.
//!
//! Die Oberfläche ist statisch gebaut und hat keine Grafiktreiber. Bilder im Grafikspeicher
//! kann sie nur direkt anzeigen (Vollbild). Für alles andere (Fenster, Menüs darüber,
//! Bildschirmfotos) braucht sie die Pixel. Dieses Programm läuft im Arch-Container, lässt die
//! Grafikkarte das Bild über Mesa (libgbm) entkacheln und legt es in gemeinsamen Speicher.
//!
//! Aufruf: lucent-gpu /dev/dri/renderD128   (Standardeingabe = Socket zur Oberfläche)

use lucent_gpu::{Plain, Reply, Req, ARGB, PROBE, READ, XRGB};
use std::ffi::{c_char, c_int, c_void};
use std::os::fd::AsRawFd;

extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(lib: *mut c_void, name: *const c_char) -> *mut c_void;
}

type Ptr = *mut c_void;

/// struct gbm_import_fd_modifier_data
#[repr(C)]
struct Import {
    w: u32,
    h: u32,
    format: u32,
    n: u32,
    fds: [c_int; 4],
    strides: [c_int; 4],
    offsets: [c_int; 4],
    modifier: u64,
}
const IMPORT_FD_MODIFIER: u32 = 0x5504;
const USE_RENDERING: u32 = 1 << 2;
const TRANSFER_READ: u32 = 1;

struct Gbm {
    dev: Ptr,
    planes: unsafe extern "C" fn(Ptr, u32, u64) -> c_int,
    import: unsafe extern "C" fn(Ptr, u32, *mut Import, u32) -> Ptr,
    map: unsafe extern "C" fn(Ptr, u32, u32, u32, u32, u32, *mut u32, *mut Ptr) -> Ptr,
    unmap: unsafe extern "C" fn(Ptr, Ptr),
    destroy: unsafe extern "C" fn(Ptr),
}

impl Gbm {
    fn open(fd: i32) -> Option<Gbm> {
        unsafe {
            let lib = dlopen(c"libgbm.so.1".as_ptr(), 2);
            if lib.is_null() {
                return None;
            }
            let sym = |n: &std::ffi::CStr| Some(dlsym(lib, n.as_ptr())).filter(|p| !p.is_null());
            let create: unsafe extern "C" fn(c_int) -> Ptr = std::mem::transmute(sym(c"gbm_create_device")?);
            let dev = create(fd);
            if dev.is_null() {
                return None;
            }
            Some(Gbm {
                dev,
                planes: std::mem::transmute(sym(c"gbm_device_get_format_modifier_plane_count")?),
                import: std::mem::transmute(sym(c"gbm_bo_import")?),
                map: std::mem::transmute(sym(c"gbm_bo_map")?),
                unmap: std::mem::transmute(sym(c"gbm_bo_unmap")?),
                destroy: std::mem::transmute(sym(c"gbm_bo_destroy")?),
            })
        }
    }

    fn readable(&self, modifier: u64) -> bool {
        [XRGB, ARGB].iter().all(|&f| unsafe { (self.planes)(self.dev, f, modifier) } > 0)
    }

    /// Bild dicht gepackt nach `out` (w * h * 4 Bytes) schreiben
    fn read(&self, q: &Req, fds: &[i32], out: *mut u8) -> bool {
        let mut d = Import {
            w: q.w,
            h: q.h,
            format: q.format,
            n: q.planes,
            fds: [-1; 4],
            strides: q.strides.map(|v| v as c_int),
            offsets: q.offsets.map(|v| v as c_int),
            modifier: q.modifier,
        };
        d.fds[..fds.len()].copy_from_slice(fds);
        unsafe {
            let bo = (self.import)(self.dev, IMPORT_FD_MODIFIER, &mut d, USE_RENDERING);
            if bo.is_null() {
                return false;
            }
            let (mut stride, mut data) = (0u32, std::ptr::null_mut());
            // Mesa wartet hier, bis das Spiel mit dem Bild fertig ist
            let p = (self.map)(bo, 0, 0, q.w, q.h, TRANSFER_READ, &mut stride, &mut data) as *const u8;
            let row = q.w as usize * 4;
            let ok = !p.is_null() && stride as usize >= row;
            if ok {
                for y in 0..q.h as usize {
                    std::ptr::copy_nonoverlapping(p.add(y * stride as usize), out.add(y * row), row);
                }
            }
            if !p.is_null() {
                (self.unmap)(bo, data);
            }
            (self.destroy)(bo);
            ok
        }
    }
}

/// Eingeblendete Zielspeicher: (Nummer, Adresse, Länge)
#[derive(Default)]
struct Slots(Vec<(u64, *mut u8, usize)>);

impl Slots {
    fn get(&mut self, slot: u64, fd: i32, len: usize) -> Option<*mut u8> {
        if let Some(s) = self.0.iter().find(|s| s.0 == slot) {
            return (s.2 == len).then_some(s.1);
        }
        if self.0.len() >= 8 {
            let (_, p, l) = self.0.remove(0);
            unsafe { lsys::munmap(p, l) };
        }
        let p = unsafe { lsys::mmap(len, lsys::PROT_READ | lsys::PROT_WRITE, lsys::MAP_SHARED, fd, 0) }.ok()?;
        self.0.push((slot, p, len));
        Some(p)
    }
}

fn main() {
    let node = std::env::args().nth(1).unwrap_or_else(|| "/dev/dri/renderD128".into());
    let file = std::fs::OpenOptions::new().read(true).write(true).open(&node);
    let Some(gbm) = file.as_ref().ok().and_then(|f| Gbm::open(f.as_raw_fd())) else {
        eprintln!("lucent-gpu: {node} oder libgbm lässt sich nicht öffnen");
        std::process::exit(1);
    };
    let mut slots = Slots::default();
    let mut buf = [0u8; 2048];
    loop {
        let mut p = [lsys::PollFd::new(0)];
        if lsys::poll(&mut p, -1).is_err() {
            continue;
        }
        let m = match lsys::recvmsg(0, &mut buf) {
            Ok(m) if m.len > 0 => m,
            Err(lsys::Errno::EAGAIN) | Err(lsys::Errno::EINTR) if !p[0].hangup() => continue,
            _ => return, // Oberfläche beendet
        };
        if let Some(q) = Req::read(&buf[..m.len]) {
            let mut r = Reply { kind: q.kind, seq: q.seq, ok: 0 };
            match q.kind {
                PROBE => {
                    for (i, c) in buf[std::mem::size_of::<Req>()..m.len].chunks_exact(8).take(64).enumerate() {
                        if gbm.readable(u64::from_ne_bytes(c.try_into().unwrap())) {
                            r.ok |= 1 << i;
                        }
                    }
                }
                READ if (1..=4).contains(&q.planes) && m.fds.len() == q.planes as usize + 1 => {
                    let (planes, out) = m.fds.split_at(q.planes as usize);
                    let len = q.w as usize * q.h as usize * 4;
                    r.ok = slots.get(q.slot, out[0], len).is_some_and(|o| gbm.read(&q, planes, o)) as u64;
                }
                _ => {}
            }
            let _ = lsys::sendmsg(0, r.bytes(), &[]);
        }
        for fd in m.fds {
            lsys::close(fd);
        }
    }
}
