#!/usr/bin/env bash
# Installer in QEMU prüfen: vom Image (wie vom USB-Stick) starten, im Terminal auf eine leere
# zweite Platte installieren, dann nur von der neuen Platte starten (eigener UEFI-Eintrag)
# und zuletzt mit beiden Platten (Datenpartition laut Starteintrag).
#
#   image/install-test.sh out/lucentos-core.img out/install

set -euo pipefail
IMG="$1"
DIR="$2"
mkdir -p "$DIR"
LIVE="$DIR/live.img"
ZIEL="$DIR/ziel.img"
cp "$IMG" "$LIVE"
truncate -s 2G "$LIVE"
rm -f "$ZIEL"
truncate -s 6G "$ZIEL"

CODE=""
for c in /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_CODE.fd; do [ -f "$c" ] && { CODE="$c"; break; }; done
VARS_SRC="${CODE/CODE/VARS}"
[ -n "$CODE" ] && [ -f "$VARS_SRC" ] || { echo "OVMF (CODE/VARS) fehlt"; ls /usr/share/OVMF; exit 1; }
cp "$VARS_SRC" "$DIR/vars.fd"

ACCEL="tcg"
[ -w /dev/kvm ] && ACCEL="kvm"
WAIT=25
[ "$ACCEL" = "tcg" ] && WAIT=70

MON="$DIR/monitor.sock"
mon() { printf '%s\n' "$1" | socat - UNIX-CONNECT:"$MON" > /dev/null; }
shot() { mon "screendump $DIR/$1.ppm"; sleep 1; pnmtopng "$DIR/$1.ppm" > "$DIR/$1.png" && rm -f "$DIR/$1.ppm"; }
tippe() { for k in "$@"; do mon "sendkey $k"; sleep 0.25; done; }

start() { # $1 = Protokoll, dann Platten
  local log="$1"; shift
  rm -f "$MON"
  local drives=()
  for d in "$@"; do drives+=(-drive "file=$d,format=raw,if=virtio"); done
  qemu-system-x86_64 \
    -machine q35,accel="$ACCEL" -m 1024 -smp 2 \
    -drive if=pflash,format=raw,readonly=on,file="$CODE" \
    -drive if=pflash,format=raw,file="$DIR/vars.fd" \
    "${drives[@]}" \
    -vga std -device qemu-xhci -device usb-tablet -device usb-kbd \
    -nic user,model=virtio-net-pci -display none \
    -serial file:"$log" -monitor unix:"$MON",server,nowait &
  QPID=$!
  for _ in $(seq 1 "$WAIT"); do
    sleep 1
    kill -0 "$QPID" 2>/dev/null || { echo "QEMU ist beendet"; cat "$log"; exit 1; }
  done
}
stop() { mon "quit" || true; wait "$QPID" 2>/dev/null || true; }
fail() { echo "FEHLER: $1" >&2; exit 1; }

echo "== 1. Live-System, Installation auf die zweite Platte"
start "$DIR/serial-1.log" "$LIVE" "$ZIEL"
shot 1-live
# Terminal öffnen (Super, „te“, Eingabe)
mon "sendkey meta_l"; sleep 2; tippe t e; sleep 2; mon "sendkey ret"; sleep 6
# lucent-install liste und lucent-install auf vdb --ja  (deutsche Belegung: „-“ liegt auf „slash“)
tippe l u c e n t slash i n s t a l l spc l i s t e ret
sleep 2
tippe l u c e n t slash i n s t a l l spc a u f spc v d b spc slash slash j a ret
for _ in $(seq 1 180); do
  sleep 1
  grep -q "lucent-install: \(fertig\|Fehler\)" "$DIR/serial-1.log" && break
done
sleep 1
shot 1-installiert
stop
grep "lucent-install" "$DIR/serial-1.log" || true
grep -q "lucent-install: fertig" "$DIR/serial-1.log" || { cat "$DIR/serial-1.log"; fail "Installation nicht abgeschlossen"; }
grep -q "lucent-install: Starteintrag Boot" "$DIR/serial-1.log" || fail "kein UEFI-Starteintrag"

echo "== Platte prüfen"
df -h / | tail -1
du -h --apparent-size "$ZIEL"; du -h "$ZIEL"
sfdisk -d "$ZIEL"
mdir -i "$ZIEL@@1M" ::/EFI/LucentOS
mdir -i "$ZIEL@@1M" ::/EFI/BOOT
START=$(sfdisk -d "$ZIEL" | awk -F'[=,]' '/ziel.img2/ {gsub(/ /,"",$2); print $2}')
dd if="$ZIEL" of="$DIR/daten.ext4" bs=1M iflag=skip_bytes skip=$(( START * 512 )) conv=sparse status=none
e2fsck -fn "$DIR/daten.ext4" || fail "Dateisystem der Datenpartition fehlerhaft"
dumpe2fs -h "$DIR/daten.ext4" 2>/dev/null | grep -E "Block count|Filesystem volume name"
BLOCKS=$(dumpe2fs -h "$DIR/daten.ext4" 2>/dev/null | awk '/^Block count/ {print $3}')
[ "$BLOCKS" -gt 1200000 ] || fail "Datenpartition nicht vergrößert ($BLOCKS Blöcke)"
debugfs -R "ls -l /system" "$DIR/daten.ext4" 2>/dev/null | head
rm -f "$DIR/daten.ext4"

echo "== 2. Nur die neue Platte"
start "$DIR/serial-2.log" "$ZIEL"
shot 2-installiert-start
stop
grep -q "lucent-init: LucentOS Core startet" "$DIR/serial-2.log" || { cat "$DIR/serial-2.log"; fail "installiertes System startet nicht"; }
grep -q "Datenpartition laut Starteintrag gewählt" "$DIR/serial-2.log" || fail "nicht über den eigenen Starteintrag gestartet"
grep -q "Datenpartition /dev/vda2 eingehängt (Start Nr. 1)" "$DIR/serial-2.log" || fail "Datenpartition fehlt"

echo "== 3. Beide Platten: das installierte System nimmt seine eigene Datenpartition"
start "$DIR/serial-3.log" "$LIVE" "$ZIEL"
stop
grep -q "Datenpartition /dev/vdb2 eingehängt (Start Nr. 2)" "$DIR/serial-3.log" || { grep lucent-init "$DIR/serial-3.log"; fail "falsche Datenpartition gewählt"; }
echo "Installer-Test: ok"
rm -f "$LIVE" "$ZIEL"
