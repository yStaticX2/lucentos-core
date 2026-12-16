# LucentOS Core

Ein eigenes Betriebssystem auf Basis des Linux-Kernels. Alles oberhalb des Kernels ist selbst
geschrieben (Rust, ohne libc-Crate): Startsystem, Compositor mit Pill-Leiste, Glas-Effekten und
Spotlight-Suche, UI-Toolkit mit eigenem Schrift-Renderer. Design wie LucentOS.

Ziel: so wenig Ressourcen wie möglich. Im Leerlauf wird nichts gezeichnet und nichts gerechnet.

- Aufbau: [ARCHITEKTUR.md](ARCHITEKTUR.md)
- Stand: [STAND.md](STAND.md)

## Bauen

GitHub Actions baut bei jedem Push das Image (`lucentos-core.img`), startet es in QEMU und legt
Bildschirmfotos ab: *Actions → letzter Lauf → Artifacts*.

Lokal (Linux x86_64): `bash image/build.sh`

Vorschaubild des Desktops ohne Grafikkarte (auch auf macOS):

```bash
cd userspace && cargo run --release -p lucent-shell -- --preview desktop.png 1920x1080 search <schriftordner>
```

## Auf USB-Stick schreiben

`lucentos-core.img` mit balenaEtcher auf einen USB-Stick schreiben und davon per UEFI starten
(Secure Boot aus). Das System läuft komplett im Arbeitsspeicher.
