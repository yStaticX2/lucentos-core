# Neuigkeiten in VitreOS

Der oberste Abschnitt erscheint nach einem Update einmal als Fenster auf dem Desktop.
Neue Punkte kommen oben in den aktuellen Abschnitt; ein neuer Tag bekommt einen neuen Abschnitt.

## 02.01.2027
- Konsolen-Modus: Spiele, Apps, WLAN, Bluetooth und Lautstärke im Vollbild, komplett mit dem Controller bedienbar. Er startet über die Home-Taste des Controllers oder das Startmenü. Steam öffnet dort direkt Big Picture. Im Spiel holt dich ein langer Druck auf die Home-Taste zurück
- Eigene Spiele im Konsolen-Modus: unter „Apps“ jede App dazunehmen oder Startdateien (.sh, .AppImage, .x86_64) in den Ordner „Spiele“ legen
- Neue App „Browser“: Tabs in einer Leiste links, rechts, oben oder unten, auch kompakt oder ausgeblendet. Mit Vorschau, angepinnten Tabs, Containern für getrennte Anmeldungen und einem privaten Container. Unbenutzte Tabs schlafen ein und geben ihren Speicher frei. Beim ersten Start richtet er sich einmal ein
- Die Windows-Taste öffnet und schließt das App-Register. Kürzel wie Super+A und das Ziehen mit gehaltener Taste gehen weiter wie bisher

## 01.01.2027
- Schließt du ein Fenster, läuft die App im Hintergrund weiter, wenn sie das selbst so vorsieht, zum Beispiel Discord. Bisher wurde sie nach 3 Sekunden beendet. Ganz beenden geht über ihr Symbol in der Leiste oder „Beenden“ in der Liste laufender Apps
- Wird der Arbeitsspeicher knapp, packt VitreOS selten Gebrauchtes zusammen, statt gleich Programme zu beenden. Bisher konnte dabei zum Beispiel mitten im Spiel das Steam-Fenster aufgehen

## 29.12.2026
- Bildschirmaufnahme: Super+Umschalt+R startet und beendet sie, im Kontrollzentrum gibt es dafür eine Kachel. In der Leiste läuft ein roter Punkt mit der Zeit mit, ein Klick darauf beendet die Aufnahme. Aufgenommen wird der ganze Bildschirm mit Ton, auf Wunsch auch das Mikrofon. Die Videos liegen in „Videos/Bildschirmaufnahmen“
- Aus der App „Bilder“ wird die „Medienvorschau“: Sie zeigt jetzt auch Videos, mit Vollbild (F oder Doppelklick), Springen (←/→) und Lautstärke (↑/↓). Solange ein Video läuft, bleibt der Bildschirm an
- Behoben: Fehlte das Programm hinter einem App-Eintrag, startete der ganze Desktop neu
- Spiele bekommen einen eigenen Eintrag im Startmenü und im App-Register, sobald sie installiert sind: aus Steam, Heroic (Epic, GOG, Amazon) und Prism Launcher. Aus anderen Launchern, wenn sie eine Verknüpfung anlegen. Es dauert höchstens etwa eine Minute; deinstallierte Spiele verschwinden wieder
- Fenster ziehen und in der Größe ändern läuft deutlich flüssiger, vor allem mit vielen offenen Fenstern. Auch die Maus in der Übersicht aller Fenster hängt nicht mehr hinterher
- Schiebst du ein Fenster auf eine andere Arbeitsfläche, wechselst du direkt mit
- Bildschirmfotos heißen jetzt nach dem, was darauf ist, zum Beispiel „Ausschnitt Firefox“ mit Datum und Uhrzeit. Der Name steht schon beim Auswählen am Rahmen
- Der Player auf dem Desktop hat keinen Hintergrund mehr. Schrift und Tasten richten sich nach dem Bild dahinter
- Dock: Das Symbol des App-Registers bekommt beim Anklicken keinen grauen Hintergrund mehr und wird wieder klein, wenn die Maus weg ist
- Behoben: Apps, deren Pfad ein Leerzeichen enthält, ließen sich nicht starten. Dasselbe galt für WLANs mit Leerzeichen im Namen, wenn das Passwort gefragt war

## 27.12.2026
- Behoben: Nach dem Wechsel mit Alt+Tab hielten manche Spiele die Alt-Taste weiter für gedrückt und reagierten nicht mehr richtig

## 26.12.2026
- Behoben: Wechselte man aus einem Spiel in eine andere App und zurück, nahm das Spiel oft keine Klicks und Tasten mehr an
- Behoben: Beim Öffnen von Steam blieb das Bild immer wieder kurz stehen
- Behoben: Am Anmeldebildschirm reagierten Maus und Tastatur auf manchen PCs erst nach einigen Sekunden, weil ein Tonchip den USB-Anschluss aufhielt
- Ist die letzte App geschlossen, beendet VitreOS auch ihre Hilfsdienste und gibt deren Speicher frei. Läuft eine App im Hintergrund weiter, bleibt alles, wie es ist
- Behoben: Nach dem Wechsel zwischen Hell und Dunkel war im Glas eine Umrandung um dahinterliegende Fenster zu sehen

## 25.12.2026
- Neue App „Laufwerke“: USB-Sticks, SSDs und Partitionen einrichten, formatieren, umbenennen, löschen und in der Größe ändern. Das Laufwerk mit VitreOS ist geschützt
- Laufwerke für Windows: legt auf Wunsch alle Partitionen an, die der Windows-Installer braucht, und macht aus einer Windows- oder Linux-ISO einen Installationsstick
- Neues Symbolpaket „VitreOS Mono“: alle Symbole in Weiß und ohne Kacheln, auch bei Apps, die du später installierst. Einstellungen → Designs
- Eigene Symbolpakete und Designs: in Einstellungen → Designs hinzufügen oder in „Dateien“ per Rechtsklick übernehmen. Sie gelten jetzt überall, auch in Leiste, Dock und „Dateien“
- Dateien: Vorschau für Bilder und Dateien rechts (Strg+P) und groß mit der Leertaste
- Dateien: Symbolansicht in drei Größen, Sortieren, Favoriten, Komprimieren, Verknüpfungen, Terminal im Ordner und mehr im Menü „Ansicht“ und per Rechtsklick
- Behoben: Das Bild konnte kurz stehen bleiben, wenn ein Programm wie Steam einen virtuellen Controller anlegt

## 24.12.2026
- Neu: Einstellungen → Designs. Ein globales Design stellt Fensterstil, Symbole und Akzentfarbe in einem Klick um. Symbole lassen sich auch einzeln wählen. Das gilt für alle Apps, ob aus Arch, dem AUR oder Flatpak
- Store: Neue Bereiche „Symbole“ (Papirus, Suru++ Asprómauros, Zafiro, Kora) und „Designs“ (Nordic, Dracula, Catppuccin, Orchis und mehr). Laden, verwenden, wieder entfernen
- Behoben: Lief ein Spiel im Vollbild, landeten Klicks in Steam oft im Spiel. Jetzt bekommt immer das Fenster den Klick, das vorn zu sehen ist

## 23.12.2026
- Behoben: Nach dem Einschalten konnte der Ton komplett hängen. Dann starteten Spiele wie Cozy World nicht, das Mikrofon fehlte und die Bildschirmübertragung brach ab
- Die direkte Bildausgabe für Spiele ist jetzt wirklich aktiv, vorher gab VitreOS beim Einschalten zu früh auf
- Spiele: Im Vollbild bleiben die Bilder auf der Grafikkarte und gehen ohne Umweg an den Bildschirm. Das entlastet den Prozessor deutlich
- Spiele mit OpenGL nutzen jetzt die Grafikkarte, vorher rechnete der Prozessor alles selbst
- Bei Bildfehlern in Spielen: Einstellungen → Fenster → „Direkte Bildausgabe“ ausschalten und neu starten
- Dateien: Mehrere Dateien auf einmal auswählen: Maus auf freier Fläche oder rechts neben einem Namen gedrückt halten und einen Rahmen aufziehen. Mit Strg kommt er zur bisherigen Auswahl dazu
- Dateien in andere Apps ziehen geht jetzt wirklich: am Namen oder Symbol anfassen und über dem Fenster der App loslassen. Die Datei bleibt dabei, wo sie ist
- Bildschirm übertragen: Discord und Browser können jetzt deinen ganzen Bildschirm zeigen. VitreOS fragt vorher jedes Mal nach und meldet, wenn die Übertragung läuft und endet. Dafür einmal im Terminal: lucent-box pacman -S xdg-desktop-portal-wlr
- Dunkles Design: Browser und andere Apps erfahren jetzt, ob du Hell oder Dunkel eingestellt hast
- Spiele: Arbeit im Hintergrund bremst weniger, die Rechenzeit wird gerecht zwischen den Apps geteilt

## 22.12.2026
- Spiele: Die Maus stößt beim Umschauen nicht mehr an den Bildschirmrand, die Kamera dreht sich frei weiter. Im Spielmenü, bei der Suche und beim Fensterwechsel ist der Zeiger wieder da
- Dock: Downloads und Papierkorb öffnen sich nur noch einmal. Ist das Fenster schon offen, kommt es nach vorn
- Neue App „Bilder“: Doppelklick auf ein Foto in „Dateien“ öffnet es. Mit den Pfeiltasten blätterst du durch den Ordner, das Mausrad vergrößert unter dem Zeiger, Ziehen verschiebt, Doppelklick zeigt die volle Größe und R dreht. Handyfotos stehen gleich richtig herum
- iCloud Drive: „Dateien“ zeigt jetzt, was gerade hochlädt (Pfeil mit Balken) und was noch wartet (Uhr). Links in der Seitenleiste steht, wie viele Dateien noch offen sind. Wirkt, sobald iCloud Drive neu verbunden wurde, also nach dem nächsten Start
- WLAN: Weist der Router den PC auf 5 GHz ab, probiert VitreOS es bald noch zweimal und nennt unter Einstellungen → Netzwerk den genauen Grund, z. B. ein anderes Passwort auf 5 GHz
- Ruhemodus: Wacht der PC aus dem tiefen Schlaf dreimal sofort wieder auf, nimmt VitreOS den leichten Schlaf. Lüfter können dabei weiterlaufen
- Mail: Die Anleitung für WEB.DE und GMX sagt jetzt deutlich, dass zusätzlich zum App-Passwort der Haken bei POP3/IMAP nötig ist. Fehlermeldungen sind besser lesbar
- Hintergrundbilder: Auch progressive JPEGs und sehr große PNGs gehen jetzt
- App-Register: Bleibt nach einem Linksklick offen, auch wenn du die Maustaste loslässt. Es geht nur noch mit links auf, und Klicks ins Suchfeld oder auf die Ansichten schließen es nicht mehr
- Ruhemodus: Wacht der PC sofort wieder auf, merkt VitreOS das jetzt zuverlässig, schläft erneut ein und schaltet störende Wecker ab. Vorher hielt es das Aufwachen für gewollt, weil schon das Einschlafen ein paar Sekunden dauert
- Der Bericht zeigt jetzt, wie lange BIOS und Startmenü beim Einschalten brauchen und was den PC aus dem Ruhemodus geweckt hat

## 21.12.2026
- Neues App-Register: Ganz links im Dock öffnet ein Knopf alle Apps über dem unscharfen Desktop. Vier Ansichten zur Wahl: Kacheln, Liste von A bis Z mit Buchstaben am Rand, Themen (Spiele, Internet, Medien …) und Waben. Die zuletzt gewählte Ansicht bleibt. Tab wechselt die Ansicht, Escape schließt
- Ausschalten und Neu starten warten jetzt 3 Sekunden mit einem Ring, der herunterzählt. Bis dahin kannst du mit „Abbrechen“ oder Escape zurück
- Die Suche ist lebendiger: Buchstaben hüpfen beim Tippen herein, die Lupe zuckt mit, Treffer gleiten nacheinander herein und die Liste wächst weich mit
- WLAN: VitreOS lädt jetzt die Funkregeln für Deutschland. Vorher galten die strengeren Weltregeln, und viele Router waren auf 5 GHz gar nicht zu sehen
- Schnee und Regen bewegen sich: In den lebendigen Hintergründen fallen jetzt echte Flocken, und Regentropfen laufen die Scheibe hinab
- Vier neue lebendige Hintergründe: Weihnachtsstube mit blinkendem Baum, Regencafé, Leseecke und Strandhaus mit glitzerndem Meer
- Musik: Spielt etwas, erscheint unten links ein Player mit Cover, Tasten und einem Equalizer, der sich nach der Musik bewegt. Abschalten geht unter Darstellung → Player auf dem Desktop
- Neues Modul „Wiedergabe“ in der oberen Leiste: Titel, Zurück, Pause und Weiter, nur solange etwas läuft. Verschieben unter Einstellungen → Leiste
- WLAN: VitreOS nimmt 5 GHz jetzt auch bei schwächerem Signal und findet es auch, wenn der Router es unter eigenem Namen sendet, z. B. „Heim-5G“
- Einstellungen → Netzwerk: Band selbst wählen (Automatisch, 5 GHz, 2,4 GHz). Bleibt es bei 2,4 GHz, steht dort jetzt der Grund
- Mail: Kopierte Passwörter mit Leerzeichen oder Zeilenumbruch klappen jetzt, „Zeigen“ macht das Passwort sichtbar, und bei einer Ablehnung steht die Antwort des Servers dabei
- Lebendige Hintergründe: Sternenzimmer, Stadtblick und Winterhütte. Draußen wird es hell und dunkel wie in echt, die Uhr geht richtig, die Katze atmet und wedelt
- Klick auf die Lampe im Hintergrund schaltet sie an und aus, Klick auf die Katze streichelt sie
- Die Bewegung braucht kaum Leistung und ruht hinter Fenstern und in Spielen ganz. Abschalten geht unter Darstellung → Bewegter Hintergrund
- Super + Escape (Windows-Taste + Escape) öffnet den Aufgabenmanager. Das Systemmenü liegt jetzt auf Super + Umschalt + Escape
- Store: Arch-Pakete sehen jetzt genauso aus wie Flathub, mit Symbolen, Kategorien, App des Tages und eigener Seite je App. Oben links schaltest du zwischen Flathub und Arch um
- Mail: Zuerst wählst du deinen Anbieter, dann erklärt Mail Schritt für Schritt die Anmeldung, z. B. bei Gmail und WEB.DE
- Alt + D schiebt alle Fenster zur Seite und zeigt den Desktop, noch einmal holt sie zurück. Fenster schließen liegt jetzt auf Alt + Q
- Alle Tastenkürzel lassen sich ändern: Einstellungen → Tastenkürzel, Kürzel anklicken und neue Tasten drücken
- Einstellungen → Leiste: Module und Apps einfach mit der Maus an ihren Platz ziehen, jetzt auch mit Symbolen
- Startmenü beim Einschalten: VitreOS startet nach 5 Sekunden von selbst. Mit den Pfeiltasten wählst du die vorherige Version, Windows (falls vorhanden) oder die BIOS-Einstellungen. Abschalten im Terminal: lucent-install startmenue aus
- Neu im Logo-Menü und in der Suche: Neustart ins BIOS
- Maus und Tastatur gehen nach dem Einschalten zuverlässiger sofort
- Kontrollzentrum: zeigt jetzt, ob du mit 5 GHz oder 2,4 GHz verbunden bist, in der Kachel und in der WLAN-Liste
- WLAN: Die Karte kennt jetzt das Land und nutzt die Funkregeln für Deutschland statt der strengeren Weltregeln
- Für die Fehlersuche: „lucent-net wlan info“ im Terminal zeigt Funkgeschwindigkeit, Signal und wiederholte Pakete

## 20.12.2026
- Wunderlampe: Fenster kommen beim Öffnen aus ihrem Symbol im Dock heraus und verschwinden beim Schließen und Verkleinern wieder darin
- Neue große Animation nach dem Einschalten und Anmelden
- Überall weiche Bewegungen: Dock und Leiste werden sanft breiter und schmaler, dazu Einstellungen, Dateien, Notizen, Kalender, Aufgabenmanager und Terminal
- Menüleiste oben anpassen: Teile umsortieren, weglassen und Abstandhalter einfügen (Einstellungen → Leiste)
- Rechtsklick auf eine Hintergrund-App in der Leiste: öffnen oder beenden
- Apps von Flathub zeigen jetzt ihre echten Symbole statt Buchstaben
- Updates zeigen beim Herunterladen einen Ladebalken mit Restzeit
- Die Suche öffnet jetzt nur noch mit Alt+R, die Windows-Taste allein tut nichts mehr
- Alt+Tab ist flüssig und zeigt nur die Fenster der aktuellen Arbeitsfläche
- WLAN: Nach einem kurzen Abbruch bleibt der PC auf dem schnellen 5-GHz-Band und kehrt von 2,4 GHz von selbst dorthin zurück. Band und Abbrüche stehen unter Einstellungen → Netzwerk
- Aufgeräumt: „Update über USB-Stick“ und „Apps aus dem Arch-Container aktualisieren“ sind weg. Arch-Apps aktualisierst du im Terminal mit sudo pacman -Syu
- Terminal und Arch-Apps finden das Internet jetzt auch, wenn das WLAN erst nach dem Öffnen verbunden ist
- pacman: Nach einer abgebrochenen Installation bleibt die Paketdatenbank nicht mehr gesperrt
- Store neu gestaltet: App des Tages, Kategorien, und jede App hat eine eigene Seite mit Bildern, Größe und Beschreibung
- Neue App Mail: lesen, schreiben, antworten, Anhänge. Geht mit Gmail, GMX, Web.de, iCloud, Yahoo, Posteo und vielen anderen, nicht mit Outlook und T-Online
- Neue App Notizen: sichert von selbst, durchsuchbar, alles liegt als Textdatei in Dokumente → Notizen
- Neuer Texteditor: öffnet .txt, .md und andere Textdateien aus dem Dateimanager
- Neue App Kalender: Monatsansicht mit Terminen, auf Wunsch jeden Tag, jede Woche, jeden Monat oder jedes Jahr
- Neuer Aufgabenmanager: Programme beenden, dazu Verlauf von Prozessor, Grafik, Speicher, Netz und Laufwerken
- Sicherheit: Verschlüsselte Verbindungen prüfen jetzt lückenlos, ob der Server wirklich der richtige ist
- Neue Menüleiste oben: ganz durchsichtig, links die Menüs der aktiven App, rechts Uhr, Kontrollzentrum und Hintergrund-Apps
- Neues Dock unten: angeheftete und geöffnete Apps, Downloads und Papierkorb
- Die alte Leiste gibt es weiter: Einstellungen → Leiste → Aufbau „Klassisch“
- Super+Tab zeigt alle Fenster auf einen Blick, ein Klick holt eins nach vorn
- Zeiger auf ein App-Symbol: Live-Vorschau der Fenster, mit Schließen-Knopf
- Mitteilungszentrale: Klick auf die Uhr oder Super+N zeigt alles gesammelt, nach App sortiert
- Mitteilungen von Discord, Browsern und anderen Apps kommen jetzt an
- Versionen heißen jetzt „Beta v0.5“
- App-Symbole überall: Suche, Alt+Tab, Leiste und Menüs zeigen jetzt auch SVG-Symbole und die Symbole der Fenster selbst
- Terminal mit allen Befehlen aus Arch Linux (bash aus dem Arch-Container), umschaltbar unter Darstellung
- Arch-Pakete: Die Suche findet jetzt auch das AUR und installiert von dort
- Hintergrundbilder sind scharf: passend zum Bildschirm geladen und sauberer verkleinert
- Ruhemodus: Tastaturen wecken den PC zuverlässiger, auch Gaming-Tastaturen mit Mausfunktion
- Prism Launcher bekommt Java 25 automatisch dazu
- Autostart: Unter Apps festlegen, was nach dem Anmelden startet
- Spiele öffnen gleich im Vollbild (abschaltbar unter Fenster)
- Neue Kürzel: Alt+R öffnet die Suche, Alt+1 bis Alt+5 wechselt die Arbeitsfläche (jetzt fünf)
- Neue Start-Animation beim Laden des Desktops
- Dieses Fenster schließt nur noch mit „Alles klar“ und lässt sich unter Über VitreOS wieder öffnen
- „Zurück zur vorherigen Version“ ist unter Updates leichter zu finden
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
