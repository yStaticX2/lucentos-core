> **Neu: ISO.** In der Vorabversion „test“ liegt auch `lucentos-core.iso` (UEFI). Sie lässt sich
> mit Rufus, Ventoy, balenaEtcher oder `dd` auf einen USB-Stick schreiben, in VirtualBox/VMware
> starten (EFI einschalten!) oder auf DVD brennen. Von der ISO läuft das System im Arbeitsspeicher;
> dauerhaft wird es erst nach „Einstellungen → Über LucentOS → Installieren“.

# LucentOS Core auf dem eigenen PC testen

Das Image ist klein (unter 150 MB). Beim ersten Start wächst die Datenpartition auf den
ganzen Stick. **Alles auf dem Stick wird gelöscht.** Die Festplatten im PC bleiben
unberührt, solange du nicht selbst „Auf Festplatte installieren“ wählst.

## 1. Stick beschreiben (Mac)

Stick einstecken und seine Nummer suchen (z. B. `/dev/disk4`, Größe und Name prüfen!):

```bash
diskutil list external
```

Dann (N durch die Nummer ersetzen, **genau prüfen** – eine falsche Nummer löscht die falsche Platte):

```bash
diskutil unmountDisk /dev/diskN
```

```bash
sudo dd if=lucentos-core.img of=/dev/rdiskN bs=4m && sync
```

```bash
diskutil eject /dev/diskN
```

Alternativ ohne Terminal: balenaEtcher, Image wählen, Stick wählen, „Flash“.

## 2. BIOS-Einstellungen (einmalig)

- **Secure Boot aus.** Der Kernel ist (noch) nicht signiert, sonst startet er nicht.
- UEFI-Modus (CSM aus), das ist bei AM5-Boards Standard.
- Startmenü beim Einschalten: ASUS **F8**, MSI **F11**, Gigabyte **F12**, ASRock **F11**.
  Dort den USB-Stick (UEFI) wählen.

## 3. Was du prüfen solltest

1. Kommt der Desktop? (Wie lange dauert der Start?)
2. Bildschirm: richtige Auflösung, scharf, flüssig? Mehrere Monitore?
3. Maus, Tastatur, deutsche Tasten (ä ö ü ß, @ mit AltGr+Q)
4. Netzwerk: Kabel, dann WLAN (Klick aufs Symbol oben rechts)
5. Terminal öffnen (Super-Taste, „te“, Enter), `fetch` eingeben
6. Einstellungen → Über LucentOS: Prozessor und Speicher richtig erkannt?
7. Ton (noch ungetestet auf echter Hardware)
8. Ausschalten und Neustart über das Menü

## 4. Wenn etwas nicht geht

Ein **Handyfoto vom Bildschirm** reicht meistens. Dazu schreib bitte:
- an welcher Stelle es hängt (schwarzer Bildschirm, Text, Desktop …)
- Mainboard-Modell und ggf. WLAN-Karte

Schwarzer Bildschirm direkt nach dem Start: 30 Sekunden warten, dann den Monitor-Anschluss
wechseln (anderer DisplayPort/HDMI), Foto von allem, was zu sehen ist.

## Installieren (erst wenn der Test gut aussieht)

Einstellungen → Über LucentOS → „Auf Festplatte installieren“. Die gewählte Platte wird
**komplett gelöscht** – am besten eine freie SSD nehmen, nicht die mit Windows/Arch.
