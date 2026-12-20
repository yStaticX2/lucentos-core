# Neuigkeiten in VitreOS

Der oberste Abschnitt erscheint nach einem Update einmal als Fenster auf dem Desktop.
Neue Punkte kommen oben in den aktuellen Abschnitt; ein neuer Tag bekommt einen neuen Abschnitt.

## 20.12.2026
- Neuer Name: Aus LucentOS wird VitreOS. Deine Apps, Dateien und Einstellungen bleiben, wie sie sind
- Animationen sind jetzt echte Federn wie bei Apple: unterbrochene Bewegungen behalten ihren Schwung
- Fenster gleiten beim Loslassen mit Schwung weiter und federn am Bildschirmrand zurück
- Regler und Listen geben am Ende nach wie ein Gummiband, Scrollen gleitet weich
- Verkleinerte Fenster fliegen aus der Leiste zurück an ihren Platz
- Dateimanager scrollt mit dem Mausrad schneller
- Feine Linien neben durchsichtigen Fenstern behoben
- Jedes Update hat ab jetzt eine eigene Versionsnummer, los geht es mit 0.2
- Durchsichtige Fenster ruckeln nicht mehr: Verschieben, Größe ändern und Maximieren sind drei- bis viermal so schnell
- Kontrollzentrum: Die Kacheln federn nacheinander aus dem Symbol, eine angeklickte Kachel wächst weich zur Liste und wieder zurück
- Liquid Glass wird doppelt so schnell gezeichnet, damit das Kontrollzentrum auch bei 165 Hz flüssig läuft
- Regler gleiten stufenlos mit der Maus, im Kontrollzentrum und in den Einstellungen
- Größe der Leiste einstellbar (Einstellungen → Leiste → Größe): Symbole und Uhr wachsen mit

## 19.12.2026
- Ruhemodus: Nur noch Netzschalter und USB-Tastatur wecken den PC; wird er trotzdem sofort geweckt, schläft er von selbst wieder ein
- Kontrollzentrum: ein Symbol in der Leiste (oder Super + A) statt der Menüs für WLAN und Lautstärke – mit WLAN, Bluetooth, Media Player, Helligkeit, Lautstärke, „Nicht stören“ und Dunkel/Hell
- Helligkeit: stellt den Monitor direkt ein, wenn er das kann, sonst dunkelt die Grafikkarte ab
- Zwischenablage mit Verlauf: Super + V (bei Mac-Belegung ⌘⇧V) zeigt die letzten kopierten Texte und Bilder, Eingabe oder Klick fügt ein
- Kopiertes bleibt erhalten, auch wenn die App geschlossen wird, aus der es stammt
- Bildschirmfotos: Home-Taste (Pos1) oder Druck, dann Bereich ziehen, Fenster anklicken oder mit Enter alles aufnehmen; landet in Bilder → Bildschirmfotos und in der Zwischenablage (abschaltbar unter Maus & Tastatur)
- Liquid Glass neu: Der Rand bricht das Licht wie echtes Glas, mit Glanzkanten und klarerer Mitte
- Einstellungen, Dateien und Terminal sind jetzt wirklich durchscheinend; wie stark, regelt „Intensität“
- Programme reagieren jetzt auf Beenden und Strg+C, und sie bemerken, wenn von ihnen gestartete Programme fertig sind; Ausschalten geht schneller
- Ruhemodus: im Menü und über die Suche. Wecken mit Netzschalter oder USB-Tastatur; unter Einstellungen → Energie auf Wunsch auch automatisch
- Flatpak-Apps und Spiele warten beim Start nicht mehr auf Systemdienste, die es hier nicht gibt (trat nur mit gekoppeltem Bluetooth-Gerät auf)
- WLAN: 5 und 6 GHz werden bevorzugt, wenn ein Router mehrere Bänder hat – schneller, und Bluetooth-Controller stören nicht mehr
- WLAN: kein Stromsparmodus mehr, das senkt die Verzögerung
- „lucent-box bericht“ misst jetzt auch das Netz und zeigt, worauf Flatpak beim Start wartet
- Apps zeigen beim Speichern und Öffnen jetzt ein Dateifenster von LucentOS – auch Browser beim Herunterladen
- „Lokale Dateien durchsuchen“ in Steam und „Im Ordner anzeigen“ in Browsern öffnen den Dateimanager
- iCloud Drive lässt sich wieder einhängen, das Gerät dafür war nur für das System freigegeben
- Apps sehen eingesteckte USB-Sticks sofort, ohne Neustart der App
- Dateimanager: Dateien mit der Maus auf Ordner und Orte ziehen (mit Strg wird kopiert)
- Dateimanager: Rechtsklick-Menü mit Kopieren, Einfügen, Umbenennen, Duplizieren, Löschen und Eigenschaften – alles auch mit Tastenkürzeln
- Dateimanager: USB-Sticks und externe Festplatten in der Seitenleiste, mit Auswerfen (FAT32, exFAT, NTFS, ext4)
- Dateimanager: Adressleiste unten (Strg+L) und Suche im Ordner oder überall (Strg+F)
- „lucent-box bericht“ zeigt jetzt jede Zeile sofort, misst jeden Schritt und meldet, was hängt (blieb vorher leer)
- Spiele auf AMD-Grafikkarten: Der Kernel erlaubt jetzt den direkten Speicherzugriff, den Vulkan-Spiele erwarten (fehlte bisher)
- Kernel für Spiele ergänzt: weitere Funktionen, die Proton auch unter Arch und SteamOS vorfindet
- Behoben: Spiele in Heroic blieben bei „wird gestartet“ stehen und öffneten sich nie
- Bluetooth: Geräte werden jetzt dauerhaft gekoppelt. Controller wie der DualSense galten vorher als verbunden, ihre Eingaben wurden aber abgelehnt. Bitte einmal „Neu koppeln“
- Gekoppelte Geräte bleiben gespeichert und verbinden sich nach dem Neustart von selbst (beim Controller die PS- oder Home-Taste drücken)
- Bluetooth-Seite übersichtlicher: „Gekoppelte Geräte“ mit Verbinden, Trennen und Vergessen, darunter „Neue Geräte in der Nähe“ mit Koppeln
- Neu: Controller testen (Einstellungen → Bluetooth) zeigt sofort, ob Tasten ankommen, auch per USB-Kabel
- Neu: „lucent-box bericht“ im Terminal sammelt alles für die Fehlersuche, wenn ein Spiel nicht startet
- Echtes Vollbild für Spiele und Videos: ohne Leiste und Titelzeile, auch mit Super+F (am Mac ⌃⌘F) ein- und ausschaltbar
- Spiele im Vollbild gehen auf kürzerem Weg auf den Bildschirm (weniger Rechenzeit pro Bild)
- Ton: Geräte werden jetzt gefunden und lassen sich auswählen
- Controller (Xbox, PlayStation, Switch, Steam) funktionieren in Spielen, über Bluetooth und USB
- Spiele mit Vulkan (z. B. über Heroic und Proton) können ihr Fenster öffnen
- Flatpak-Apps wie Heroic starten schneller und zuverlässiger
- Fenster verschwinden beim Größenändern nicht mehr unter der Leiste
- Tiling: Kante zwischen zwei Fenstern ziehen ändert die Aufteilung, die Nachbarn rücken mit

## 18.12.2026
- Ton: Ausgabe- und Eingabegeräte auswählen (Einstellungen → Ton), z. B. Lautsprecher, Monitor über HDMI oder Headset
- Anmeldebildschirm beim Start, auch ohne Passwort (Klick oder Eingabetaste); abschaltbar unter Einstellungen → Konto
- Neuigkeiten zeigen nach einem Update nur noch das, was neu ist
- Flüssiger: Maximieren, Verkleinern, Öffnen und Minimieren von Fenstern brauchen nur noch einen Bruchteil der Rechenzeit
- Tiling: Fenster ziehen tauscht jetzt nur die Plätze (wie bei Hyprland)
- Steam: eigener Knopf zum Verkleinern/Minimieren geht wieder, Klicks kommen direkt an, auch wenn ein Steam-Menü offen war
- X11-Programme werden beim Ziehen nicht mehr bei jedem Bild verschoben (flüssiger)
- Flatpak-Apps starten zuverlässiger (abgestürzte Hintergrunddienste werden neu gestartet)
- Tiling wie bei Hyprland: Fenster teilen sich den Platz automatisch (Einstellungen → Fenster → Tiling, oder schnell mit Super+T, am Mac ⌃⌘T)
- Neuer Leistenstil „Durchgehend“: transparente Leiste über die ganze Breite oben wie bei macOS (Einstellungen → Leiste → Stil)
- Steam und andere X11-Programme ohne schwarzen Kasten: jedes Fenster (auch Update-Dialog, Freundesliste, Menüs) ist jetzt ein eigenes LucentOS-Fenster. Die nötige Technik (Xwayland) startet erst, wenn ein solches Programm geöffnet wird
- Mauszeiger stufenlos einstellbar (Einstellungen → Maus & Tastatur → Zeigergröße), jetzt auch kleiner als bisher
- Mac-App: Scrollen mit Trackpad und Mausrad geht jetzt, weich in kleinen Schritten
- Updates deutlicher: grünes „Aktuell“, wenn nichts Neues da ist (mit Zeit der letzten Prüfung), und blaues „Bereit“ mit „Jetzt neu starten“, sobald ein Update heruntergeladen und geprüft ist – auch nach dem Schließen der Einstellungen
- Neue App „Store“: Apps von Flathub suchen und mit einem Klick installieren, öffnen, entfernen oder aktualisieren. Unter „Arch-Pakete“ gibt es im selben Fenster auch alle Programme aus Arch Linux
- Lesezugang: leer speichern entfernt den Token (bei einem öffentlichen Repo nicht nötig)
- Leiste frei anpassbar (Einstellungen → Leiste): Module umsortieren, entfernen oder hinzufügen (neu: Suche und Energie als eigene Knöpfe), Apps in der Leiste selbst wählen und sortieren oder ganz weglassen, geöffnete Apps wahlweise ausblenden
- Neuer Fensterwechsler: Alt+Tab (am Mac ⌘Tab) zeigt alle Fenster als Kreise auf einem Ring, das gewählte groß in der Mitte. Tab/Umschalt+Tab oder Pfeiltasten wählen, Loslassen wechselt, Esc bricht ab, Klick geht auch
- Claude-Assistent entfernt
- Neu: LucentOS für den Mac – als App „LucentOS“ neben macOS (Apple Silicon)
- Mac-Bedienung: ⌘C/⌘V/⌘X kopieren und einfügen, ⌘Q beendet, ⌘Leertaste sucht, ⌘Tab wechselt Fenster, ⌘←/→ springt an Zeilenanfang/-ende, ⌥←/→ wortweise, ⌃←/→ wechselt die Arbeitsfläche. Sonderzeichen wie am Mac mit ⌥ (⌥L = @, ⌥5 = [, ⌥8 = {). Auf dem Mac von Anfang an an, auf dem PC unter Einstellungen → Maus & Tastatur zuschaltbar (Belegung „Deutsch (Mac)“)

## 17.12.2026
- Behoben: Steam meldete „user namespaces“ fehlen – der Arch-Container erlaubt sie jetzt (wichtig auch für die Sandbox von Browsern)
- Neu: Bluetooth (Einstellungen → Bluetooth) – Geräte suchen, koppeln, verbinden und trennen: Kopfhörer, Lautsprecher, Mäuse, Tastaturen und Controller. Beim ersten Öffnen wird Bluetooth im Arch-Container eingerichtet (dauert etwa eine halbe Minute)
- Neu: iCloud Drive in „Dateien“ – links auf „iCloud Drive“ klicken; beim ersten Mal meldest du dich im Terminal mit Apple-ID, Passwort und Bestätigungscode an. Danach verbindet sich iCloud Drive per Klick
- Neu: Hintergrund-Galerie (Einstellungen → Hintergrund) – acht eingebaute Motive, eigene Bilder aus „Bilder“ und eine Online-Galerie mit ausgezeichneten Naturfotos von Wikimedia Commons (Landschaften, Berge, Seen, Abendrot, Wälder, Weltraum). Ein Klick lädt das Bild in Bildschirmauflösung nach „Bilder/Hintergründe“ und setzt es sofort; Urheber und Lizenz stehen daneben
- Neu: Steam – im Startmenü „Steam“ anklicken. Beim ersten Mal richtet ein Terminal alles ein (fragt nach deinem Passwort), danach startet Steam in einem eigenen Fenster; Spiele laufen auf der Grafikkarte, auch Windows-Spiele über Proton
- „Dateien“ und „Claude“ stehen jetzt auch im Startmenü und in der Leiste
- Neu: Claude als Assistent im System – App „Claude“ (Super+C) oder einfach in der Suche (Super+Leertaste) eine Frage tippen und „Claude fragen“ wählen. Claude kann Einstellungen ändern (z. B. helles Design), Apps und Ordner öffnen und Systeminfos nachsehen. Beim ersten Start fragt die App nach deinem API-Schlüssel von console.anthropic.com
- Schlankere Titelleiste der Fenster (34 statt 44 Pixel) mit kleineren Knöpfen
- Neue Mauszeiger: Textcursor in Textfeldern und im Terminal, Größenpfeile an Fensterrändern, Hand, Verschieben und mehr – Apps aus dem Arch-Container können ihre Zeigerform jetzt selbst wählen (auch ausblenden, z. B. in Spielen)
- Zeigerfarbe wählbar: Hell, Dunkel oder Akzentfarbe (Einstellungen → Maus & Tastatur)
- Deutlich flüssiger: Fenster verschieben braucht pro Bild nur noch etwa ein Sechstel der Rechenzeit (Glas-Unschärfe und Schatten werden nicht mehr bei jedem Bild neu berechnet) – wichtig für 144/165-Hz-Bildschirme
- Text markieren, kopieren und einfügen überall: in den Einstellungen, im Dateimanager und im Terminal – mit Maus (ziehen, Doppelklick = Wort, Dreifachklick = alles) und Tastatur (Strg+A/C/X/V, Umschalt+Pfeile, Strg+Pfeile springt wortweise)
- Terminal: markieren mit der Maus, kopieren mit Strg+C (bei Markierung) oder Strg+Umschalt+C, einfügen mit Strg+Umschalt+V oder Rechtsklick
- Die Zwischenablage funktioniert jetzt auch zwischen LucentOS-Apps und Apps aus dem Arch-Container
- Taskleiste kann sich automatisch ausblenden (Einstellungen → Leiste): sie erscheint, sobald die Maus an den Rand kommt
- Neuer Pfeil in der Taskleiste: zeigt alle laufenden Apps, auch die im Hintergrund, und beendet sie auf Knopfdruck
- Ändern sich Höhe, Abstand oder Position der Leiste, passen sich die Fenster sofort an
- Neuer Dateimanager „Dateien“: kopieren, ausschneiden, einfügen, umbenennen, neue Ordner, Papierkorb mit Wiederherstellen
- Archive entpacken per Doppelklick: zip, tar, tar.gz, tar.zst und gz
- Nach jedem Update zeigt dieses Fenster, was neu ist
- Schnellmenüs in der Leiste: WLAN wählen und Lautstärke regeln (auch mit dem Mausrad über dem Lautsprecher)
- Neue Einstellungsseiten „Bildschirm“ (Auflösung, Bildrate, Skalierung) und „Ton“; „Maus & Tastatur“ mit Beschleunigung, Scrolltempo, Linkshänder und Zeigergröße
- Fenster minimieren und maximieren über Pfeile in der Titelleiste, Super+↓ minimiert
- Weichere Animationen: Arbeitsflächen gleiten, Fenster gleiten in ihre Kachel, Symbole in der Leiste heben sich
- Terminal mit schlichtem Prompt „LucentOS ❯“, wahlweise fish (Einstellungen → Darstellung)
- Behoben: Apps aus dem Arch-Container haben jetzt überall runde Ecken, Fenster bleiben nicht mehr an der Leiste hängen, Tastatur reagiert ohne Druck auf die Windows-Taste
