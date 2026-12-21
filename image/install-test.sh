#!/usr/bin/env bash
# Installer in QEMU prüfen: vom Image (wie vom USB-Stick) starten, im Terminal auf eine leere
# zweite Platte installieren, dann nur von der neuen Platte starten (eigener UEFI-Eintrag)
# und zuletzt mit beiden Platten (Datenpartition laut Starteintrag).
#
#   image/install-test.sh out/lucentos-core.img out/install

set -euo pipefail
IMG="$1"
DIR="$2"
# Signiertes Update (lucentos-update.efi + .sig) aus dem Bau
UPDATE_DIR="${3:-$(dirname "$IMG")}"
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
WAIT=33 # davon 5 s Startmenü
[ "$ACCEL" = "tcg" ] && WAIT=70

MON="$DIR/monitor.sock"
mon() { printf '%s\n' "$1" | socat - UNIX-CONNECT:"$MON" > /dev/null; }
shot() { mon "screendump $DIR/$1.ppm"; sleep 1; pnmtopng "$DIR/$1.ppm" > "$DIR/$1.png" && rm -f "$DIR/$1.ppm"; }
tippe() { for k in "$@"; do mon "sendkey $k"; sleep 0.25; done; }
# Text tippen (deutsche Belegung: y/z vertauscht, „-“ auf slash, „/“ = Umschalt+7, „:“ = Umschalt+Punkt)
text() {
  local t="$1" i c k
  for (( i=0; i<${#t}; i++ )); do
    c="${t:i:1}"
    case "$c" in
      y) k=z ;; z) k=y ;; [a-x]) k="$c" ;; [0-9]) k="$c" ;;
      .) k=dot ;; :) k=shift-dot ;; /) k=shift-7 ;; -) k=slash ;; ' ') k=spc ;; _) k=shift-slash ;;
      *) echo "text: Zeichen $c fehlt"; exit 1 ;;
    esac
    mon "sendkey $k"; sleep 0.15
  done
  mon "sendkey ret"
}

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
fail() {
  echo "FEHLER: $1" >&2
  for f in "$DIR"/serial-*.log; do
    echo "---- $f (Auszug) ----"
    grep -a "lucent-\|Linux version\|Command line\|EFI stub\|BdsDxe\|reboot\|Neustart" "$f" | tail -60
  done
  exit 1
}

echo "== 1. Live-System, Installation auf die zweite Platte"
start "$DIR/serial-1.log" "$LIVE" "$ZIEL"
shot 1-live
# Terminal öffnen (Super, „te“, Eingabe)
mon "sendkey ret"; sleep 3; mon "sendkey ret"; sleep 2  # anmelden, dann Fenster „wurde aktualisiert“ schließen
mon "sendkey alt-r"; sleep 2; tippe t e; sleep 2; mon "sendkey ret"; sleep 6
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
grep -q "lucent-install: Startmenü eingerichtet" "$DIR/serial-1.log" || fail "Startmenü fehlt"
grep -q "lucent-install: Starteintrag Boot" "$DIR/serial-1.log" || fail "kein UEFI-Starteintrag"

echo "== Platte prüfen"
df -h / | tail -1
du -h --apparent-size "$ZIEL"; du -h "$ZIEL"
sfdisk -d "$ZIEL"
mdir -i "$ZIEL@@1M" ::/EFI/LucentOS
mdir -i "$ZIEL@@1M" ::/EFI/BOOT
mdir -i "$ZIEL@@1M" ::/EFI/LucentOS/grub
mtype -i "$ZIEL@@1M" ::/EFI/LucentOS/grub/grub.cfg
START=$(sfdisk -d "$ZIEL" | awk -F'[=,]' '/ziel.img2/ {gsub(/ /,"",$2); print $2}')
dd if="$ZIEL" of="$DIR/daten.ext4" bs=1M iflag=skip_bytes skip=$(( START * 512 )) conv=sparse status=none
e2fsck -fn "$DIR/daten.ext4" || fail "Dateisystem der Datenpartition fehlerhaft"
dumpe2fs -h "$DIR/daten.ext4" 2>/dev/null | grep -E "Block count|Filesystem volume name"
BLOCKS=$(dumpe2fs -h "$DIR/daten.ext4" 2>/dev/null | awk '/^Block count/ {print $3}')
[ "$BLOCKS" -gt 1200000 ] || fail "Datenpartition nicht vergrößert ($BLOCKS Blöcke)"
debugfs -R "ls -l /system" "$DIR/daten.ext4" 2>/dev/null | head
rm -f "$DIR/daten.ext4"

echo "== 2. Nur die neue Platte, dann Update (falsche Signatur, richtige Signatur, Neustart)"
# Update-Dateien über HTTP bereitstellen (QEMU erreicht den Rechner als 10.0.2.2)
WEB="$DIR/web"; mkdir -p "$WEB"
cp "$UPDATE_DIR/lucentos-update.efi" "$UPDATE_DIR/lucentos-update.efi.sig" "$WEB/"
head -c 2000000 /dev/urandom > "$WEB/kaputt.efi"; cp "$WEB/lucentos-update.efi.sig" "$WEB/kaputt.efi.sig"
python3 -m http.server 8002 --bind 127.0.0.1 --directory "$WEB" > "$DIR/http.log" 2>&1 &
HPID=$!
# Online-Update wie aus dem privaten GitHub-Repo: Nachbau der API mit Token-Pflicht
TOKEN="testtoken_abcdefghijklmnopqrstuvwxyz0123"
printf 'build=299912312359\nversion=Test-Update\n' > "$WEB/lucentos-update.txt"
python3 "$(dirname "$0")/fake-github.py" "$WEB" "$TOKEN" &
GPID=$!
# USB-Stick mit dem Lesezugang (GPT, eine FAT32-Partition)
STICK="$DIR/stick.img"
rm -f "$STICK" "$DIR/stick-part.img"
truncate -s 40M "$STICK"
printf 'label: gpt\nstart=2048, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7\n' | sfdisk -q "$STICK"
truncate -s 38M "$DIR/stick-part.img"
mkfs.vfat -n STICK "$DIR/stick-part.img" > /dev/null
printf '%s\n' "$TOKEN" > "$DIR/lucentos-zugang.txt"
mcopy -i "$DIR/stick-part.img" "$DIR/lucentos-zugang.txt" ::/lucentos-zugang.txt
dd if="$DIR/stick-part.img" of="$STICK" bs=1M seek=1 conv=notrunc status=none
start "$DIR/serial-2.log" "$ZIEL" "$STICK"
shot 2-installiert-start
grep -q "lucent-init: LucentOS Core startet" "$DIR/serial-2.log" || { cat "$DIR/serial-2.log"; fail "installiertes System startet nicht"; }
grep -q "Datenpartition laut Starteintrag gewählt" "$DIR/serial-2.log" || fail "nicht über den eigenen Starteintrag gestartet"
grep -q "Datenpartition /dev/vda2 eingehängt (Start Nr. 1)" "$DIR/serial-2.log" || fail "Datenpartition fehlt"
mon "sendkey ret"; sleep 3; mon "sendkey ret"; sleep 2  # anmelden, dann Fenster „wurde aktualisiert“ schließen
mon "sendkey alt-r"; sleep 2; tippe t e; sleep 2; mon "sendkey ret"; sleep 6
text "lucent-install aktualisieren http://10.0.2.2:8002/kaputt.efi"
sleep 15
warte_auf() { for _ in $(seq 1 "$2"); do sleep 1; [ "$(grep -ac "$1" "$DIR/serial-2.log")" -ge "${3:-1}" ] && return 0; done; return 1; }
text "lucent-install quelle http://10.0.2.2:8000/repos/x/y/releases/tags/test"
sleep 3
text "lucent-install pruefen"
warte_auf "Update-Prüfung: stand=fehler" 30 || fail "ohne Lesezugang kein Fehler bei der Prüfung"
text "lucent-install zugang --stick"
warte_auf "Lesezugang gespeichert" 30 || fail "Lesezugang nicht vom USB-Stick übernommen"
text "lucent-install pruefen"
warte_auf "Update-Prüfung: stand=neu" 30 || fail "neues Update online nicht erkannt"
text "lucent-install aktualisieren online"
for _ in $(seq 1 90); do sleep 1; grep -q "lucent-install: \(Update bereit\|Fehler: [^S]\)" "$DIR/serial-2.log" && break; done
shot 2-update-bereit
grep "lucent-install" "$DIR/serial-2.log" || true
grep -q "lucent-install: Fehler: Signatur passt nicht" "$DIR/serial-2.log" || fail "falsch signiertes Update wurde nicht abgelehnt"
grep -q "lucent-install: Update bereit" "$DIR/serial-2.log" || fail "Update nicht eingerichtet"
tippe r e b o o t ret
# Neustart ins Update, nach 40 s bestätigt lucent-init
for _ in $(seq 1 $(( WAIT * 2 + 120 ))); do sleep 1; grep -q "lucent-install: Update übernommen\|Desktop läuft nicht" "$DIR/serial-2.log" && break; done
shot 2-nach-update
stop
kill "$HPID" "$GPID" 2>/dev/null || true
echo "---- Nachbau GitHub ----"; cat "$WEB/fake-github.log"
grep -q "^dateien /dateien/lucentos-update.efi?signiert=1 auth=nein" "$WEB/fake-github.log" || fail "Update nicht über die Weiterleitung geladen"
grep -q "^dateien .*auth=ja" "$WEB/fake-github.log" && fail "Token wurde an den Dateiserver weitergegeben"
[ "$(grep -ac "lucent-init: LucentOS Core startet" "$DIR/serial-2.log")" -ge 2 ] || fail "kein Neustart nach „reboot“"
grep -q "Update wird erprobt\|Update läuft stabil\|starting Boot[0-9A-F]* \"LucentOS (Update)\"" "$DIR/serial-2.log" || fail "Update wurde nicht gestartet (BootNext)"
grep -q "lucent-install: Update übernommen" "$DIR/serial-2.log" || { grep lucent- "$DIR/serial-2.log"; fail "Update nicht übernommen"; }
mdir -i "$ZIEL@@1M" ::/EFI/LucentOS
mdir -i "$ZIEL@@1M" ::/EFI/LucentOS/lucent-alt.efi > /dev/null || fail "vorherige Fassung fehlt"
mdir -i "$ZIEL@@1M" ::/EFI/LucentOS/lucent-neu.efi > /dev/null 2>&1 && fail "lucent-neu.efi liegt noch da"

echo "== 3. Beide Platten: das installierte System nimmt seine eigene Datenpartition"
start "$DIR/serial-3.log" "$LIVE" "$ZIEL"
stop
grep -q "Update wird erprobt" "$DIR/serial-3.log" && fail "nach dem Übernehmen startet wieder das Update"
grep -q "Datenpartition /dev/vdb2 eingehängt" "$DIR/serial-3.log" || { grep lucent-init "$DIR/serial-3.log"; fail "falsche Datenpartition gewählt"; }
# Im System „reboot bios“: die Firmware öffnet ihre Einstellungen
start "$DIR/serial-4.log" "$ZIEL"
mon "sendkey ret"; sleep 3; mon "sendkey ret"; sleep 2
mon "sendkey alt-r"; sleep 2; tippe t e; sleep 2; mon "sendkey ret"; sleep 6
text "reboot bios"
sleep 15
shot 4-bios-aus-vitreos
stop
grep -q "Neustart ins BIOS" "$DIR/serial-4.log" || fail "„reboot bios“ hat nicht geklappt"
[ "$(grep -ac "lucent-init: LucentOS Core startet" "$DIR/serial-4.log")" = 1 ] || fail "nach „reboot bios“ startet VitreOS statt des BIOS"

echo "== 4. Startmenü: Countdown, Anhalten mit Pfeiltaste, Einträge, BIOS"
W="$WAIT"; WAIT=0
start "$DIR/serial-5.log" "$ZIEL"
# Bilder während des Countdowns (die Firmware braucht je nach Rechner 1–5 s)
for i in 1 2 3 4 5; do sleep 0.5; shot "5-menue-$i"; done
stop
start "$DIR/serial-6.log" "$ZIEL"
for _ in $(seq 24); do sleep 0.5; mon "sendkey down"; done
sleep 8 # länger als der Countdown: das Menü muss stehen bleiben
mon "sendkey home"; sleep 1
shot 6-menue-angehalten
grep -aq "lucent-init" "$DIR/serial-6.log" && fail "Startmenü hält nach einem Tastendruck nicht an"
mon "sendkey down"; sleep 1
shot 6-menue-vorherige
mon "sendkey ret"
for _ in $(seq 40); do sleep 1; grep -aq "lucent-shell: " "$DIR/serial-6.log" && break; done
grep -aq "lucent-shell: " "$DIR/serial-6.log" || fail "vorherige Version startet nicht aus dem Menü"
grep -aq "Datenpartition laut Starteintrag gewählt" "$DIR/serial-6.log" || fail "vorherige Version ohne Datenpartition"
stop
start "$DIR/serial-7.log" "$ZIEL"
for _ in $(seq 24); do sleep 0.5; mon "sendkey down"; done
mon "sendkey home"; sleep 0.5; mon "sendkey down"; sleep 0.5; mon "sendkey down"; sleep 0.5
mon "sendkey ret"; sleep 8
shot 7-menue-bios
stop
WAIT="$W"
echo "Installer-Test: ok"
rm -f "$LIVE" "$ZIEL"
