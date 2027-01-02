<h1 align="center">VitreOS</h1>

<p align="center">
  <b>Ein eigenes Betriebssystem mit Oberfläche aus Glas.</b><br>
  Linux-Kernel, darüber alles selbst geschrieben: Startsystem, Fenster, Apps und Netzwerk, in Rust.
</p>

<p align="center">
  <a href="https://github.com/yStaticX2/lucentos-core/releases/download/test/lucentos-core.iso"><b>⬇️ ISO herunterladen</b></a>
  &nbsp;·&nbsp; <a href="#installieren">Installieren</a>
  &nbsp;·&nbsp; <a href="#in-bewegung">Videos</a>
  &nbsp;·&nbsp; <a href="NEUIGKEITEN.md">Neuigkeiten</a>
</p>

![Desktop von VitreOS mit Dateien, Notizen und Aufgabenmanager](bilder/desktop.jpg)

> [!WARNING]
> VitreOS ist eine **Beta** und ein Hobbyprojekt. Probier es zuerst vom USB-Stick aus und
> installiere es nur auf einer Festplatte, deren Daten du nicht mehr brauchst.

## Was VitreOS kann

- **Glas überall:** durchscheinende Fenster, Dock, Menüleiste und Kontrollzentrum. Stil, Stärke und Farben stellst du selbst ein.
- **Echte Federn:** Jede Bewegung lässt sich unterbrechen und behält ihren Schwung. Fenster kommen wie bei einer Wunderlampe aus dem Dock.
- **Eigene Apps:** Browser, Dateien, Terminal, Notizen, Kalender, Mail, Bilder, Texteditor, Aufgabenmanager, Laufwerke, Store und Einstellungen.
- **Tausende weitere Apps:** aus dem Store (Flathub) oder aus Arch Linux und dem AUR.
- **Spiele:** Steam, Heroic und Windows-Spiele über Proton, auf Wunsch gleich im Vollbild.
- **Konsolen-Modus:** Spiele, Apps und Einstellungen im Vollbild, bedienbar mit dem Controller.
- **Sparsam:** Wenn sich nichts bewegt, wird nichts gezeichnet.
- **Sichere Updates:** signiert und mit einem Klick. Startet eins nicht richtig, kommt von selbst die alte Version zurück.

## Leistung in Spielen

Ab 0.9.1 zeigt VitreOS Spiele im Vollbild direkt aus dem Grafikspeicher, statt jedes Bild zu kopieren.

![Vergleich von 0.8.7, 0.9.0 und 0.9.1: Prozessorlast 88, 90 und 15 Prozent, verspätete Bilder mit Hintergrundarbeit 63, 63 und 1 Prozent, Bilder pro Sekunde mit Hintergrundarbeit 101, 96 und 163, mit OpenGL 10, nicht gemessen und 165](bilder/leistung.png)

## In Bewegung

Ein Klick auf ein Bild öffnet das Video in voller Qualität (1080p, 60 Bilder pro Sekunde).

**Einschalten und Anmelden**

[![Start-Schriftzug, Anmeldung und Flug in den Desktop](bilder/start.gif)](bilder/start.mp4)

**Fenster öffnen, verkleinern und zurückholen (Wunderlampe)**

[![Fenster kommen aus dem Dock und verschwinden wieder darin](bilder/fenster.gif)](bilder/fenster.mp4)

**Alle Fenster auf einen Blick (Super+Tab) und Fensterwechsler (Alt+Tab)**

[![Übersicht aller Fenster und runder Fensterwechsler](bilder/uebersicht.gif)](bilder/uebersicht.mp4)

**Suche (Alt+R)**

[![Suche nach dem Kalender](bilder/suche.gif)](bilder/suche.mp4)

**Kontrollzentrum (Super+A)**

[![Kontrollzentrum mit Bluetooth-Liste](bilder/kontrolle.gif)](bilder/kontrolle.mp4)

## Bilder

| | |
|---|---|
| ![Store](bilder/store.jpg)<br>**Store** mit Apps von Flathub | ![Spiele im Store](bilder/spiele.jpg)<br>**Spiele:** Steam, Heroic, Prism Launcher und mehr |
| ![Kalender](bilder/kalender.jpg)<br>**Kalender und Dateien** | ![Kontrollzentrum](bilder/kontrollzentrum.jpg)<br>**Kontrollzentrum** |
| ![Mail](bilder/mail.jpg)<br>**Mail** für Gmail, GMX, Web.de, iCloud und andere | ![Terminal](bilder/terminal.jpg)<br>**Terminal**, auf Wunsch mit allen Befehlen aus Arch Linux |
| ![Taschenrechner aus Arch Linux](bilder/arch-app.jpg)<br>**Apps aus Arch Linux** laufen in normalen Fenstern | |

<sub>Bilder und Videos zeichnet der echte VitreOS-Code. Termine, Mails, Geräte und Messwerte darin sind Beispiele.</sub>

## Installieren

### Was du brauchst

- Einen PC mit 64-Bit-Prozessor (x86_64) und **UEFI**
- Eine **AMD-Grafikkarte**. Treiber für NVIDIA und Intel sind noch nicht dabei.
- Einen USB-Stick. **Alles darauf wird gelöscht.**
- Für die feste Installation eine freie Festplatte oder SSD mit mindestens 4 GB, für Apps und Spiele deutlich mehr
- Internet, um Apps zu laden

### 1. Herunterladen

**[lucentos-core.iso](https://github.com/yStaticX2/lucentos-core/releases/download/test/lucentos-core.iso)** (etwa 66 MB)

Das ist immer die neueste Version. Alle Dateien und Prüfsummen liegen unter
[Releases](https://github.com/yStaticX2/lucentos-core/releases/tag/test).
Die Dateien heißen noch `lucentos`, das war der frühere Name von VitreOS.

### 2. Auf den USB-Stick schreiben

1. [balenaEtcher](https://etcher.balena.io) öffnen (Windows, Mac und Linux). Unter Windows geht auch [Rufus](https://rufus.ie).
2. Die ISO auswählen.
3. Deinen USB-Stick auswählen und das Schreiben starten.

### 3. Vom Stick starten

1. Im BIOS **Secure Boot ausschalten**, sonst startet VitreOS nicht.
2. Beim Einschalten das Startmenü öffnen: ASUS **F8**, MSI und ASRock **F11**, Gigabyte **F12**.
3. Den USB-Stick mit dem Zusatz „UEFI“ wählen.

VitreOS läuft jetzt im Arbeitsspeicher. Deine Festplatten bleiben unberührt, aber was du hier
änderst, ist nach dem Ausschalten weg.

### 4. Fest installieren

> [!CAUTION]
> Die gewählte Festplatte wird **komplett gelöscht**, auch ein Windows darauf. Prüfe Name und Größe genau.

1. **Einstellungen → Über VitreOS** öffnen und zu „Auf Festplatte installieren“ gehen.
2. Bei der richtigen Festplatte auf **Installieren** klicken.
3. Mit **Löschen und installieren** bestätigen.
4. Ausschalten, den USB-Stick abziehen und neu starten.

### 5. Danach

- **Passwort:** unter Einstellungen → Konto festlegen.
- **Apps:** Store öffnen und einmal auf **Einrichten** klicken (lädt etwa 1 GB).
- **Updates:** Einstellungen → Über VitreOS → **Jetzt prüfen**. Mit **Zurückgehen** kommst du dort zur vorherigen Version.

Ausprobieren geht auch in VirtualBox oder VMware. Schalte dafür in der virtuellen Maschine **EFI** ein.

Es klappt etwas nicht? Mehr dazu steht in der [Anleitung für den USB-Stick](ANLEITUNG-USB.md),
Fehler kannst du unter [Issues](https://github.com/yStaticX2/lucentos-core/issues) melden.

## Tastenkürzel

„Super“ ist die Windows-Taste. Alle Kürzel lassen sich unter Einstellungen → Tastenkürzel ändern.

| Tasten | Wirkung |
|---|---|
| Windows-Taste allein | App-Register |
| Alt+R | Suche |
| Alt+Tab | Fenster wechseln |
| Super+Tab | Alle Fenster zeigen |
| Alt+1 bis Alt+5 | Arbeitsfläche wechseln |
| Super+A | Kontrollzentrum |
| Super+N | Mitteilungen |
| Super+V | Verlauf der Zwischenablage |
| Super+F | Vollbild |
| Super+T | Fenster automatisch anordnen |
| Alt+Q | Fenster schließen |
| Alt+D | Desktop zeigen, Fenster zur Seite |
| Super+Escape | Aufgabenmanager |
| Super+Umschalt+Escape | Systemmenü |
| Super+L | Sperren |
| Druck oder Pos1 | Bildschirmfoto |

## Für Entwickler

Aufbau und Ideen stehen in [ARCHITEKTUR.md](ARCHITEKTUR.md), der Arbeitsstand in [STAND.md](STAND.md).

GitHub Actions baut das Image, startet es in QEMU und legt Bildschirmfotos ab. Lokal geht es unter Linux (x86_64) mit:

```bash
bash image/build.sh
```

Ein Vorschaubild des Desktops, auch auf dem Mac und ohne Grafikkarte (`<schriftordner>` enthält Inter und JetBrains Mono):

```bash
cd userspace && cargo run --release -p lucent-shell -- --preview desktop.png 1920x1080 search <schriftordner>
```
