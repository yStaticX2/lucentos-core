# Stand der Arbeit (15.12.2026)

## Fertig (kompiliert fehlerfrei für x86_64-unknown-linux-musl)
- `userspace/sys`   – eigene Linux-Systemaufrufe (ohne libc)
- `userspace/init`  – PID 1: Mounts, Geräterechte per Uevent, Dienste, Herunterfahren
- `userspace/ui`    – Toolkit: Canvas, Rasterizer, TrueType, SVG-Pfade, Glas, Paletten,
                      Einstellungen, Animationen, Symbole, Tastaturbelegung, Zeitzonen, PNG
- `userspace/shell` – Compositor: DRM/KMS, evdev, Leiste, Suche, Systemmenü, Fenster,
                      Vorschau-Modus (`--preview bild.png 1920x1080 search`)

## Als Nächstes
1. CI (GitHub Actions): Rust bauen, Vorschaubilder rendern, Inter/JetBrains Mono laden
2. Kernel-Konfiguration (`kernel/lucent.config`) und bootfähiges EFI-Image, QEMU-Test
3. `/etc/lucent/services`, `/etc/passwd`, App-Dateien unter `/usr/share/lucent/apps`
4. Wayland-Server im Compositor, dann `lucent-term` und `lucent-settings`
5. Neues GitHub-Repo `lucentos-core` anlegen (nach `gh auth login`) und pushen
