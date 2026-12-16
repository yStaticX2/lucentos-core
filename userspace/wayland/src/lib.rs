//! lucent-wayland – eigene Wayland-Implementierung.
//!
//! * [`wire`]   – Nachrichtenformat und gepufferte Verbindung mit Dateideskriptor-Übergabe
//! * [`proto`]  – Schnittstellennamen und Opcodes der verwendeten Protokolle
//! * [`client`] – schlanker Client für die eigenen Apps (Fenster, Puffer, Eingaben)

pub mod client;
pub mod proto;
pub mod wire;
