#!/usr/bin/env bash
# Image in QEMU (UEFI) starten, ein paar Tasten schicken und Bildschirmfotos ablegen.
#
#   image/qemu-test.sh out/lucentos-core.img out/test
#
# Ergebnis: boot.png (Desktop), search.png (Suche mit „te“), serial.log (Kernel- und init-Meldungen)

set -euo pipefail
IMG="$1"
DIR="$2"
mkdir -p "$DIR"
MON="$DIR/monitor.sock"
rm -f "$MON"

ACCEL="tcg"
[ -w /dev/kvm ] && ACCEL="kvm"
echo "QEMU mit $ACCEL"

qemu-system-x86_64 \
  -machine q35,accel="$ACCEL" -m 1024 -smp 2 \
  -bios /usr/share/ovmf/OVMF.fd \
  -drive file="$IMG",format=raw,if=virtio \
  -vga std \
  -device qemu-xhci -device usb-tablet -device usb-kbd \
  -nic user,model=virtio-net-pci \
  -display none \
  -serial file:"$DIR/serial.log" \
  -monitor unix:"$MON",server,nowait &
QPID=$!

mon() { printf '%s\n' "$1" | socat - UNIX-CONNECT:"$MON" > /dev/null; }
shot() { mon "screendump $DIR/$1.ppm"; sleep 1; pnmtopng "$DIR/$1.ppm" > "$DIR/$1.png" && rm -f "$DIR/$1.ppm"; }

# Warten, bis der Desktop läuft (Software-Emulation ist langsam).
WAIT=25
[ "$ACCEL" = "tcg" ] && WAIT=70
for _ in $(seq 1 "$WAIT"); do
  sleep 1
  kill -0 "$QPID" 2>/dev/null || { echo "QEMU ist beendet"; cat "$DIR/serial.log"; exit 1; }
done
shot boot

# Super-Taste allein öffnet die Suche, dann „te“ tippen.
mon "sendkey meta_l"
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

mon "quit" || true
wait "$QPID" 2>/dev/null || true
echo "---- serielle Konsole ----"
cat "$DIR/serial.log"

# Ohne Startmeldung von lucent-init gilt der Test als fehlgeschlagen.
if ! grep -q "lucent-init: LucentOS Core startet" "$DIR/serial.log"; then
  echo "FEHLER: Das System hat den eigenen Userspace nicht erreicht." >&2
  exit 1
fi
if ! grep -q "lucent-net: eth0: 10.0.2.15/24" "$DIR/serial.log"; then
  echo "FEHLER: lucent-net hat per DHCP keine Adresse bekommen." >&2
  exit 1
fi
