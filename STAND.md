# Beta v0.14.0: Konsolen-Modus und eigener Browser (02.01.2027)

- Konsolen-Modus: `lucent-apps konsole` (`apps/src/konsole.rs`), eigenes Vollbildfenster mit Spiele, Apps, WLAN, Bluetooth, System und Bildschirmtastatur. Controller liest `apps/src/pad.rs`
  direkt über evdev, nie exklusiv und nur, solange das Fenster die Eingaben hat. Der virtuelle Controller von Steam (28de:11ff) zählt nicht, sonst käme jeder Druck doppelt.
- Home-Taste: Die Shell öffnet Controller jetzt auch, lässt den Kernel aber alles außer `BTN_MODE` wegfiltern (`only_guide`, EVIOCSMASK). Kurz: Konsole öffnen oder nach vorn holen.
  In Spielen und Steam erst ab 0,8 s, der kurze Druck gehört dort Steam.
- Eigene Auswahl steht in `~/.config/lucent/konsole.conf` (`+id` dazu, `-id` weg). Startdateien aus `~/Spiele` laufen im Arch-Container. Windows-Spiele (.exe) gehen so nicht, sie gehören in Steam.
- Browser: `userspace/browser/browser.c`, GTK 4 und WebKitGTK 6, läuft im Arch-Container (`lucent-box browser`, richtet die Pakete beim ersten Mal ein). Die Oberfläche ist eigen, die Engine nicht.
- Sparen: Tabs ohne Ansicht haben keinen Web-Prozess. Wiederhergestellte Tabs laden erst beim Anklicken, unbenutzte schlafen nach 10 Minuten (einstellbar). Halb ausgefüllte Formulare gehen dabei verloren.
- Container: je eine eigene `WebKitNetworkSession` mit eigenen Cookies und Daten. Werbeblocker: kurze feste Liste, kein Ersatz für uBlock. Erweiterungen, Verlauf und Lesezeichen gibt es nicht.
- Speicher (GitHub, ohne Grafikkarte, eine einfache Seite, PSS): Browser 385 bis 436 MB, Firefox 626 MB. Jede weitere Seite rund 120 MB, schlafend 0. Mit `GSK_RENDERER=cairo` rund 50 MB weniger, aber mehr CPU bei Videos.
- Test: `image/browser-test.sh` im Ablauf „Browser testen“.
- Offen: alles am echten PC, vor allem Controller, Steam Big Picture, Videos und Anmeldungen im Browser.

---

# Beta v0.13.1: Hintergrund-Apps bleiben an, Ausweichspeicher (01.01.2027)

- `Action::Close` schließt nur noch das Fenster. Die Regel aus 0.8.7 (SIGTERM nach 3 s ohne Fenster) traf auch Discord und alle anderen Apps, die absichtlich weiterlaufen.
- „Beenden“ (`Action::QuitApp`) beendet den Prozess nach 3 s, wenn er noch läuft und das Fenster noch offen ist oder er gar keins mehr hat. Öffnet er ein anderes Fenster
  (Frage nach dem Speichern, zweite App im selben Prozess), bleibt er. X11-Apps werden nur noch gebeten: Der Prozess hinter ihren Fenstern ist Xwayland, sein Ende träfe alle X11-Apps.
- Ausweichspeicher: `lucent-init` (`zram`) richtet `/dev/zram0` mit LZ4 ein, halb so groß wie der Arbeitsspeicher. Anlass: Am 30.12. beendete der Kernel bei vollem Speicher neunmal
  `steamwebhelper`, Steam baute danach sein Fenster neu auf.
- Geprüft: Tests von `lucent-shell` und `lucent-init`, Schließen und Beenden kopflos mit einem Testprogramm, Swap-Kopf gegen `mkswap`. Der QEMU-Test verlangt jetzt die Meldung „Ausweichspeicher“.
- Windows-Taste allein gedrückt und losgelassen öffnet und schließt das App-Register (`super_tap` in `desktop.rs`). Andere Taste oder Maustaste dazwischen: kein Öffnen. Nicht mit „Tastenkürzel wie am Mac“.
- Offen: alles am echten PC (Discord schließen und zurückholen, `/proc/swaps`, Verhalten bei vollem Speicher).

---

# Beta v0.13.0: Medienvorschau und Bildschirmaufnahme (29.12.2026)

- Beides braucht `ffmpeg` im Arch-Container (in `TOOLS` von `lucent-box`, kommt beim Einrichten und beim nächsten Aktualisieren mit). Fehlt es, führt ein Knopf zum Installieren.
- Medienvorschau: `apps/src/media.rs` (Oberfläche, vorher `pictures.rs`) und `apps/src/video.rs` (Abspieler). `ffmpeg` liefert Rohbilder über eine Pipe, ein zweites den Ton für `pw-cat`;
  das Bild folgt dem Ton. Eigene Apps können Vollbild, Zeiger ausblenden und den Bildschirm wach halten (`zwp_idle_inhibit_manager_v1`, auch für fremde Apps).
- Bildschirmaufnahme: `shell/src/record.rs`. Die Hauptschleife kopiert höchstens 60-mal je Sekunde das fertige Bild in einen Vorrat aus drei Bildern, ein Faden schreibt sie an `ffmpeg`
  (`h264_vaapi`, sonst `libx264`). Kommt `ffmpeg` nicht nach, fehlen Bilder in der Aufnahme, nie auf dem Schirm. Eine MP4-Datei von Anfang an (`hybrid_fragmented`): Nach einem Abbruch
  bleibt sie bis auf etwa die letzte Sekunde abspielbar. Dafür keine B-Bilder, sonst schreibt `ffmpeg` 9.1 oft erst am Ende.
- Im Vollbild kommt das Bild des Spiels direkt in die Aufnahme (`Desktop::film`), Mitteilungen davor also nicht. Sperren, Ruhemodus und unter 500 MB freier Platz beenden sie.
- Kosten: Solange aufgenommen wird, geht ein Vollbildspiel nicht direkt aus dem Grafikspeicher auf den Schirm. Gemessen kopflos mit 1920x1080 und gedachten 165 Hz: Shell 0 → 25 %,
  `lucent-gpu` 0 → 10 %, `ffmpeg` 7 % eines Kerns, die Bildrate blieb bei 165.
- Ton und Bild lagen im Test 0 bis 19 ms auseinander. Der Ton wird um 30 ms verschoben, weil er vor den Lautsprechern abgegriffen wird.
- Absturz behoben: `apps::launch` prüft vorher, ob es das Programm gibt. Rust brach sonst nach einem Fehlstart die ganze Shell ab, weil sie SIGCHLD ignoriert.
- Weggelassen: einzelnes Fenster oder Bereich aufnehmen, Schnitt, Streaming, HDR-Farben. Bei mehreren Grafikkarten nimmt die Aufnahme immer die erste (`renderD128`).
- Offen: alles am echten PC, vor allem Aufnahme in einem Vollbildspiel, echtes Mikrofon, Bluetooth-Kopfhörer, Verhalten bei vollem Datenträger, Rückfall auf `libx264`.

---

# Beta v0.12.0: Flüssigere Fenster, Spiele als eigene Apps (29.12.2026)

- Ruckeln, Ursache: Jede Bewegung zeichnete alle Glasfenster unter dem vordersten neu, die Übersicht auch Verdecktes, und scharfe Vorschaubilder (bis 20 ms) entstanden im Hauptfaden.
  Jetzt: Vorrat unter dem vordersten Fenster (`shell/src/under.rs`, Kacheln zu 64 px), drei Helferfäden für Zeilenarbeit (`ui/src/par.rs`, auf den Punkt gleiches Bild), Vorschaubilder im
  Nebenfaden (`overview.rs` `Shrinker`), Verdecktes auslassen (`uncovered`). Größe ändern: höchstens eine offene Größe je App, die neueste nach ihrem Bild oder nach 100 ms (`resize_tick`).
- Gemessen mit `--bench 1920x1080` und den Einstellungen des Nutzers, Schnitt in ms (165 Hz = 6,06 ms): Ziehen mit 8 Fenstern 18,1 → 0,9, Größe ändern mit 8 Fenstern 20,4 → 1,3,
  Übersicht öffnen 9,5 → 3,2, schließen 25,7 → 2,8, Maus in der Übersicht zu spät 40 → 0 von 300. Einzelne Spitzen bleiben: Alt+Tab öffnen rund 20 ms, Übersicht schließen 12 bis 20 ms.
- Protokoll: Hänger über 100 ms nennen jetzt den Schritt, nach dem Ziehen steht eine Zeile mit verpassten Bildern (`Watch`).
- Spiele: `box/src/games.rs` liest Steam (`appmanifest_*.acf` aller Bibliotheken, ohne Proton und Laufzeiten), Heroic (Listen je Laden), Prism (Instanzen) und Einträge der Kategorie Game aus
  `~/.local/share/applications`. Symbol: `steam_icon_ID`, sonst Titelbild (`cover`, gerechnet von `rsvg-convert` ohne Rechte), sonst Symbol des Launchers.
  Auslöser `check_new_apps` (minütlich und beim Öffnen des Startmenüs) ruft `lucent-box apps --spiele`; ohne Änderung (`.spiele`) passiert nichts.
  Grenzen: GOG, Amazon, Zoom und eigene Spiele in Heroic nur nach dessen Programmcode gebaut, nicht mit echten Daten geprüft. Lutris, Bottles und itch nur über Verknüpfungen, die sie selbst anlegen.
  Liegt eine Steam-Bibliothek auf einer anderen Platte, löst erst die Änderung im Hauptordner das Einlesen aus.
- Startbefehle: `ui/src/argv.rs` trennt und verbindet Wörter mit Anführungszeichen (Shell, Einstellungen, lucent-box).
- Mitwechseln (`move_to_ws`), Namen der Bildschirmfotos (`shot.rs`), Player ohne Hintergrund mit Schriftfarbe nach dem Bild (`dock.rs` `wall_ink`), Register-Symbol im Dock.
- Enthält 0.11.2. Geprüft: Tests aller geänderten Programme, Vorschaubilder, echte Launcher-Ordner eingelesen. Offen: alles am echten PC, Spielstart aus dem Menü.

---

# Beta v0.11.2: Alt klemmt in Spielen nach Alt+Tab nicht mehr (27.12.2026)

- Beim Wechsel mit Alt+Tab bekam ein Spiel „Alt gedrückt“, aber nie „Alt los“: Der X-Fokus war weg, bevor Xwayland die Tasten losließ. Jetzt merkt sich `wl.rs` die Tasten je App (`down`)
  und lässt sie los (`release_held`), sobald der Umschalter offen ist, spätestens vor dem Fokuswechsel. Test `gehaltene_tasten_loslassen`.
- Nachgestellt kopflos mit Proton 9.0 und einem eigenen Windows-Testprogramm (Raw Input, ClipCursor, SetCursorPos): vorher fehlte „los“ bei jedem Wechsel, jetzt kommt es an.
  Fokus, Klicks, Tasten und relative Mausbewegung kamen dort auch vorher schon an.
- Offen: ob das SimRail wirklich heilt. Der Nutzer hatte den Fehler dort auch mit 0.11.1.

---

# Beta v0.11.1: Spiele nehmen nach dem App-Wechsel wieder Eingaben an (26.12.2026)

- Spiele, die sich beim Fokusverlust selbst minimieren (`XIconifyWindow`, üblich bei Vollbildspielen unter Wine/Proton und SDL), bekamen nie `WM_STATE` Iconic und danach Normal.
  Sie hielten sich weiter für minimiert und verwarfen Eingaben. Jetzt `xwm.rs` `set_iconic` (dazu `_NET_WM_STATE_HIDDEN`), nachgeführt in `wl.rs` `sync_x`; `focus` setzt Normal vor dem Fokus.
- Nachgestellt kopflos mit Xwayland und einem X11-Testspiel: vorher alle Eingaben verworfen, nachher Klick, Taste, Rohbewegung und Mausfang nach zwei Wechseln in Ordnung.
- Offen: am PC mit einem echten Proton-Spiel (SimRail) prüfen. Holt ein Programm sein minimiertes X11-Fenster selbst zurück (XMapWindow), bemerkt die Shell das nicht, weil es bei X eingeblendet bleibt.

---

# Beta v0.11.0, Nachtrag: serielle Ausgabe, USB-Ton, Aufräumen, Glas (26.12.2026)

- Steam-Ruckler, eigentliche Ursache: Das veröffentlichte Abbild ist mit `LUCENT_DEBUG=1` gebaut. Dienste und alle Apps schrieben deshalb auch auf echten PCs auf `/dev/ttyS0` (rund 11 KB/s).
  Ist der Puffer voll, wartet jedes `eprintln!` der Shell. Nachgestellt mit gebremstem Pseudo-Terminal: bis 1711 ms Stillstand, mit eigenen Protokollen 6 ms.
  Jetzt entscheidet `lsys::serial_debug()`: seriell nur in QEMU (DMI-Hersteller) und wie bisher auf ARM, sonst `/run/log/NAME.log`.
- Apps haben eigene Protokolle: `~/.cache/lucent/apps/NAME.log`, bei jedem Start leer, über 8 MB geleert (`shell/src/apps.rs` `open_log`, `trim_logs`).
- Maus beim Anmelden: `snd-usb-audio` brauchte am PC des Nutzers für den Mainboard-Ton 5,8 s und hielt den ganzen USB-Hub auf, die Maus kam erst 12,4 s nach dem Kernelstart.
  `driver_async_probe=snd-usb-audio,usbhid` in `CONFIG_CMDLINE`. Nur im Kernelbau, am PC prüfen (`dmesg | grep "usb 1-"`).
- Nach der letzten App: `shell/src/tidy.rs` beendet Xwayland, Portale, Bedienungshilfen und Flatpak-Helfer, wenn zweimal im Abstand von 3 s kein fremdes Programm mehr läuft.
  Unbekannte Namen heißen immer „nichts tun“. Dazu startet `lucent-gpu` neu und die Vorräte der Shell werden geleert (`slim`).
- Umrandung im Glas: Der Schlüssel von `ensure_wall_blur` kannte Hell/Dunkel nicht. Test `keine_umrandung_hinter_glas`: Sprung vorher 36 bis 38, jetzt höchstens 3 je Farbkanal.
- Geprüft: alle Tests mit leerem HOME, musl-Bau. Offen: alle vier Punkte am echten PC.

---

# Beta v0.11.0: Symbolpakete, Dateien, Laufwerke, Steam-Ruckler (25.12.2026)

- Steam-Ruckler: `close()` auf ein evdev-Gerät wartet im Kernel rund 20 ms, je Gerät und im Hauptfaden der Shell. Legt ein Programm einen virtuellen Controller an
  (Steam Input), stand das Bild nachgestellt 378 und 394 ms. Jetzt schließt `shell/src/input.rs` `close_later` im Hintergrund, Geräte ohne Nutzen für die Shell werden gemerkt (`ignored`).
  Hängt der Hauptfaden über 100 ms, steht „hing X ms“ im Protokoll. In kopflosen Läufen legte Steam selbst keinen Controller an: am PC prüfen.
- Symbolpakete: `ui/src/pack.rs`. `Palette::from_settings` ruft `select`, gezeichnet wird über `draw_app` und `IconCache::draw`. Bilder fremder Themen schreibt lucent-box
  nach `/var/cache/lucent-icons/paket` (`export_pack`); fehlt dort eines, bleibt das eigene Symbol. Vorschau aller Symbole: `ui/examples/abzug.rs`.
- Eigenes Paket „VitreOS Mono“: `mono` rechnet jedes App-Symbol live um (Kachel weg, Motiv größer), daher auch bei neuen Apps. Für GTK, Qt und Flatpak baut `export_mono` ein Symbolthema.
  Wer an der Umrechnung dreht, erhöht `pack::REV`. Flächen, die immer dunkel sind, setzen `pack::use_ink`.
- Neue Apps: `lucent-box apps` läuft auch nach direktem `pacman`/`yay` (Hook `zz-vitreos-apps.hook`) und nach `flatpak` im Terminal (`check_flatpak`, vergleicht `.changed`).
  Zum Schluss schreibt es `.fertig`, darauf lädt die Shell Dock und Startmenü neu.
- Eigene Designs: `lucent-box design importieren|weglegen` (Archiv, Themenordner oder lose Bilder), in Einstellungen → Designs und in „Dateien“ per Rechtsklick.
- Dateien: Symbolansicht, Sortieren, Vorschauspalte (Strg+P) und große Vorschau (Leertaste), Favoriten, Komprimieren, 7z/rar/xz und mehr (`files/src/view.rs`, `fsops.rs`). Merkt sich alles in `~/.config/lucent/dateien.conf`.
- Neue App „Laufwerke“ (`apps/src/disks.rs`), Arbeit in `box/src/disks.rs` (`lucent-box laufwerk …`): einrichten, anlegen, löschen, formatieren, umbenennen, ext4-Größe, Abbild schreiben.
  Schutz: Passwort, Prüfsumme des angezeigten Stands, Systemlaufwerk gesperrt, `O_EXCL`.
- Windows: Dateisystem „Windows“ legt EFI (300 MB), MSR (16 MB) und NTFS in einem Zug an, vorhandene EFI und MSR werden mitbenutzt, nur GPT. Aus einer Windows-ISO wird ein Stick
  mit FAT32 (nur UEFI); `install.wim` über 4 GB zerlegt wimlib. Dateien kommen über 7z, weil Windows-ISOs UDF sind.
- `mkfs.ntfs` liegt bei Arch in `ntfsprogs`, nicht mehr in `ntfs-3g`.
- Testbau 51860056020 (Branch `icons-laufwerke`) grün, danach über `main` veröffentlicht.
- Geprüft: 248 Tests mit leerem HOME, Partitionieren und ISO-Zerlegen an Abbilddateien (`LUCENT_WIMLIB=…/wimlib-imagex` für den Teil mit wimlib), mkfs-Aufrufe an Dateien, Vorschaubilder hell und dunkel, musl-Bau.
- Offen: Laufwerke an echter Hardware (Auswerfen, Neueinlesen, Formatieren als root), eine echte Windows-ISO samt Start davon, pacman-Hook und Flatpak-Erkennung im fertigen System,
  Steam am PC. Die Shell zeigt alle ~5 s eine Spitze von 14 bis 19 ms, Ursache unbekannt.

---

# Beta v0.10.0: Designs, Symbole und Steam-Klicks (24.12.2026)

- Steam-Klicks: XWayland gibt Klicks dem Fenster, das bei X oben liegt; die Shell meldete die Reihenfolge nie. Jetzt `wl.rs` `sync_x` →
  `xwm.rs` `restack` (ConfigureWindow, Nachbar + Above) nach `desktop.rs` `stacking` (Verstecktes zuunterst), neu nach jedem MapRequest.
  Nachgestellt kopflos mit Xwayland: vorher Klick → Spiel, nachher → Steam. Die Zwischenlösung `klick-fix` beim Nutzer ist danach überflüssig.
- Designs: Katalog `box/src/designs.txt` (von lucent-box und lucent-settings gelesen), Arbeit in `box/src/design.sh` (als Benutzer im Container):
  `lucent-box design liste|vorschau|installieren|entfernen`, `lucent-box theme SCHEMA GTK SYMBOLE`. Geladenes liegt in `~/.local/share/{icons,themes}`
  (Marke `.vom-store`), Verweise in `~/.icons` und `~/.themes`, weil Flatpak-Apps `~/.local/share` nicht als Datenordner sehen.
- Angewendet: gsettings (Portal: Flatpak, GTK 4, Browser), settings.ini von GTK 3 und 4, `~/.config/gtk-4.0/gtk.css` → Thema (libadwaita),
  `kdeglobals` [Icons], `QT_QPA_PLATFORMTHEME=gtk3` über die Marke `~/.config/lucent/qt-gtk`, einmal `flatpak override --user` (Lesezugriff auf Themen).
  Systemthemen aus `/usr/share/icons` sehen Flatpaks über `/run/host/share` (geprüft); GTK-Themen nur aus `/usr/share/themes` werden kopiert.
- Leere Schlüssel heißen „nie gewählt“ („-“ an `theme`): Von Hand eingestellte Themen bleiben, die Seite zeigt sie als aktiv (`liste`, Zeilen `aktiv`).
  Standard ausdrücklich gewählt ist `Adwaita`. Test `eigene_einstellung_bleibt`.
- Startmenü und Dock nehmen Symbole aus dem gewählten Thema (`IconTheme`, Marke `.symbole` im App-Ordner). Dateien im Heimordner nur,
  wenn sie dem Benutzer gehören und im Thema liegen (lucent-box läuft als root).
- Einstellungen: Seite `Page::Designs` (`settings/src/designs.rs`), Schlüssel `appearance.design`, `appearance.gtk[.light]`, `appearance.icons[.light]`.
  Die Shell gibt sie über `apps::look` weiter. Store: Seiten „Symbole“ und „Designs“, `lucent-settings store symbole|designs`.
- Vorschau: `lucent-settings --preview bild.png designs|store-designs|store-symbole SCHRIFTEN` (mit `LUCENT_BOX` als Testskript).
- Geprüft: Tests mit leerem HOME (neu: `design_tests`, `designs::tests`, `aussehen_fuer_fremde_apps`, restack in `anmelden_und_fenster_zuordnen`),
  design.sh mit Test-HOME (Laden aller Einträge im Katalog, Papirus 8 s und rund 250 MB, Vorschauen, Anwenden und Zurücksetzen), Vorschaubilder der drei Seiten, musl-Bau.
- Testbau 51472653703 (Branch `designs`) grün.
- Offen: am PC mit echten Apps (Flatpak-GTK-3 über das Portal, Qt-Apps, libadwaita), Steam mit echtem Spiel.

---

# Beta v0.9.1: Ton beim Einschalten (23.12.2026)

- Fehler in 0.9.0, am PC gefunden: Cozy World startete nicht, Mikrofon und Tongeräte fehlten, Übertragung ging nicht. Eine Ursache: `lucent-gpu` startete über `lucent-box run`
  zeitgleich mit `lucent-box ton liste`, beide starteten die Tondienste. Zwei WirePlumber blockieren PipeWire (nachgestellt: einer antwortet, zwei hängen; Spiel hing in `snd_pcm_prepare`).
- Jetzt: Sperre in `session_services`, jeder Dienst nur einmal, `lucent-gpu` startet ohne Dienste, `wpctl` höchstens 5 s. Neuer Abschnitt in `image/box-test.sh`.
- GPU-Puffer waren in 0.9.0 am PC nie an: Der Container braucht beim Einschalten rund 5 s, die Shell gab nach 4 s auf. Jetzt 20 s (`gpu.rs` `check`), `lucent-box` wartet bis 22 s.
- Vom Nutzer am PC bestätigt (0.9.0 nach Neustart der Tondienste): Cozy World, Mikrofon und Übertragung gehen.
- Messung 0.8.7, 0.9.0 und 0.9.1 im README (`bilder/leistung.png`): mit 16 Hintergrundaufgaben 63, 63 und 1 % verspätete Bilder.
  `CONFIG_SCHED_AUTOGROUP` brachte dabei nichts Messbares.
- Offen: GPU-Puffer am echten Bildschirm, RAM-Anzeige im Aufgabenmanager (Nutzer meldet falsche Werte, gab es schon vorher; Rechnung stimmt mit `free` überein).

---

# GPU-Puffer für Spiele (23.12.2026): Branch `gpu-puffer`, am echten Bildschirm noch nicht getestet

- Weg: `shell/src/wl.rs` `zwp_linux_dmabuf_v1` (Version 4, `commit_gpu`), Formate und Kachelarten der Karte am Bildschirm aus `drm.rs` (`Drm::card`, IN_FORMATS).
  Ist nur das Spiel zu sehen (`Desktop::alone`), zeigt `Drm::scan` den Puffer direkt (AddFB2, Page Flip, sonst SetCrtc). Rückgabe an die App erst nach dem nächsten Wechsel (`gpu::Use`).
- Sonst (Fenster, Menü davor, Foto, Übertragung) liest `lucent-gpu` (`userspace/gpu`) das Bild über libgbm zurück. Es läuft im Arch-Container und ist gegen glibc gebaut,
  weil die Shell keine Grafiktreiber hat. Direkt per mmap lesen dauert 97 ms statt 0,65 ms.
- Rückfall: Ohne Hilfsprogramm oder lesbare Kachelart wird dmabuf nicht angeboten. Marke `$XDG_RUNTIME_DIR/lucent-gpu` („start“, „an“) steuert `MESA_VK_WSI_DEBUG=sw` in `lucent-box`.
  Beides muss zusammenpassen: Mit „sw“ öffnet Vulkan kein Fenster, sobald GPU-Puffer angeboten werden. Auch Testprogramme aus dem Terminal erben „sw“. Schalter: `graphics.dmabuf`.
- Nebenbei behoben: X11-Spiele konnten den Vollbildwunsch verlieren, wenn das erste Bild spät kam (`xwm.rs` `told_full`).
- Messung (Cozy World, 1920x1080, Xwayland, kopflos mit gedachtem 165-Hz-Bildschirm, 8 s), Spiel + Xwayland + Shell in Prozent eines Kerns:
  Vulkan vorher 91 % bei 215 Bildern/s (ungebremst), nachher 15 % bei 165. OpenGL vorher rund 1300 % bei 10 Bildern/s (llvmpipe, rechnete ganz auf dem Prozessor), nachher 16 % bei 165.
  Der gedachte Bildschirm hält die Puffer nur fest, der echte Seitenwechsel ist nicht dabei. Als Fenster kostet das Rücklesen etwa so viel wie vorher das Kopieren.
- Kopfloser Betrieb: `LUCENT_GPU=Pfad/lucent-gpu`, `LUCENT_DIREKT=1`, `LUCENT_KARTE`, `LUCENT_KACHELN`, Befehl `bilder`.
- Geprüft: Tests mit leerem HOME (neu: `gpu_puffer`, `in_formats_lesen`), Cozy World mit Vulkan und OpenGL, Suche über dem Spiel, Bildschirmfoto, Hilfsprogramm abgeschossen,
  AddFB2 mit echten Spielpuffern an der RX 9070 XT.
- Offen: Page Flip am echten Bildschirm, Übertragung mit GPU-Puffern über das echte Portal, `lucent-gpu` über `lucent-box` im fertigen System, Flatpak-Spiele, Ruckler im Alltag.

---

# Dateien: Rahmenauswahl und Ziehen in andere Apps (23.12.2026): Branch `dateien-auswahl`, noch nicht veröffentlicht

- Rahmen (`files/src/main.rs` `Band`): beginnt auf freier Fläche oder in einer nicht markierten Zeile rechts vom Namen (`grips`). Am Namen oder Symbol wird gezogen.
  Strg oder Umschalt behält die Auswahl, Escape stellt sie wieder her, am Rand blättert die Liste weiter (`edge_scroll`).
- Ziehen nach außen ging seit 0.8.7 nicht: „Dateien“ rief `start_drag` nie auf, die Shell kündigte das Angebot nicht an (`data_offer` fehlte) und meldete
  „fertig“, bevor das Ziel die Daten holte. Jetzt samt `accept`, `set_actions`, `finish` und Abbruch (`shell/src/wl.rs` `drag_motion`, `drag_drop`, `dropped`).
  Während des Ziehens bekommt keine App Zeigerereignisse. „Dateien“ bietet nur Kopieren an; im eigenen Fenster wird weiter verschoben (`Event::Drag…`).
- Kopfloser Betrieb: neue Befehle `press` und `release` (linke Maustaste halten).
- Geprüft: Tests mit leerem HOME (neu: `rahmen_waehlt_mehrere`, `ziehen_und_ablegen`), kopflos mit echten Fenstern von GTK 3 und GTK 4 (vier Dateien, auch mit Umlaut, Leerzeichen und #).
- Offen: X11-Programme (Steam) nehmen nichts an, dafür fehlt die Brücke zu XDND. Flatpak-Apps können nur Dateien öffnen, auf die sie Zugriff haben.
  Browser und Discord am PC. Aus anderen Apps in „Dateien“ ziehen geht noch nicht.

---

# Beta v0.9.0: Bildschirmübertragung, dunkles Design für Apps, gerechte Rechenzeit (23.12.2026): noch nicht veröffentlicht

- Übertragung: `shell/src/wl.rs` `ext_image_copy_capture_manager_v1` (nur ganzer Bildschirm, wl_shm). Sichtbar nur für `/usr/lib/xdg-desktop-portal-wlr`
  aus dem Arch-Paket (`share_service`), gefragt wird in der Shell (`share_tick`, `quick.rs` `ask_share`), deshalb `chooser_type=none`.
  Nicht `zwlr_screencopy`: xdg-desktop-portal-wlr 0.8.4 stürzt damit ohne dmabuf ab. Einrichtung in `box/src/main.rs` `desktop_files`.
- Dunkel: `lucent-box theme dark|light` setzt `color-scheme` (Portal) und die settings.ini von GTK 3, die Shell ruft es beim Start und beim Umschalten auf.
- Rechenzeit: `CONFIG_SCHED_AUTOGROUP`, jede App startet in eigener Sitzung (`setsid`). Messung mit nachgestelltem Spiel (144 Hz, 4 Threads) und 16 Jobs:
  35 % der Bilder zu spät, mit nice 10 für die Jobs 0,3 %. Die Wirkung von Autogroup selbst ist noch nicht gemessen.
- Geprüft: Tests (neu: `uebertragung`), Übertragung kopflos mit echtem Portal und PipeWire, GTK 3 und 4 hell/dunkel.
- Offen: Discord und Browser am PC, Übertragung aus dem Vollbild (`direct`), neuer Kernel, Ruckler im echten Spiel.

---

# Maussperre für Spiele (22.12.2026): veröffentlicht mit 4cf144d, hieß noch „Beta v0.8.7“

- `shell/src/wl.rs`: `zwp_relative_pointer_manager_v1` und `zwp_pointer_constraints_v1` (sperren und im Fenster halten), Zustand in `hold`, `sync_hold`.
  Gilt nur für das Fenster vorn unter dem Zeiger (`Desktop::lockable`), alles vom Desktop davor gibt die Maus frei.
  Rohe Bewegung kommt aus `input.rs` (`Event::Motion`, Werte 3 und 4). Der gewünschte Bereich (region) wird nicht beachtet.
- Kopfloser Betrieb: neue Befehle `rel DX DY` (wie eine echte Maus) und `pos` (Zeiger und Form). Test `maussperre`.
- Geprüft: Tests (mit leerem HOME, sonst stören eigene Einstellungen), Cozy World über Xwayland im kopflosen Betrieb (Vollbild und Fenster, Spielmenü, Suche, Fensterwechsel). Vom Nutzer am PC mit echter Maus bestätigt.

---

# Beta v0.8.7: Bilder-App, iCloud-Uploads, WLAN-Grund, leichter Schlaf (22.12.2026): veröffentlicht

- App-Register: `shell/src/register.rs` `register_button`, nur Linksklick, bleibt nach dem Loslassen offen (Test `klicks`). Vom Nutzer am PC bestätigt.
- Dock: Downloads und Papierkorb nur ein Fenster (`shell/src/desktop.rs` `open_folder`), erkannt am Titel „Dateien – Ordner“ (`window_title`). Test `ordner_im_dock_nur_einmal`.
- Neue App „Bilder“ `apps/src/pictures.rs` (`lucent-apps bilder [datei]`), „Dateien“ öffnet Bilder damit. `ui/src/photo.rs`: Drehung nach EXIF,
  verkleinerte Fassungen; SVG über `rsvg-convert`, WebP/GIF/HEIC über `ffmpeg` im Container, falls vorhanden. `ui/src/jpeg.rs` liest jetzt progressive JPEGs.
- iCloud: `files/src/cloud.rs` fragt rclone über `~/.cache/lucent/icloud.sock` (`vfs/queue`, `core/stats`); nicht eingehängt: „Dirty“ in `~/.cache/rclone/vfsMeta`.
  Mit echtem iCloud noch nicht geprüft. Vorschau: `LUCENT_FILES_DEMO=wolke`.
- WLAN: Der Bericht vom 22.12. ließ die Zeile `hint=` weg, weil `harmless()` alles mit „passwort“ entfernt. Daraus folgt: Der Umzug auf 5 GHz wird versucht
  und scheitert im Schlüsselaustausch. Ob das Passwort dort anders ist oder der Router nicht antwortet, unterscheidet erst diese Version (`refused`).
  Versuche nach 10 und 100 s, dann 4 Stunden Ruhe (`move_wait`). Weist 5 GHz ab, geht es sofort auf 2,4 GHz (`other_way`). Der Bericht enthält `net.log`.
- Ruhemodus: PC des Nutzers wacht aus `deep` dreimal nach rund 2 s auf, auch wenn nur der Netzschalter wecken darf. Vierter Versuch jetzt mit `s2idle` (`rounds`).
  Meldungen von lucent-init standen zerstückelt im Kernel-Log und fehlten deshalb im Bericht, behoben in `init/src/sys.rs`.
- Mail: WEB.DE antwortet dem Nutzer „authentication failed“ trotz App-Passwort. Vermutung: POP3/IMAP dort nicht freigegeben. Anleitung und Fehlertext angepasst.
- Geprüft: Tests am Mac, Linux- und Web-Prüfung, WLAN 51101116847 und Testbau 51102118774 grün, Testbilder angesehen.
- Offen beim Nutzer: 5 GHz, Ruhemodus, WEB.DE-Anmeldung, langer Start vor dem Bootmenü.

---

# Beta v0.8.6: Ruhemodus, davor 0.8.5 und 0.8.1 (22.12.2026): veröffentlicht

- 0.8.6 Ruhemodus (`init/src/ruhe.rs`): Es zählt nur noch die echte Schlafzeit (BOOTTIME minus MONOTONIC), unter 5 s gilt als zu früh.
  Vorher zählten Ein- und Aufwachen mit, ein sofortiges Aufwachen sah wie gewollt aus. Dass es das am PC des Nutzers war, ist noch nicht bestätigt.
  `lucent-box bericht` hat neu „Startzeit“ (BIOS und Startmenü aus ACPI FPDT, wenn die Firmware sie liefert) und „Ruhemodus“ (Wecker).
- 0.8.5: App-Register (`shell/src/register.rs`), Bedenkzeit beim Ausschalten (`shell/src/power.rs`), animierte Suche.
  Vorschau: `register`, `register=liste|themen|waben`, `register-200`, `aus-1200`, `neustart-1700`, `tippen-60`.
- 0.8.1: `regulatory.db.p7s` fehlte, das Land blieb auf 00. `image/build.sh` legt sie bei und prüft die Signatur gegen die Kernel-Schlüssel.
- Geprüft: Build 50993368821 und WLAN 50993368781 grün. Zwei „panicked“ im Container-Test (stdio.rs) gab es schon in 0.8.0.
- Offen beim Nutzer: 5 GHz, Ruhemodus, langer Start vor dem Bootmenü (Vermutung: Speichertraining im BIOS), Mail-Anmeldung.

---

# Beta v0.8.0: Wetter, neue Zimmer, Player mit Equalizer, 5 GHz, Mail (21.12.2026): freigegeben und nach `main` geschoben

Rückmeldung zu 0.7.0: Maus geht laut Nutzer inzwischen sofort (nichts geändert). WLAN bleibt auf 2,4 GHz, Mail-Anmeldung klappt nicht:
Ursache bei beidem offen, der Nutzer soll den Text unter „Warum nicht 5 GHz?“ und die Antwort des Mail-Servers nennen.
- `ui/src/air.rs`: Schnee, Regen, Dampf, Glitzern, Lichterkette; nur von der Zeit abhängig, Maske = Zimmer davor. `living.rs` hält dafür
  ein sauberes Bild (`Sky::clean`). Höchstens rund 1 % eines Kerns. Neue Zimmer in `ui/src/scenes/more.rs`.
- `shell/src/player.rs`: Karte unten links (in `work_area`, damit ein großes Fenster sie ganz verdeckt) und Leistenmodul `media`. Bei Pause bleibt sie 2 min.
  Equalizer: `lucent-box ton hoeren` (parec, Monitor der Ausgabe) → `system.rs` `hear` → `ui/src/spectrum.rs`; läuft nur, solange er zu sehen ist.
  Geht das Mithören nicht, zeigt er eine ruhige Welle. Alte Anordnungen bekommen das Modul einmal (`bar.media`). Vorschau: `musik`, `musik=winterhuette`.
- WLAN `net/src/wifi/dev.rs`: `Band`, `band_hint`, `better_band` (auch Namen mit Zusatz, geliehenes Passwort `guess`), danach alle 30 min.
- Mail `post.rs`: `sign_in` versucht ein Passwort mit Leerzeichen bei Ablehnung noch einmal ohne.
- Geprüft auf `beta-0.6`: Build 50881834851, WLAN 50881840693, Systemtest 50887140204 grün.

---

# Beta v0.7.0: Startmenü, Tastenkürzel, lebendige Hintergründe: freigegeben und nach `main` geschoben (21.12.2026)

- `ui/src/living.rs`: stehendes Bild, nur Katze/Uhr/Feuer/Lampe werden neu gerechnet. Beschreibung steckt bei fertigen
  Bildern im PNG-Abschnitt `viTr` (Text, siehe `parse`). `ui/src/scenes.rs`: drei gemalte Szenen, Licht nach dem echten
  Sonnenstand (Mitte Deutschlands). `shell/src/live.rs`: Zeitplan; ruht hinter Fenstern, im Vollbild, gesperrt.
- Gemessen am Mac (1080p): 0,1–0,5 % eines Kerns, 515–893 kleine Teilbilder je Minute.
- Zwei Bilder des Nutzers sind fremde Werke: NICHT ins öffentliche Repo. Fertig unter `work/hintergruende/` (nur lokal),
  er kopiert sie nach ~/Bilder/Hintergründe.
- Tastenkürzel: Liste und Standards in `ui/src/shortcuts.rs`, gespeichert als `keys.<id>`. Aufnahme macht die Shell
  (`!kuerzel ID` von den Einstellungen), denn sie bekommt die Tasten zuerst. Alt+D = `show_desktop` (Fenster `aside`).
- Startmenü: GRUB lädt den Kernel per chainloader. Eintrag „VitreOS“ vor „LucentOS“; \\EFI\\BOOT bleibt der Kernel.
  Updates gehen über BootNext am Menü vorbei; `confirm()` richtet es bei vorhandenen Systemen ein. Bilder:
  `ui/examples/startmenue.rs` + `image/grub/packen.py`. Neustart ins BIOS: OsIndications, `lucent-install bios`.
- Maus tot nach dem Start (Nutzer: gut 5 s): gefunden und behoben ist nur das Rennen um die Geräterechte (IN_ATTRIB, uevent
  vor den Rechten). Ob es das war, ist offen; `lucent-box bericht` hat dafür den Abschnitt „Eingabe-beim-Start“.
- Einstellungen → Leiste: Ziehen (`row_grab`/`row_release`), Vorschau `LUCENT_ZIEHEN=m,1,110`, `LUCENT_TASTE=close`.
- Bilder prüfen: `LUCENT_SZENEN=ordner` bzw. `LUCENT_LEBEND=bild:ordner cargo test -p lucent-ui`, Vorschau `bild=winterhuette`.

---

# Beta v0.6.3: zur Veröffentlichung freigegeben (21.12.2026)

Der Nutzer meldet mit 0.6.2 weiter schlechte Verbindung und nur gut 1 MB/s in Steam. Ursache offen, er soll
`lucent-box bericht` (Abschnitt „Netz“), Band/Signal/Abbrüche und einen Vergleich mit dem Handy schicken.
Neu: Land DE für die Karte (`set_country`), `lucent-net wlan info` (`net/src/wifi/info.rs`), Band im Kontrollzentrum.
Nicht auf Verdacht eingebaut, Berichte widersprechen sich: Steam ohne HTTP/2 (`steam_dev.cfg`), ASPM der Karte aus.
Geprüft: Build 50825202405, WLAN 50824696905, Systemtest 50832336314 grün. Neu im Bau: Linux 7.4.0 (vorher 7.3.10).

---

# Beta v0.6.2: veröffentlicht (20.12.2026)

Der Nutzer hat am 20.12.2026 zugestimmt: 0.6.2 geht nach `main`, sobald Build und Systemtest auf
`beta-0.6` grün sind. Ob sie schon draußen ist, zeigt `git log origin/main`. Für jede weitere Version
gilt wieder: erst fragen, denn jeder Push nach `main` ist sofort ein echtes Update bei ihm.

## Die 14 Wünsche: alle umgesetzt
1. Echte Symbole für Flatpaks. 2. Animationen überall (Shell, Neuigkeiten-Fenster, Einstellungen,
Dateien, Notizen, Kalender, Aufgabenmanager, Text, Verlauf im Terminal; Mail und Store hatten schon
welche; das Terminal hat keine Tabs). 3./4. Abschnitte USB-Update und Arch-Apps weg. 5. Menüleiste anpassbar.
6. Ladebalken (sichtbar erst beim Update NACH 0.6.2). 7. Suche nur mit Alt+R. 8. Start-Animation.
9. pacman ohne Netz. 10. Alt+Tab flüssig. 11. Wunderlampe. 12. WLAN bleibt auf 5 GHz
(fällt der Zugangspunkt aus: nach 11 s auf 2,4 GHz, nach gut 2 min zurück; `setback` in `net/src/wifi/dev.rs`;
WLAN-Test grün, aber nur mit simulierten Geräten).
13. Alt+Tab nur aktuelle Arbeitsfläche. 14. Rechtsklick auf Hintergrund-Apps (Menüleiste und Liste
hinter dem Pfeil der klassischen Leiste); Beenden macht der Dateidienst: `!ende SCHLÜSSEL` an
`lucent-tray/klick`, Flatpaks über ihre Instanz (`files/src/tray.rs` `end`).

## Geprüft auf dem Mac
Alle Tests, Linux- und Web-Prüfung grün; Vorschaubilder angesehen. Bildzeiten 1080p „glas“: Wunderlampe
höchstens 3,5 ms, Anmelden 3,5 ms (Grenze 6,1 ms). Einzelne erste Bilder liegen darüber:
Alt+Tab öffnen 14,6 ms, Mission Control 8,1 ms.

## Noch unbewiesen
- Rocket League: Ursache der Internetprobleme ist beim Nutzer nicht bewiesen. Hilft 0.6.2 nicht: nach Band,
  Signal und Abbrüchen unter Einstellungen → Netzwerk fragen.
- Start-Schriftzug vor der Anmeldung: dass der Monitor noch schwarz war, ist eine Vermutung.
- Beenden einer echten Flatpak-App (Discord) ist nur über die Teilfunktionen getestet, in CI mit einem normalen Programm.

## Was als Nächstes kommt
1. Nach der Veröffentlichung: Rückmeldung des Nutzers zu WLAN, Rocket League und dem Start abwarten.
2. Kleinigkeit: Einstellungen → Darstellung → Kommandozeile, die Beschreibung läuft unter die Auswahl „Arch“.

## Werkzeug
- `work/werkzeug/pruefen.sh` (Tests + Linux + Web, am besten mit `CARGO_BUILD_JOBS=3`) und `wache.sh` (CI abwarten);
  `work/` ist nicht im Repo. Beide schreiben nach `T=…/scratchpad` – im neuen Chat den Pfad oben im Skript anpassen.
- Vorschau aus `userspace/`: `target/release/lucent-shell --preview bild.png 1920x1080 SZENE ../work/fonts`
  (neu: `infobereich`, `infobereich-klassisch`, `neuig-N`),
  `target/release/lucent-settings --preview bild.png SEITE ../work/fonts` (`LUCENT_LADEN=18200000/30800000` zeigt den Ladebalken).
- Messen, wenn sonst nichts läuft: `target/release/lucent-shell --bench 1920x1080 ../work/fonts glas`.
- Mac-Builds bleiben pausiert.

## Später (nicht bestellt)
FreeSync, Spielmodus mit FPS-Anzeige, Nachtlicht. Beim Nutzer noch zu prüfen:
Ruhemodus und Aufwecken, DualSense, GPU-Werte, Mail mit echtem Konto.

---

# Stand der Arbeit (16.12.2026)

## Fertig (kompiliert fehlerfrei für x86_64-unknown-linux-musl)
- `userspace/sys`     – eigene Linux-Systemaufrufe (ohne libc)
- `userspace/init`    – PID 1: Mounts, Geräterechte per Uevent, Dienste, Herunterfahren
- `userspace/ui`      – Toolkit: Canvas, Rasterizer, TrueType, SVG-Pfade, Glas, Paletten,
                        Einstellungen, Animationen, Symbole, Tastaturbelegung, Zeitzonen, PNG
- `userspace/wayland` – eigenes Wayland-Protokoll (Wire-Format, Client-Bibliothek)
- `userspace/shell`   – Compositor: DRM/KMS, evdev, Leiste, Suche, Systemmenü, Fenster,
                        Wayland-Server (wl_compositor, wl_shm, wl_seat, wl_output, xdg_wm_base),
                        Vorschau-Modus (`--preview bild.png 1920x1080 search`)
- `userspace/term`    – Terminal: PTY, xterm-Teilmenge (256 Farben, Truecolor, alternativer
                        Bildschirm), 2000 Zeilen Verlauf (Umschalt+Bild↑/↓, Mausrad)
- `userspace/lsh`     – Kommandozeile mit eingebauten Befehlen (ls, cd, cat, cp, mv, rm, ps,
                        free, fetch, …) – es gibt bewusst keine fremden Programme
- `userspace/net`     – Netzwerkdienst: Kabel-Erkennung per Netlink, eigener DHCP-Client
                        (Paket-Socket mit BPF-Filter), Status in /run/lucent/net für Leiste
                        und Einstellungen, /etc/resolv.conf
- `userspace/settings` – Einstellungen (Darstellung, Leiste, Fenster, Eingabe, Netzwerk, Energie, Info)
- Datenpartition `lucent-data` (ext4): /home und Passwort bleiben über Neustarts erhalten;
  lucent-init vergrößert sie beim ersten Start auf den freien Platz (GPT + Online-Resize)
- Passwörter: SHA-512-crypt in lucent-init (Steuer-Socket mit Antworten), Sperrbildschirm
  im Compositor (Super+L, Systemmenü; mit Passwort startet die Sitzung gesperrt),
  Passwort ändern in den Einstellungen (Seite „Konto“) oder mit `passwd` im Terminal
- Mitteilungen: Datagramm an `$XDG_RUNTIME_DIR/lucent-notify` („app\ntitel\ntext“),
  Glas-Karten oben rechts, `notify` im Terminal, Meldung bei Netzwerk-Wechsel, „Nicht stören“
- Ruhezustand: abdunkeln und Bildschirm aus (DPMS) nach einstellbarer Zeit, mit Passwort
  wird dabei gesperrt
- Uhrzeit: eigener DNS-Auflöser und SNTP-Client in lucent-net (pool.ntp.org, alle 12 h)
- Fenster: Größe an Rändern/Ecken ziehen (oder Super + rechte Maustaste), an Bildschirmränder
  andocken (Ziehen an den Rand, Super+Pfeile, Doppelklick auf Titelzeile maximiert),
  4 Arbeitsflächen (Super+1–4, mit Umschalt Fenster verschieben, Punkte in der Leiste)
- Fremde Wayland-Apps: xkb-Belegung, Popup-Menüs, Unterflächen, Zwischenablage,
  xdg-decoration (GTK zeichnet selbst, foot/eigene Apps bekommen die VitreOS-Titelzeile);
  in CI geprüft mit foot, gtk4-demo und gtk4-widget-factory (`lucent-shell --headless`)
- Apps aus Arch: `lucent-box` (Arch-Container auf /data, pacman + yay/AUR, sudo mit dem
  Systempasswort, D-Bus-Sitzungsbus und PipeWire je Sitzung, Startmenü-Einträge mit echten
  Symbolen). In CI geprüft: Einrichten, yay, AUR-Paket, Firefox im eigenen Compositor
- Eigene Kryptografie und Netzwerk-Werkzeuge: TLS 1.3 (X25519, AES-GCM, RSA/ECDSA, X.509),
  `lucent-fetch` (HTTPS), zstd- und tar-Entpacker, PNG/Deflate-Dekoder
- Bildschirmskalierung 100–200 % (Einstellung oder automatisch): wp_fractional_scale,
  wp_viewporter, buffer_scale; GTK, foot, Firefox und das eigene Terminal zeichnen scharf,
  Umschalten wirkt sofort (auch die Einstellungs-App zeichnet scharf)
- App-Verwaltung in den Einstellungen (Seite „Apps“): Arch-Container einrichten, offizielle
  Pakete suchen, installieren und entfernen mit dem Systempasswort (`lucent-box suche`,
  `installieren`, `entfernen`); AUR bewusst nur im Terminal (`lucent-box yay`)
- WLAN: eigener WPA2- und WPA3-Personal-Client in `lucent-net` (nl80211, Vier-Wege-Handshake,
  SHA-1/PBKDF2/PRF, AES Key Wrap; WPA3: SAE mit P-256 „Hunting and Pecking“, AES-CMAC,
  KDF-SHA256, PMF mit IGTK), offene Netze, gespeicherte Netze (nur root lesbar) mit
  automatischem Verbinden, Seite „Netzwerk“ in den Einstellungen, Klick aufs Symbol in der
  Leiste öffnet sie. Treiber + Firmware: Intel AX200/AX210/BE200, MediaTek MT7921/7922/7925,
  Realtek RTL8852BE/CE/8922AE. In CI gegen hostapd geprüft (mac80211_hwsim, eigener
  Netzwerk-Namensraum): Suche, falsches Passwort, Verbinden, DHCP, Ping, Neustart, offenes Netz,
  WPA3 (falsches/richtiges Passwort, DHCP, Ping)
- Updates (Einstellungen → Über VitreOS → Updates, oder `lucent-install aktualisieren [QUELLE]`):
  Quelle USB-Stick (FAT32 mit `lucentos-update.efi` + `.sig`) oder http(s)-Adresse. Der Kernel
  muss mit dem Update-Schlüssel signiert sein (ECDSA P-256, öffentlicher Teil in
  /etc/lucent/update-key). Er wird als `lucent-neu.efi` abgelegt und nur einmal gestartet
  (UEFI BootNext). Läuft der Desktop nach 40 s, übernimmt lucent-init ihn
  (`lucent-install bestaetigen`, alte Fassung bleibt als `lucent-alt.efi`); sonst startet beim
  nächsten Mal automatisch wieder die alte Fassung. „Zurück“ holt die vorherige Fassung.
  CI signiert jedes Image; echte Updates brauchen das Geheimnis UPDATE_SIGNING_KEY
  (sonst Wegwerf-Schlüssel nur für den Test). In CI per QEMU geprüft (falsche Signatur
  abgelehnt, Update gestartet und übernommen)
- Installer `lucent-install` (Einstellungen → Über VitreOS): legt GPT, EFI-Partition (FAT32,
  eigener Formatierer) und Datenpartition (ext4-Vorlage, wächst online) an, kopiert den Kernel,
  übernimmt Einstellungen, Passwort, WLAN, Dateien und Apps und setzt einen eigenen
  UEFI-Starteintrag (efivarfs) mit `lucent.data=<GUID>`; lucent-init nimmt dann genau diese
  Datenpartition, auch wenn der USB-Stick noch steckt. In CI per QEMU geprüft
- Online-Updates wie bei Arch (ANLEITUNG-UPDATES.md): Versionsdatei `lucentos-update.txt`
  (BUILD_ID) in der Vorabversion „test“ des privaten Repos, Lesezugang per GitHub-Token
  (Einstellungen oder USB-Stick, nur root lesbar), Prüfung durch lucent-init 3 min nach dem
  Start und alle 6 h, Hinweis „Update verfügbar“ im Desktop, „Aktualisieren“ macht System +
  Apps (`lucent-box aktualisieren` = pacman -Syu). Token geht nie an den Dateiserver nach der
  Weiterleitung. In CI gegen nachgebaute GitHub-API geprüft. Update-Schlüssel: GitHub-Geheimnis
  UPDATE_SIGNING_KEY (Kopie beim Nutzer in ~/.lucentos/update-key.pem)
- ISO (UEFI, hybrid, 52 MB) neben dem Image: CD/DVD, VMs, Rufus/Ventoy/dd; Live-System im RAM,
  Installer findet den Kernel im ISO9660. In CI geprüft (CD, Installation, als USB-Stick)
- Kernel-Konfiguration, EFI-Image (ohne Bootloader), CI mit QEMU-Test und Bildschirmfotos
- Repo: github.com/yStaticX2/lucentos-core (privat)

## Als Nächstes
1. Feinschliff Apps: GPU-Puffer (dmabuf) am echten Bildschirm prüfen, Texteingabe (IME, wichtig v. a. für asiatische Sprachen)
2. WLAN: versteckte Netze, WPA3 mit H2E (für 6 GHz), WPA2 mit PMF-Pflicht; Test auf echter Hardware
3. Schutz gegen Zurückstufen: Versionsdatei mitsignieren (bisher nur der Kernel signiert)
4. Apps installieren (Details): Arch-Container mit pacman und yay (entschieden 16.12.2026)
   - eigenes Werkzeug `lucent-box`: Arch-Bootstrap nach /data/arch laden, Signatur prüfen,
     pacman-key einrichten, yay aus dem AUR bauen
   - Start in eigenen Namespaces (Mount, PID), geteilt: /home, Netzwerk, /dev/dri,
     Wayland-Socket, Sound; keine Sandbox wie bei Flatpak
   - .desktop-Dateien aus dem Container erscheinen im Startmenü, Updates über pacman/yay
   - offen: Herunterladen über HTTPS (eigenes TLS oder HTTP + Signaturprüfung)
   - Voraussetzung für große Apps: mehr Wayland-Protokolle (GPU-Puffer, Zwischenablage,
     Dateidialoge), D-Bus, PipeWire
