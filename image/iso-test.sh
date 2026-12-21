#!/usr/bin/env bash
# ISO in QEMU prüfen:
#   1. als CD-Laufwerk starten (Live-System im Arbeitsspeicher) und auf eine leere Platte installieren
#   2. nur von der installierten Platte starten
#   3. die ISO wie mit dd auf einen USB-Stick geschrieben starten (Hybrid-GPT)
#
#   image/iso-test.sh out/lucentos-core.iso out/iso-test

set -euo pipefail
ISO="$1"
DIR="$2"
mkdir -p "$DIR"
ZIEL="$DIR/ziel.img"
STICK="$DIR/stick.img"
rm -f "$ZIEL"
truncate -s 6G "$ZIEL"

CODE=""
for c in /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_CODE.fd; do [ -f "$c" ] && { CODE="$c"; break; }; done
VARS_SRC="${CODE/CODE/VARS}"
[ -n "$CODE" ] && [ -f "$VARS_SRC" ] || { echo "OVMF (CODE/VARS) fehlt"; exit 1; }
cp "$VARS_SRC" "$DIR/vars.fd"

ACCEL="tcg"
[ -w /dev/kvm ] && ACCEL="kvm"
WAIT=33 # davon 5 s Startmenü
[ "$ACCEL" = "tcg" ] && WAIT=70

MON="$DIR/monitor.sock"
mon() { printf '%s\n' "$1" | socat - UNIX-CONNECT:"$MON" > /dev/null; }
shot() { mon "screendump $DIR/$1.ppm"; sleep 1; pnmtopng "$DIR/$1.ppm" > "$DIR/$1.png" && rm -f "$DIR/$1.ppm"; }
tippe() { for k in "$@"; do mon "sendkey $k"; sleep 0.25; done; }
fail() {
  echo "FEHLER: $1" >&2
  for f in "$DIR"/serial-*.log; do echo "---- $f ----"; grep -a "lucent-\|BdsDxe\|Kernel panic" "$f" | tail -40; done
  exit 1
}

start() { # $1 = Protokoll, dann QEMU-Laufwerksangaben
  local log="$1"; shift
  rm -f "$MON"
  qemu-system-x86_64 \
    -machine q35,accel="$ACCEL" -m 1536 -smp 2 \
    -drive if=pflash,format=raw,readonly=on,file="$CODE" \
    -drive if=pflash,format=raw,file="$DIR/vars.fd" \
    -vga std -device qemu-xhci -device usb-tablet -device usb-kbd \
    "$@" \
    -nic user,model=virtio-net-pci -display none \
    -serial file:"$log" -monitor unix:"$MON",server,nowait &
  QPID=$!
  for _ in $(seq 1 "$WAIT"); do
    sleep 1
    kill -0 "$QPID" 2>/dev/null || { cat "$log"; fail "QEMU ist beendet"; }
  done
}
stop() { mon "quit" || true; wait "$QPID" 2>/dev/null || true; }

echo "== 1. Von CD starten, auf die Platte installieren"
start "$DIR/serial-1.log" -cdrom "$ISO" -drive "file=$ZIEL,format=raw,if=virtio"
shot 1-cd-live
grep -aq "lucent-shell: " "$DIR/serial-1.log" || fail "Desktop startet nicht von CD"
mon "sendkey ret"; sleep 3; mon "sendkey ret"; sleep 2  # anmelden, dann Fenster „wurde aktualisiert“ schließen
mon "sendkey alt-r"; sleep 2; tippe t e; sleep 2; mon "sendkey ret"; sleep 6
# lucent-install liste; lucent-install auf vda --ja
tippe l u c e n t slash i n s t a l l spc l i s t e ret
sleep 2
tippe l u c e n t slash i n s t a l l spc a u f spc v d a spc slash slash j a ret
for _ in $(seq 1 180); do
  sleep 1
  grep -aq "lucent-install: \(fertig\|Fehler\)" "$DIR/serial-1.log" && break
done
sleep 1
shot 1-installiert
stop
grep -a "lucent-install" "$DIR/serial-1.log" || true
grep -aq "lucent-install: fertig" "$DIR/serial-1.log" || fail "Installation von CD nicht abgeschlossen"
mdir -i "$ZIEL@@1M" ::/EFI/LucentOS

echo "== 2. Nur die installierte Platte"
start "$DIR/serial-2.log" -drive "file=$ZIEL,format=raw,if=virtio"
shot 2-installiert
stop
grep -aq "Datenpartition laut Starteintrag gewählt" "$DIR/serial-2.log" || fail "installiertes System nicht über den Starteintrag gestartet"
grep -aq "lucent-shell: " "$DIR/serial-2.log" || fail "Desktop startet nach der Installation nicht"

echo "== 3. ISO als USB-Stick (dd)"
cp "$ISO" "$STICK"
cp "$VARS_SRC" "$DIR/vars.fd"
start "$DIR/serial-3.log" -drive "file=$STICK,format=raw,if=none,id=stick" -device usb-storage,drive=stick
shot 3-stick
stop
grep -aq "lucent-shell: " "$DIR/serial-3.log" || fail "ISO startet nicht als USB-Stick"

echo "ISO-Test: ok"
