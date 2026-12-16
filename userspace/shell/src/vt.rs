//! Textkonsole (tty1) in den Grafikmodus schalten, damit sie nicht über den Desktop zeichnet.

const KDSETMODE: usize = 0x4B3A;
const KDSKBMODE: usize = 0x4B45;
const KD_TEXT: usize = 0;
const KD_GRAPHICS: usize = 1;
const K_UNICODE: usize = 3;
const K_OFF: usize = 4;

pub struct Vt {
    fd: i32,
}

impl Vt {
    pub fn take() -> Option<Vt> {
        let fd = lsys::open("/dev/tty1", lsys::O_RDWR | lsys::O_NOCTTY | lsys::O_CLOEXEC, 0).ok()?;
        unsafe {
            let _ = lsys::ioctl(fd, KDSETMODE, KD_GRAPHICS);
            let _ = lsys::ioctl(fd, KDSKBMODE, K_OFF);
        }
        Some(Vt { fd })
    }
}

impl Drop for Vt {
    fn drop(&mut self) {
        unsafe {
            let _ = lsys::ioctl(self.fd, KDSKBMODE, K_UNICODE);
            let _ = lsys::ioctl(self.fd, KDSETMODE, KD_TEXT);
        }
        lsys::close(self.fd);
    }
}
