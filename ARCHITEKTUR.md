# VitreOS – Architektur

VitreOS ist ein eigenes Betriebssystem auf Basis des **Linux-Kernels**. Alles oberhalb
des Kernels ist selbst geschrieben: kein Arch, keine Distribution, kein systemd, kein Hyprland,
kein wlroots, kein GTK/Qt.

Leitlinie: **so wenig Ressourcen wie möglich.** Im Leerlauf soll das System 0 % CPU brauchen
und mit deutlich unter 100 MB RAM auskommen.

> **Name:** Bis Version 0.2 hieß das System „LucentOS Core“. Intern heißt weiter vieles `lucent…`
> (Programme, `/home/lucent`, `lucentos-update.efi`). UEFI-Eintrag, EFI-Ordner und Partition heißen
> weiter `LucentOS`: Daran finden Updates eine vorhandene Installation. Nicht umbenennen.

## Schichten

```
┌───────────────────────────────────────────────────────────┐
│  Apps:  lucent-term · lucent-settings · (später: Dateien)  │  eigene Prozesse, Wayland-Clients
├───────────────────────────────────────────────────────────┤
│  lucent-ui     eigenes UI-Toolkit: Schrift, Glas, Widgets  │  Bibliothek
├───────────────────────────────────────────────────────────┤
│  lucent-shell  Wayland-Compositor + Leiste + Suche +       │  EIN Prozess
│                Mitteilungen + Sperrbildschirm              │
│                DRM/KMS-Ausgabe, evdev-Eingabe              │
├───────────────────────────────────────────────────────────┤
│  lucent-init   PID 1: Dateisysteme, Geräte, Dienste,       │
│                Neustart/Ausschalten                        │
├───────────────────────────────────────────────────────────┤
│  Linux-Kernel  schlanke eigene Konfiguration               │
│                (AMD RDNA4 / Zen 5, NVMe, USB, HID, Sound)  │
└───────────────────────────────────────────────────────────┘
```

## Komponenten

| Teil | Sprache | Aufgabe | Ressourcen-Idee |
|---|---|---|---|
| `kernel/` | Konfig | Linux-Kernel mit nur den nötigen Treibern, als EFI-Datei (EFI-Stub) | Kein Bootloader nötig: Die UEFI-Firmware startet den Kernel direkt. Auf der Platte liegt davor nur ein Startmenü (GRUB, `install/src/grub.rs`), das dieselbe Datei lädt; Updates laufen über BootNext daran vorbei |
| `lucent-init` | Rust | PID 1: `/proc`, `/sys`, `/dev` einhängen, Geräte vorbereiten, Shell starten, sauber herunterfahren | Statisch gelinkt, wenige hundert KB, schläft bis ein Signal kommt |
| `lucent-shell` | Rust | Eigener Wayland-Compositor: Fenster, Leiste, Spotlight, Glas | Zeichnet nur, wenn sich etwas ändert (Damage-Tracking); Leiste und Suche laufen im selben Prozess statt als eigene Programme |
| `lucent-ui` | Rust | Toolkit: TrueType-Rasterizer, Glas, Knöpfe, Schalter, Listen | Gemeinsam genutzt von Shell und Apps |
| `lucent-term` | Rust | Terminal | Zeichnet nur geänderte Zeilen neu |
| `lucent-settings` | Rust | Einstellungen (Glas-Stil, Akzent, Leiste …) | Schreibt `~/.config/lucent/settings.conf`, Shell übernimmt live |

Externe Rust-Bibliotheken: nur `libc` (Systemaufrufe). Alles andere ist eigener Code.

## Glas ohne GPU-Last

Der Compositor rendert zunächst auf der CPU in DRM-„Dumb-Buffer“. Damit das sparsam bleibt:

1. Das Hintergrundbild wird **einmal** vorab weichgezeichnet und gespeichert. Glas über dem
   Hintergrund kostet dann praktisch nichts.
2. Glas über Fenstern wird nur neu berechnet, wenn sich der Bereich darunter ändert, und zwar
   auf einer verkleinerten Kopie (Viertelauflösung), die anschließend hochskaliert wird.
3. Modus **Massiv** schaltet Unschärfe komplett ab.

GPU-Beschleunigung (Mesa/RADV für Spiele) kann später als eigene Stufe dazukommen, ohne den
Aufbau zu ändern.

## Design (übernommen aus LucentOS)

- Basis dunkel `#18181C`, Text `#F5F5F7`, Akzent `#0A84FF`, Tönung `#5E5CE6`
- Glas-Stile: Liquid, Frosted, Tinted, Solid (gleiche Formeln wie `lucent-theme`)
- Schwebende Pill-Leiste oben, 38 px hoch, 8 px Abstand, voll abgerundet
- Fenster mit 12 px Ecken, 44 px Titelzeile, Schließen-Knopf rechts
- Federkurven: `spring (.3,1.3,.45,1)`, `fluid (.25,1,.5,1)`, `exit (.4,0,.75,.25)`
- Schrift Inter, Terminal JetBrains Mono

## Bauen

Gebaut wird in GitHub Actions (Linux x86_64):

1. Kernel mit `kernel/lucent.config` übersetzen
2. Userspace statisch für `x86_64-unknown-linux-musl` bauen
3. Alles als Initramfs in den Kernel einbetten → `BOOTX64.EFI`
4. Bootfähiges Image (`lucentos-core.img`, GPT + EFI-Partition) erzeugen
5. In QEMU starten und einen Screenshot als Nachweis ablegen

## Meilensteine

1. **Bootet:** Kernel + `lucent-init` + Textkonsole in QEMU
2. **Desktop:** `lucent-shell` zeigt Hintergrund und Leiste, Maus bewegt sich
3. **Fenster:** Wayland-Server, Terminal als erste App
4. **Einstellungen:** Glas-Stile und Akzentfarbe live umschalten
5. **Echte Hardware:** amdgpu-Firmware, USB-Tastatur/Maus, Sound, Netzwerk
6. **Installation** auf die SSD, Updates
