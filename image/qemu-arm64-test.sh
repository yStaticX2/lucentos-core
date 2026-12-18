#!/usr/bin/env bash
# ARM64-Image in QEMU (virt, UEFI) starten, Desktop und Terminal fotografieren.
#
#   image/qemu-arm64-test.sh out/lucentos-core-arm64.img out/arm64
#
# Auf x86-Runnern läuft das emuliert (langsam), auf dem Mac später mit HVF (schnell).

set -euo pipefail
IMG="$1"
DIR="$2"
mkdir -p "$DIR"
MON="$DIR/monitor.sock"
rm -f "$MON"
DISK="$DIR/disk.img"
cp "$IMG" "$DISK"
truncate -s 2G "$DISK"

CODE=/usr/share/AAVMF/AAVMF_CODE.fd
cp /usr/share/AAVMF/AAVMF_VARS.fd "$DIR/vars.fd"

qemu-system-aarch64 \
  -machine virt -cpu max -m 2048 -smp 4 \
  -drive if=pflash,format=raw,readonly=on,file="$CODE" \
  -drive if=pflash,format=raw,file="$DIR/vars.fd" \
  -drive if=none,id=d0,file="$DISK",format=raw -device virtio-blk-pci,drive=d0 \
  -device virtio-gpu-pci,xres=1920,yres=1080 \
  -device qemu-xhci -device usb-kbd -device usb-tablet \
  -nic user,model=virtio-net-pci \
  -display none \
  -serial file:"$DIR/serial.log" \
  -monitor unix:"$MON",server,nowait &
QPID=$!

mon() { printf '%s\n' "$1" | socat - UNIX-CONNECT:"$MON" > /dev/null; }
shot() { mon "screendump $DIR/$1.ppm"; sleep 1; pnmtopng "$DIR/$1.ppm" > "$DIR/$1.png" && rm -f "$DIR/$1.ppm"; }
tippe() { for k in "$@"; do mon "sendkey $k"; sleep 0.3; done; }

# Emuliert dauert der Start lange: auf den Desktop warten (lucent-shell meldet sich)
for i in $(seq 1 300); do
  sleep 1
  kill -0 "$QPID" 2>/dev/null || { echo "QEMU ist beendet"; cat "$DIR/serial.log"; exit 1; }
  grep -q "lucent-shell: [0-9]*x[0-9]* @" "$DIR/serial.log" && { echo "Shell nach ${i}s"; break; }
done
sleep 30
shot desktop
mon "sendkey ret"; sleep 3; mon "sendkey ret"; sleep 3  # anmelden, dann Fenster „wurde aktualisiert“ schließen
mon "sendkey meta_l"; sleep 4; tippe t e; sleep 4; mon "sendkey ret"; sleep 20
tippe f e t c h ret
sleep 10
shot terminal
mon "quit" || true
wait "$QPID" 2>/dev/null || true
echo "---- serielle Konsole ----"
cat "$DIR/serial.log"
grep -q "lucent-init: LucentOS Core startet" "$DIR/serial.log" || { echo "FEHLER: eigener Userspace nicht erreicht" >&2; exit 1; }
grep -q "lucent-net: eth0: 10.0.2.15/24" "$DIR/serial.log" || { echo "FEHLER: kein DHCP" >&2; exit 1; }
grep -q "lucent-shell: [0-9]*x[0-9]* @" "$DIR/serial.log" || { echo "FEHLER: kein Bild (lucent-shell)" >&2; exit 1; }
rm -f "$DISK"
echo "ARM64-Test: ok"
