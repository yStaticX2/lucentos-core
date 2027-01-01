#!/usr/bin/env bash
# Image in QEMU (UEFI) starten, ein paar Tasten schicken und Bildschirmfotos ablegen.
#
#   image/qemu-test.sh out/lucentos-core.img out/test
#
# Ablauf: Start → Suche → Terminal → fetch → Passwort setzen → sperren → falsches und
# richtiges Passwort → Neustart (Daten müssen erhalten bleiben, Start beginnt gesperrt).
# Das Image wird auf 2 GB vergrößert kopiert: lucent-init muss die Datenpartition mitwachsen lassen.

set -euo pipefail
IMG="$1"
DIR="$2"
mkdir -p "$DIR"
MON="$DIR/monitor.sock"
rm -f "$MON"

DISK="$DIR/disk.img"
cp "$IMG" "$DISK"
truncate -s 2G "$DISK"

# Drei USB-Sticks mit den üblichen Dateisystemen
USB=()
for fs in vfat exfat ntfs; do
  truncate -s 64M "$DIR/stick-$fs.img"
  case $fs in
    vfat) /usr/sbin/mkfs.vfat -n STICKFAT "$DIR/stick-$fs.img" ;;
    exfat) /usr/sbin/mkfs.exfat -L StickExfat "$DIR/stick-$fs.img" ;;
    ntfs) /usr/sbin/mkntfs -Q -F -L StickNtfs "$DIR/stick-$fs.img" ;;
  esac > /dev/null
  USB+=(-drive "if=none,id=d$fs,format=raw,file=$DIR/stick-$fs.img" -device "usb-storage,drive=d$fs,id=u$fs,removable=on")
done

ACCEL="tcg"
[ -w /dev/kvm ] && ACCEL="kvm"
echo "QEMU mit $ACCEL"

qemu-system-x86_64 \
  -machine q35,accel="$ACCEL" -global ICH9-LPC.disable_s3=0 -m 1024 -smp 2 \
  -bios /usr/share/ovmf/OVMF.fd \
  -drive file="$DISK",format=raw,if=virtio \
  -vga std \
  -device qemu-xhci -device usb-tablet -device usb-kbd "${USB[@]}" \
  -audiodev none,id=ton -device intel-hda -device hda-duplex,audiodev=ton \
  -nic user,model=virtio-net-pci \
  -display none \
  -serial file:"$DIR/serial.log" \
  -monitor unix:"$MON",server,nowait &
QPID=$!

mon() { printf '%s\n' "$1" | socat - UNIX-CONNECT:"$MON" > /dev/null; }
shot() { mon "screendump $DIR/$1.ppm"; sleep 1; pnmtopng "$DIR/$1.ppm" > "$DIR/$1.png" && rm -f "$DIR/$1.ppm"; }

tippe() { for k in "$@"; do mon "sendkey $k"; sleep 0.25; done; }
PW="l u c e n t 1"

# Warten, bis der Desktop läuft (Software-Emulation ist langsam).
WAIT=25
[ "$ACCEL" = "tcg" ] && WAIT=70
warte() {
  for _ in $(seq 1 "$WAIT"); do
    sleep 1
    kill -0 "$QPID" 2>/dev/null || { echo "QEMU ist beendet"; cat "$DIR/serial.log"; exit 1; }
  done
}
warte
shot boot
# Erster Start: anmelden (ohne Passwort: Enter), dann Fenster „LucentOS wurde aktualisiert“ schließen
mon "sendkey ret"
sleep 3
mon "sendkey ret"
sleep 2

# Alt+R öffnet die Suche, dann „te“ tippen.
mon "sendkey alt-r"
sleep 2
mon "sendkey t"
mon "sendkey e"
sleep 3
shot search

# Terminal starten (erster Treffer) und eine Zeile eintippen
mon "sendkey ret"
sleep 8
shot terminal
for k in f e t c h ret; do mon "sendkey $k"; sleep 0.3; done
sleep 4
shot fetch

# Mitteilung aus dem Terminal (bleibt 5 s sichtbar)
# QEMU sendet US-Tastennamen; mit deutscher Belegung liegt „y“ auf der Taste „z“
tippe n o t i f z spc h a l l o spc w e l t ret
sleep 1.5
shot mitteilung
sleep 5

# USB-Sticks einhängen, im Dateimanager ansehen, einen ohne Auswerfen abziehen
tippe l u c e n t slash f i l e s spc slash slash l a u f w e r k spc s d a spc s d b spc s d c ret
sleep 8
shot usb-sticks
mon "device_del uexfat"
sleep 3
shot usb-abgezogen
mon "sendkey alt-q"
sleep 2

# Kontrollzentrum (Super+A) und Zwischenablage (Super+V)
mon "sendkey meta_l-a"; sleep 3
shot kontrollzentrum
mon "sendkey esc"; sleep 1
tippe l u c e n t slash s e t t i n g s spc slash slash y w i s c h e n a b l a g e spc s e t y e spc k o p i e r t ret
sleep 8
mon "sendkey meta_l-v"; sleep 2
shot zwischenablage
mon "sendkey esc"; sleep 1

# Bildschirmfoto: Home-Taste, dann Enter
mon "sendkey home"; sleep 2
shot fotowerkzeug
mon "sendkey ret"; sleep 3
shot foto-gespeichert
sleep 4

# Terminal links andocken, Arbeitsfläche 2 und zurück
mon "sendkey meta_l-left"
sleep 2
shot angedockt
mon "sendkey meta_l-2"
sleep 1.5
shot arbeitsflaeche-2
mon "sendkey meta_l-1"
sleep 1.5

# Passwort setzen (passwd fragt ohne bisheriges Passwort nur zweimal das neue ab)
tippe p a s s w d ret
sleep 1
tippe $PW ret
sleep 1
tippe $PW ret
sleep 4
shot passwd

# Sperren, falsches Passwort, richtiges Passwort
mon "sendkey meta_l-l"
sleep 2
shot lock
tippe x y z ret
sleep 3
shot lock-falsch
tippe $PW ret
sleep 3
shot entsperrt

# Ruhemodus über die Suche, mit dem Netzschalter wecken: danach gesperrt, Bild und Netz wieder da
mon "sendkey alt-r"; sleep 2
tippe r u h e m ret
zustand() { printf 'info status\n' | socat -t 2 - UNIX-CONNECT:"$MON" | tr -d '\r' | grep -a 'VM status'; }
for _ in $(seq 30); do zustand | grep -q suspended && break; sleep 1; done
zustand | tee "$DIR/ruhe.txt"
NETZ=$(grep -a -c "lucent-net: eth0: 10.0.2.15/24" "$DIR/serial.log")
# Sofort wecken wie ein zu empfindliches Gerät: Das System muss von selbst wieder einschlafen
mon "system_wakeup"
for _ in $(seq 40); do grep -a -q "lucent-init: zu früh aufgewacht" "$DIR/serial.log" && zustand | grep -q suspended && break; sleep 1; done
zustand | grep -q suspended && echo "wieder eingeschlafen" >> "$DIR/ruhe.txt"
# Länger als die 5 Sekunden Schlaf, ab denen ein Wecken als gewollt gilt
sleep 11
mon "system_wakeup"
for _ in $(seq 40); do [ "$(grep -a -c "lucent-net: eth0: 10.0.2.15/24" "$DIR/serial.log")" -gt "$NETZ" ] && break; sleep 1; done
[ "$(grep -a -c "lucent-net: eth0: 10.0.2.15/24" "$DIR/serial.log")" -gt "$NETZ" ] && echo "netz wieder da" >> "$DIR/ruhe.txt"
shot ruhe-aufgewacht
tippe $PW ret
sleep 3
shot ruhe-entsperrt

# Bildschirmmodus wechseln, nicht bestätigen: nach 15 s kommt der alte Modus zurück (gesperrt)
# „-“ liegt bei deutscher Belegung auf der US-Taste „slash“
tippe l u c e n t slash s e t t i n g s spc m o d u s spc 1 0 2 4 x 7 6 8 ret
sleep 8
shot modus-rueckfrage
sleep 30
shot modus-zurueck
tippe $PW ret
sleep 3
mon "sendkey meta_l-ret"
sleep 6

# Neustart: Passwort und Daten müssen erhalten bleiben, der Start beginnt gesperrt.
tippe r e b o o t ret
sleep 5
warte
shot neustart
tippe $PW ret
sleep 3
shot neustart-entsperrt

mon "quit" || true
wait "$QPID" 2>/dev/null || true
echo "---- serielle Konsole ----"
cat "$DIR/serial.log"

# Ohne Startmeldung von lucent-init gilt der Test als fehlgeschlagen.
# Moduswechsel: neuer Modus, dann (ohne „Behalten“) zurück zum vorherigen
grep -q "lucent-shell: Bildschirmmodus .* → 1024x768" "$DIR/serial.log" || { echo "FEHLER: Moduswechsel nicht ausgelöst"; exit 1; }
grep -q "lucent-shell: 1024x768 @" "$DIR/serial.log" || { echo "FEHLER: Desktop nicht im neuen Modus gestartet"; exit 1; }
FIRST=$(grep -a -m1 -o "lucent-shell: [0-9]*x[0-9]* @" "$DIR/serial.log")
AFTER=$(grep -a -A100000 "lucent-shell: 1024x768 @" "$DIR/serial.log" | grep -a -o "lucent-shell: [0-9]*x[0-9]* @" | sed -n 2p)
[ "$AFTER" = "$FIRST" ] || { echo "FEHLER: Modus nicht zurückgestellt ($FIRST → $AFTER)"; exit 1; }

grep -q suspended "$DIR/ruhe.txt" || { echo "FEHLER: Ruhemodus nicht erreicht"; exit 1; }
grep -a -q "lucent-init: aufgewacht nach" "$DIR/serial.log" || { echo "FEHLER: nicht aus dem Ruhemodus aufgewacht"; exit 1; }
grep -q "wieder eingeschlafen" "$DIR/ruhe.txt" || { echo "FEHLER: nach sofortigem Wecken nicht wieder eingeschlafen"; exit 1; }
grep -q "netz wieder da" "$DIR/ruhe.txt" || { echo "FEHLER: nach dem Ruhemodus kein Netz"; exit 1; }

# Neuigkeiten: genau einmal (nach dem Bestätigen nicht mehr, auch nicht nach dem Neustart)
N=$(grep -a -c "lucent-shell: Neuigkeiten für Build" "$DIR/serial.log" || true)
[ "$N" = 1 ] || { echo "FEHLER: Neuigkeiten-Fenster $N-mal gezeigt (erwartet: 1)"; exit 1; }

if ! grep -q "lucent-init: LucentOS Core startet" "$DIR/serial.log"; then
  echo "FEHLER: Das System hat den eigenen Userspace nicht erreicht." >&2
  exit 1
fi
grep -a -q "lucent-init: Ausweichspeicher: [1-9]" "$DIR/serial.log" || { echo "FEHLER: Ausweichspeicher (zram) nicht eingerichtet" >&2; exit 1; }
if ! grep -a -qE "lucent-init: Gerätedatenbank: [1-9][0-9]* Ton, [1-9][0-9]* Eingabe" "$DIR/serial.log"; then
  echo "FEHLER: Gerätedatenbank ohne Soundkarte oder Eingabegeräte." >&2
  grep -a "Gerätedatenbank" "$DIR/serial.log" >&2
  exit 1
fi
for fs in vfat exfat ntfs3; do
  grep -a -q "lucent-init: /dev/sd[a-c] ($fs) unter /run/media/.* eingehängt" "$DIR/serial.log" || { echo "FEHLER: USB-Stick mit $fs nicht eingehängt" >&2; exit 1; }
done
grep -a -q "ohne Auswerfen abgezogen" "$DIR/serial.log" || { echo "FEHLER: Abziehen des USB-Sticks nicht bemerkt" >&2; exit 1; }
if ! grep -q "lucent-net: eth0: 10.0.2.15/24" "$DIR/serial.log"; then
  echo "FEHLER: lucent-net hat per DHCP keine Adresse bekommen." >&2
  exit 1
fi
if ! grep -q "Datenpartition auf .* MB vergrößert" "$DIR/serial.log"; then
  echo "FEHLER: Die Datenpartition wurde nicht vergrößert." >&2
  exit 1
fi
if ! grep -q "(Start Nr. 2)" "$DIR/serial.log"; then
  echo "FEHLER: Nach dem Neustart fehlen die gespeicherten Daten." >&2
  exit 1
fi
if ! grep -q "lucent-init: Passwort geändert" "$DIR/serial.log"; then
  echo "FEHLER: Das Passwort wurde nicht gespeichert." >&2
  exit 1
fi
# Uhrzeit aus dem Netz: nur Hinweis, falls der CI-Rechner kein NTP nach außen erlaubt.
if ! grep -q "lucent-net: Uhrzeit über" "$DIR/serial.log"; then
  echo "WARNUNG: Die Uhrzeit wurde nicht über das Netz gestellt." >&2
fi
rm -f "$DISK" "$DIR"/stick-*.img
