//! lucent-ui – das eigene UI-Toolkit von LucentOS Core.
//!
//! Alles läuft auf der CPU, ohne externe Bibliotheken:
//!  * [`canvas`]  – Pixelpuffer (ARGB, vormultipliert), abgerundete Rechtecke, Verläufe, Schatten
//!  * [`raster`]  – Flächen-Rasterizer mit Kantenglättung (für Schrift und Symbole)
//!  * [`font`]    – TrueType-Leser und Glyphen-Cache
//!  * [`path`]    – SVG-Pfade (Füllen und Konturen)
//!  * [`glass`]   – Glas-Effekt: Unschärfe, Tönung, Glanzkante
//!  * [`theme`]   – Farbpaletten (Liquid, Frosted, Tinted, Solid) wie im LucentOS-Vorbild
//!  * [`settings`]– Einstellungsdatei lesen und schreiben
//!  * [`anim`]    – Federn für Animationen
//!  * [`icons`]   – Symbole der Leiste und App-Icons
//!  * [`png`]     – PNG schreiben (Screenshots, Vorschau)

pub mod air;
pub mod anim;
pub mod argv;
pub mod canvas;
pub mod deflate;
pub mod font;
pub mod glass;
pub mod icons;
pub mod keymap;
pub mod pack;
pub mod par;
pub mod path;
pub mod inflate;
pub mod jpeg;
pub mod json;
pub mod photo;
pub mod png;
pub mod rows;
pub mod raster;
pub mod living;
pub mod scenes;
pub mod settings;
pub mod shortcuts;
pub mod textedit;
pub mod wallpaper;
pub mod spectrum;
pub mod theme;
pub mod time;

pub use canvas::{Canvas, Color, Image, Paint, Rect};
