//! Opcodes der verwendeten Wayland-Protokolle (wayland.xml, xdg-shell.xml).
//! `req` = Anfragen des Clients, `ev` = Ereignisse des Servers.

pub mod display {
    pub const REQ_SYNC: u16 = 0;
    pub const REQ_GET_REGISTRY: u16 = 1;
    pub const EV_ERROR: u16 = 0;
    pub const EV_DELETE_ID: u16 = 1;
}
pub mod registry {
    pub const REQ_BIND: u16 = 0;
    pub const EV_GLOBAL: u16 = 0;
}
pub mod callback {
    pub const EV_DONE: u16 = 0;
}
pub mod compositor {
    pub const NAME: &str = "wl_compositor";
    pub const VERSION: u32 = 5;
    pub const REQ_CREATE_SURFACE: u16 = 0;
    pub const REQ_CREATE_REGION: u16 = 1;
}
pub mod subcompositor {
    pub const NAME: &str = "wl_subcompositor";
    pub const VERSION: u32 = 1;
    pub const REQ_DESTROY: u16 = 0;
    pub const REQ_GET_SUBSURFACE: u16 = 1;
}
pub mod region {
    pub const REQ_DESTROY: u16 = 0;
}
pub mod surface {
    pub const REQ_DESTROY: u16 = 0;
    pub const REQ_ATTACH: u16 = 1;
    pub const REQ_DAMAGE: u16 = 2;
    pub const REQ_FRAME: u16 = 3;
    pub const REQ_COMMIT: u16 = 6;
    pub const REQ_SET_BUFFER_SCALE: u16 = 8;
    pub const REQ_DAMAGE_BUFFER: u16 = 9;
    pub const EV_ENTER: u16 = 0;
}
pub mod shm {
    pub const NAME: &str = "wl_shm";
    pub const VERSION: u32 = 1;
    pub const REQ_CREATE_POOL: u16 = 0;
    pub const EV_FORMAT: u16 = 0;
    pub const FORMAT_ARGB8888: u32 = 0;
    pub const FORMAT_XRGB8888: u32 = 1;
}
pub mod shm_pool {
    pub const REQ_CREATE_BUFFER: u16 = 0;
    pub const REQ_DESTROY: u16 = 1;
    pub const REQ_RESIZE: u16 = 2;
}
pub mod buffer {
    pub const REQ_DESTROY: u16 = 0;
    pub const EV_RELEASE: u16 = 0;
}
pub mod seat {
    pub const NAME: &str = "wl_seat";
    pub const VERSION: u32 = 5;
    pub const REQ_GET_POINTER: u16 = 0;
    pub const REQ_GET_KEYBOARD: u16 = 1;
    pub const REQ_RELEASE: u16 = 3;
    pub const EV_CAPABILITIES: u16 = 0;
    pub const EV_NAME: u16 = 1;
    pub const CAP_POINTER: u32 = 1;
    pub const CAP_KEYBOARD: u32 = 2;
}
pub mod pointer {
    pub const REQ_SET_CURSOR: u16 = 0;
    pub const REQ_RELEASE: u16 = 1;
    pub const EV_ENTER: u16 = 0;
    pub const EV_LEAVE: u16 = 1;
    pub const EV_MOTION: u16 = 2;
    pub const EV_BUTTON: u16 = 3;
    pub const EV_AXIS: u16 = 4;
    pub const EV_FRAME: u16 = 5;
}
pub mod keyboard {
    pub const REQ_RELEASE: u16 = 0;
    pub const EV_KEYMAP: u16 = 0;
    pub const EV_ENTER: u16 = 1;
    pub const EV_LEAVE: u16 = 2;
    pub const EV_KEY: u16 = 3;
    pub const EV_MODIFIERS: u16 = 4;
    pub const EV_REPEAT_INFO: u16 = 5;
    pub const KEYMAP_NONE: u32 = 0;
}
pub mod output {
    pub const NAME: &str = "wl_output";
    pub const VERSION: u32 = 3;
    pub const EV_GEOMETRY: u16 = 0;
    pub const EV_MODE: u16 = 1;
    pub const EV_DONE: u16 = 2;
    pub const EV_SCALE: u16 = 3;
}
pub mod wm_base {
    pub const NAME: &str = "xdg_wm_base";
    pub const VERSION: u32 = 3;
    pub const REQ_DESTROY: u16 = 0;
    pub const REQ_CREATE_POSITIONER: u16 = 1;
    pub const REQ_GET_XDG_SURFACE: u16 = 2;
    pub const REQ_PONG: u16 = 3;
    pub const EV_PING: u16 = 0;
}
pub mod xdg_surface {
    pub const REQ_DESTROY: u16 = 0;
    pub const REQ_GET_TOPLEVEL: u16 = 1;
    pub const REQ_GET_POPUP: u16 = 2;
    pub const REQ_SET_WINDOW_GEOMETRY: u16 = 3;
    pub const REQ_ACK_CONFIGURE: u16 = 4;
    pub const EV_CONFIGURE: u16 = 0;
}
pub mod toplevel {
    pub const REQ_DESTROY: u16 = 0;
    pub const REQ_SET_TITLE: u16 = 2;
    pub const REQ_SET_APP_ID: u16 = 3;
    pub const REQ_MOVE: u16 = 5;
    pub const REQ_SET_FULLSCREEN: u16 = 11;
    pub const REQ_UNSET_FULLSCREEN: u16 = 12;
    pub const EV_CONFIGURE: u16 = 0;
    pub const EV_CLOSE: u16 = 1;
    pub const STATE_MAXIMIZED: u32 = 1;
    pub const STATE_FULLSCREEN: u32 = 2;
    pub const STATE_ACTIVATED: u32 = 4;
}
