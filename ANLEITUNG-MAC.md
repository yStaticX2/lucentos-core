# LucentOS auf dem Mac (Apple Silicon)

LucentOS läuft auf dem Mac als normale App neben macOS – in einem Fenster oder im Vollbild.
Dahinter steckt Apples eigene Virtualisierung (wie bei UTM oder Parallels), es muss also
nichts extra installiert werden. macOS bleibt unangetastet.

## Installieren

1. `LucentOS.app` in den Ordner **Programme** ziehen.
2. Öffnen. Beim ersten Start legt die App eine virtuelle Platte an (32 GB, belegt aber nur,
   was wirklich gebraucht wird) und LucentOS startet.
3. Danach wie auf dem PC: Passwort festlegen, Einstellungen, Apps.

Falls macOS meldet, die App sei von einem „nicht verifizierten Entwickler“:
Rechtsklick auf die App → **Öffnen** → **Öffnen**. Das ist nur beim ersten Mal nötig.

## Bedienung

- Die **⌘-Taste** ist in LucentOS die Super-Taste (z. B. ⌘+Leertaste = Suche, ⌘+C = Kopieren).
- **Ausschalten:** in LucentOS über die Leiste (Energie → Ausschalten) – die App beendet sich dann
  von selbst. Das Fenster zu schließen fragt nach, ob sofort ausgeschaltet werden soll.
- **Vollbild:** grüner Knopf oben links im Fenster oder Menü *Fenster → Vollbild*.
- **Updates:** in LucentOS unter Einstellungen → Über LucentOS, wie auf dem PC. Die Mac-Fassung
  bekommt ihre eigenen Updates (nachts automatisch gebaut).

## Gut zu wissen

- Die virtuelle Platte liegt in `~/Library/Application Support/LucentOS`.
  Menü *LucentOS → Auf Anfang zurücksetzen …* löscht sie und richtet LucentOS neu ein.
- Internet geht über den Mac (WLAN oder Kabel, ganz automatisch).
- Ton kommt über die Lautsprecher bzw. Kopfhörer des Macs.
- Nicht in der Mac-Fassung: Bluetooth (das macht macOS), Steam und Apps aus dem
  Arch-Container (die gibt es nur für PCs mit Intel/AMD-Prozessor).

## Für Entwickler: App bauen

```bash
mac/build-app.sh
```

Lädt das neueste ARM64-Image aus der Vorabversion „test“ (braucht `gh` mit Zugriff aufs
Repo), übersetzt die App mit `swiftc` und signiert sie lokal (ad hoc, mit der Berechtigung
`com.apple.security.virtualization`). Ergebnis: `mac/build/LucentOS.app`.
