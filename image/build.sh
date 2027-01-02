#!/usr/bin/env bash
# LucentOS Core – bootfähiges Image bauen (auf Linux x86_64, z. B. in GitHub Actions).
#
#   image/build.sh            alles bauen → out/lucentos-core.img + out/BOOTX64.EFI
#
# Schritte:
#   1. Eigenes Userspace (Rust, statisch gegen musl)
#   2. Root-Dateisystem zusammenstellen (Programme, Schriften, Firmware, Zeitzone)
#   3. Linux-Kernel mit eigener Konfiguration; das Root-Dateisystem steckt als Initramfs darin
#   4. Datenträger-Image: GPT mit einer EFI-Partition, darin nur EFI/BOOT/BOOTX64.EFI
#
# ARM64 (Vorschau auf Apple-Silicon-Macs): LUCENT_ARCH=arm64, gebaut auf x86_64 mit
# gcc-aarch64-linux-gnu; ergibt out/lucentos-core-arm64.img mit EFI/BOOT/BOOTAA64.EFI.
#
# Benötigt: rustup (Ziel x86_64-unknown-linux-musl), gcc, make, flex, bison, bc, libelf-dev,
#           libssl-dev, curl, jq, git, dosfstools, mtools, fdisk (sfdisk), zstd, cpio, xorriso,
#           grub-common, grub-efi-amd64-bin (Startmenü)

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="${WORK:-$ROOT/work}"
OUT="${OUT:-$ROOT/out}"
JOBS="$(nproc)"
mkdir -p "$WORK" "$OUT"

log() { printf '\n==> %s\n' "$*"; }

# ---------------------------------------------------------------- 1. Userspace
log "Userspace bauen"
LARCH="${LUCENT_ARCH:-x86_64}"
if [ "$LARCH" = arm64 ]; then
  TARGET=aarch64-unknown-linux-musl
  export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=aarch64-linux-gnu-gcc
  KMAKE=(ARCH=arm64 CROSS_COMPILE=aarch64-linux-gnu-)
  KGCC=aarch64-linux-gnu-gcc
  KDEFCONFIG=defconfig
  KIMAGE=arch/arm64/boot/Image
  EFINAME=BOOTAA64.EFI
  IMGNAME=lucentos-core-arm64.img
else
  TARGET=x86_64-unknown-linux-musl
  KMAKE=()
  KGCC=gcc
  KDEFCONFIG=x86_64_defconfig
  KIMAGE=arch/x86/boot/bzImage
  EFINAME=BOOTX64.EFI
  IMGNAME=lucentos-core.img
fi
( cd "$ROOT/userspace" && cargo build --release --target "$TARGET" )
BIN="$ROOT/userspace/target/$TARGET/release"
# Hilfsprogramm für GPU-Puffer: läuft im Arch-Container mit dessen Grafiktreibern, also glibc
if [ "$LARCH" = x86_64 ]; then
  ( cd "$ROOT/userspace" && cargo build --release --target x86_64-unknown-linux-gnu -p lucent-gpu )
  bash "$ROOT/userspace/browser/bauen.sh" "$OUT/lucent-browser"
fi

# ---------------------------------------------------------------- 2. Root-Dateisystem
log "Root-Dateisystem zusammenstellen"
RFS="$WORK/rootfs"
rm -rf "$RFS"
mkdir -p "$RFS"/{bin,dev,proc,sys,run,tmp,root,home/lucent,lib/firmware,usr/share/fonts/lucent}
cp -a "$ROOT/image/rootfs/." "$RFS/"
# Testabbild: Dienstausgaben auf die serielle Konsole (siehe lucent-init)
[ "${LUCENT_DEBUG:-0}" = 1 ] && touch "$RFS/etc/lucent/debug"
for b in lucent-init lucent-shell; do
  install -m 0755 "$BIN/$b" "$RFS/bin/$b"
done
for b in lucent-term lucent-settings lucent-files lucent-apps lsh lucent-net lucent-fetch; do
  [ -f "$BIN/$b" ] && install -m 0755 "$BIN/$b" "$RFS/bin/$b" || true
done
[ "$LARCH" = x86_64 ] && install -m 0755 "$ROOT/userspace/target/x86_64-unknown-linux-gnu/release/lucent-gpu" "$RFS/bin/lucent-gpu"
[ "$LARCH" = x86_64 ] && install -m 0755 "$OUT/lucent-browser" "$RFS/bin/lucent-browser"
# lucent-box hängt den Arch-Container ein (setuid root, gibt die Rechte danach ab)
install -m 4755 "$BIN/lucent-box" "$RFS/bin/lucent-box"
# lucent-install schreibt auf ganze Datenträger (setuid root, prüft das Systempasswort)
install -m 4755 "$BIN/lucent-install" "$RFS/bin/lucent-install"
# Vorlage der Datenpartition für den Installer: leeres ext4 (64 MiB), wächst beim Einrichten
mkdir -p "$RFS/usr/share/lucent"
rm -f "$WORK/vorlage.ext4"
truncate -s 64M "$WORK/vorlage.ext4"
# meta_bg statt reservierter Gruppendeskriptoren: wächst online auf jede Plattengröße
mkfs.ext4 -q -F -L lucent-data -b 4096 -T default -m 1 -O ^resize_inode,meta_bg "$WORK/vorlage.ext4"
zstd -q -19 -f "$WORK/vorlage.ext4" -o "$RFS/usr/share/lucent/data.ext4.zst"
ls -l "$RFS/usr/share/lucent/data.ext4.zst"
# Startmenü (GRUB, GPLv3, aus dem Paket grub-efi-amd64-bin von Ubuntu): liegt im System bereit,
# lucent-install richtet es auf der Platte ein. Der USB-Stick und die ISO starten ohne Menü.
if [ "$LARCH" = x86_64 ]; then
  log "Startmenü bauen"
  GRUB="$RFS/usr/share/lucent/grub"
  mkdir -p "$GRUB"
  cp -r "$ROOT/image/grub/." "$GRUB/"
  rm -f "$GRUB/packen.py"
  grub-mkimage -O x86_64-efi -o "$GRUB/grubx64.efi" -p /EFI/LucentOS/grub \
    part_gpt part_msdos fat normal configfile chain gfxterm gfxterm_background gfxmenu png \
    all_video efi_gop efi_uga test search search_fs_file echo halt reboot efifwsetup font sleep true minicmd
  dpkg-query -W -f='GRUB ${Version}, Quelltext: https://packages.ubuntu.com/source/noble/grub2\n' grub-efi-amd64-bin > "$GRUB/LIESMICH.txt"
fi
# Update-Schlüssel (öffentlich, ECDSA P-256, Hex): nur so signierte Updates werden angenommen
if [ -n "${LUCENT_UPDATE_PUBKEY:-}" ]; then
  mkdir -p "$RFS/etc/lucent"
  printf '%s\n' "$LUCENT_UPDATE_PUBKEY" > "$RFS/etc/lucent/update-key"
fi
# Fassung (Datum und Commit) für „Über LucentOS“
# BUILD_ID (JJJJMMTThhmm, UTC) wächst mit jedem Bau – daran erkennt das System neue Updates.
BUILD_ID="${LUCENT_BUILD_ID:-$(date -u +%Y%m%d%H%M)}"
# Nummer aus der Datei VERSION: vor jedem Update erhöhen (Neues 0.2 → 0.3, nur Fehler 0.2 → 0.2.1)
NUM="$(tr -d '[:space:]' < "$ROOT/VERSION")"
[[ "$NUM" =~ ^[0-9]+\.[0-9]+(\.[0-9]+)?$ ]] || { echo "FEHLER: VERSION ist ungültig: „$NUM“"; exit 1; }
# Solange das System in Erprobung ist, steht „Beta“ vor der Nummer: „Beta v0.5“
VER="Beta v$NUM ($(date -u +%Y-%m-%d), $(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || echo lokal))"
grep -v '^VERSION=\|^BUILD_ID=' "$RFS/etc/os-release" > "$WORK/os-release" || true
echo "VERSION=\"$VER\"" >> "$WORK/os-release"
echo "BUILD_ID=$BUILD_ID" >> "$WORK/os-release"
printf 'build=%s\nversion=%s\n' "$BUILD_ID" "$VER" > "$OUT/build-info"
# Woher Online-Updates kommen (GitHub-Vorabversion; privat → Lesezugang nötig)
mkdir -p "$RFS/etc/lucent"
echo "${LUCENT_UPDATE_SOURCE:-https://api.github.com/repos/yStaticX2/lucentos-core/releases/tags/test}" > "$RFS/etc/lucent/update-source"
cp "$WORK/os-release" "$RFS/etc/os-release"
# Neuigkeiten für das Fenster nach einem Update: oberster Abschnitt aus NEUIGKEITEN.md
mkdir -p "$RFS/usr/share/lucent"
awk '/^## /{n++} n==1' "$ROOT/NEUIGKEITEN.md" > "$RFS/usr/share/lucent/neuigkeiten.txt"
# Wurzelzertifikate für HTTPS (Mozilla-Liste, wie sie Debian/Ubuntu ausliefert)
mkdir -p "$RFS/etc/ssl"
cp /etc/ssl/certs/ca-certificates.crt "$RFS/etc/ssl/certs.pem"

# Schriften (SIL Open Font License): Inter und JetBrains Mono
FONTS="$WORK/fonts"
if [ ! -f "$FONTS/Inter-Regular.ttf" ]; then
  mkdir -p "$FONTS/dl"
  curl -fsSL -o "$FONTS/dl/inter.zip" https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip
  curl -fsSL -o "$FONTS/dl/jbm.zip" https://github.com/JetBrains/JetBrainsMono/releases/download/v2.304/JetBrainsMono-2.304.zip
  unzip -qo "$FONTS/dl/inter.zip" -d "$FONTS/dl/inter"
  unzip -qo "$FONTS/dl/jbm.zip" -d "$FONTS/dl/jbm"
  find "$FONTS/dl/inter" -name 'Inter-Regular.ttf' -path '*ttf*' | head -1 | xargs -I{} cp {} "$FONTS/Inter-Regular.ttf"
  find "$FONTS/dl/inter" -name 'Inter-SemiBold.ttf' -path '*ttf*' | head -1 | xargs -I{} cp {} "$FONTS/Inter-SemiBold.ttf"
  find "$FONTS/dl/jbm" -name 'JetBrainsMono-Regular.ttf' | head -1 | xargs -I{} cp {} "$FONTS/JetBrainsMono-Regular.ttf"
fi
cp "$FONTS"/*.ttf "$RFS/usr/share/fonts/lucent/"
if [ "$LARCH" = x86_64 ]; then
  for g in 16 22; do
    grub-mkfont -s "$g" -n VitreOS -r 0x20-0x17f,0x2013-0x2026 -o "$RFS/usr/share/lucent/grub/schrift$g.pf2" "$FONTS/Inter-Regular.ttf"
  done
  du -sh "$RFS/usr/share/lucent/grub"
fi

# Zeitzone
cp /usr/share/zoneinfo/Europe/Berlin "$RFS/etc/localtime"

# Grafik-Firmware nur für die Zielhardware (spart RAM, das Initramfs liegt im Speicher):
# RDNA4 (RX 9070 XT) und die iGPU der Ryzen-9000-Prozessoren.
FW="$WORK/linux-firmware"
if [ "$LARCH" = x86_64 ]; then
if [ ! -d "$FW/amdgpu" ]; then
  git clone -q --depth 1 --filter=blob:none --sparse \
    https://git.kernel.org/pub/scm/linux/kernel/git/firmware/linux-firmware.git "$FW"
fi
# Nur die benötigten Ordner/Dateien holen (Grafik und WLAN)
( cd "$FW" && git sparse-checkout set --no-cone '/amdgpu/' '/iwlwifi-*' '/intel/iwlwifi/' '/mediatek/WIFI_*MT79*' '/mediatek/mt7925/' '/rtw89/rtw8852b*' '/rtw89/rtw8852c*' '/rtw89/rtw8922a*' '/intel/ibt-*' '/ibt-*' '/mediatek/BT_RAM_CODE_MT79*' '/mediatek/mt7925/BT_RAM_CODE_MT7925*' '/rtl_bt/rtl8852*' '/rtl_bt/rtl8922*' '/rtl_bt/rtl8761*' '/WHENCE' )
mkdir -p "$RFS/lib/firmware/amdgpu"
for pat in 'gc_12_0_*' 'psp_14_0_2*' 'psp_14_0_3*' 'smu_14_0_2*' 'smu_14_0_3*' 'dcn_4_0_1*' 'sdma_7_0_*' 'vcn_5_0_0*' \
           'gc_10_3_6*' 'psp_13_0_5*' 'dcn_3_1_5*' 'sdma_5_2_6*' 'vcn_3_1_2*'; do
  for f in "$FW"/amdgpu/$pat; do
    [ -e "$f" ] && cp -L "$f" "$RFS/lib/firmware/amdgpu/"
  done
done
# WLAN-Firmware: Intel AX200/AX210/BE200 (je die zwei neuesten Fassungen), MediaTek
# MT7921/MT7922/MT7925, Realtek RTL8852BE/CE und RTL8922AE
for p in iwlwifi-cc-a0 iwlwifi-ty-a0-gf-a0 iwlwifi-gl-c0-fm-c0; do
  find "$FW" -name "$p-*.ucode" -not -path '*/.git/*' | sort -V | tail -2 | while read -r f; do cp -L "$f" "$RFS/lib/firmware/"; done
  find "$FW" -name "$p.pnvm" -not -path '*/.git/*' | while read -r f; do cp -L "$f" "$RFS/lib/firmware/"; done
done
mkdir -p "$RFS/lib/firmware/mediatek/mt7925" "$RFS/lib/firmware/rtw89"
for f in "$FW"/mediatek/WIFI_MT7961_patch_mcu_1_2_hdr.bin "$FW"/mediatek/WIFI_RAM_CODE_MT7961_1.bin \
         "$FW"/mediatek/WIFI_MT7922_patch_mcu_1_1_hdr.bin "$FW"/mediatek/WIFI_RAM_CODE_MT7922_1.bin; do
  [ -e "$f" ] && cp -L "$f" "$RFS/lib/firmware/mediatek/"
done
for f in "$FW"/mediatek/mt7925/WIFI_MT7925_PATCH_MCU_1_1_hdr.bin "$FW"/mediatek/mt7925/WIFI_RAM_CODE_MT7925_1_1.bin; do
  [ -e "$f" ] && cp -L "$f" "$RFS/lib/firmware/mediatek/mt7925/"
done
for f in "$FW"/rtw89/rtw8852b_fw*.bin "$FW"/rtw89/rtw8852c_fw*.bin "$FW"/rtw89/rtw8922a_fw*.bin; do
  [ -e "$f" ] && cp -L "$f" "$RFS/lib/firmware/rtw89/"
done
# Bluetooth-Firmware zu denselben Funkchips: Intel (AX200 = ibt-20-*, AX210 = ibt-0041-0041,
# BE200 = ibt-0291-0291), MediaTek, Realtek (auch USB-Sticks mit RTL8761)
mkdir -p "$RFS/lib/firmware/intel" "$RFS/lib/firmware/rtl_bt" "$RFS/lib/firmware/mediatek/mt7925"
find "$FW" -not -path '*/.git/*' \( -name 'ibt-20-*' -o -name 'ibt-0041-0041*' -o -name 'ibt-0291-0291*' -o -name 'ibt-0040-*' \) | while read -r f; do
  case "$f" in */intel/*) cp -L "$f" "$RFS/lib/firmware/intel/" ;; *) cp -L "$f" "$RFS/lib/firmware/" ;; esac
done
for f in "$FW"/mediatek/BT_RAM_CODE_MT7961_1_2_hdr.bin "$FW"/mediatek/BT_RAM_CODE_MT7922_1_1_hdr.bin; do
  [ -e "$f" ] && cp -L "$f" "$RFS/lib/firmware/mediatek/"
done
for f in "$FW"/mediatek/mt7925/BT_RAM_CODE_MT7925_1_1_hdr.bin; do
  [ -e "$f" ] && cp -L "$f" "$RFS/lib/firmware/mediatek/mt7925/"
done
for f in "$FW"/rtl_bt/rtl8852b* "$FW"/rtl_bt/rtl8852c* "$FW"/rtl_bt/rtl8922a* "$FW"/rtl_bt/rtl8761b*; do
  [ -e "$f" ] && cp -L "$f" "$RFS/lib/firmware/rtl_bt/"
done
# Funkregeln je Land (cfg80211 liest regulatory.db und prüft sie mit regulatory.db.p7s).
# Debian/Ubuntu legen auch eine eigene, mit ihrem Schlüssel signierte Fassung bei; der Kernel kennt
# nur den Schlüssel der Originalfassung („-upstream“). Beide Dateien müssen zusammenpassen.
for f in regulatory.db regulatory.db.p7s; do
  src="/lib/firmware/$f-upstream"; [ -e "$src" ] || src="/lib/firmware/$f"
  cp -L "$src" "$RFS/lib/firmware/$f" || { echo "FEHLT: $f (Paket wireless-regdb)"; exit 1; }
done
ls "$RFS/lib/firmware" "$RFS/lib/firmware/mediatek" "$RFS/lib/firmware/rtw89" | tr '\n' ' '; echo
du -sh "$RFS/lib/firmware" || true
fi # x86_64

# Initramfs-Liste (gen_init_cpio): so entstehen Gerätedateien und Besitzer ohne root-Rechte.
LIST="$WORK/initramfs.list"
{
  echo "dir /dev 0755 0 0"
  echo "nod /dev/console 0600 0 0 c 5 1"
  echo "nod /dev/null 0666 0 0 c 1 3"
  echo "slink /init /bin/lucent-init 0777 0 0"
  ( cd "$RFS" && find . -mindepth 1 | sort ) | while read -r p; do
    p="${p#.}"
    [ "$p" = "/dev" ] && continue
    src="$RFS$p"
    uid=0; gid=0
    case "$p" in /home/lucent*) uid=1000; gid=1000 ;; esac
    if [ -L "$src" ]; then
      echo "slink $p $(readlink "$src") 0777 $uid $gid"
    elif [ -d "$src" ]; then
      mode=0755; case "$p" in /tmp) mode=1777 ;; /root) mode=0700 ;; esac
      echo "dir $p $mode $uid $gid"
    else
      mode=0644; [ -x "$src" ] && mode=0755
      [ -u "$src" ] && mode=4755
      echo "file $p $src $mode $uid $gid"
    fi
  done
} > "$LIST"

# ---------------------------------------------------------------- 3. Kernel
log "Linux-Kernel holen"
KVER="${KVER:-$(curl -fsSL https://www.kernel.org/releases.json | jq -r '.latest_stable.version')}"
KSRC="$WORK/linux-$KVER"
if [ ! -d "$KSRC" ]; then
  MAJOR="${KVER%%.*}"
  curl -fsSL "https://cdn.kernel.org/pub/linux/kernel/v${MAJOR}.x/linux-$KVER.tar.xz" | tar -xJ -C "$WORK"
fi
echo "Kernel $KVER"

log "Kernel konfigurieren"
cd "$KSRC"
# ccache: Bereits übersetzte Kernel-Teile werden zwischen CI-Läufen wiederverwendet.
# Feste Bau-Angaben, damit sich die Dateien nicht bei jedem Lauf unterscheiden.
KCC="$KGCC"
command -v ccache > /dev/null && KCC="ccache $KGCC"
export KBUILD_BUILD_USER=lucent KBUILD_BUILD_HOST=lucentos
export KBUILD_BUILD_TIMESTAMP="$(date -u +%Y-%m-%d)"
make -s "${KMAKE[@]}" CC="$KCC" "$KDEFCONFIG"
{
  cat "$ROOT/kernel/lucent.config"
  [ "$LARCH" = arm64 ] && cat "$ROOT/kernel/lucent-arm64.config"
  echo "CONFIG_INITRAMFS_SOURCE=\"$LIST\""
  echo "CONFIG_INITRAMFS_ROOT_UID=0"
  echo "CONFIG_INITRAMFS_ROOT_GID=0"
} > "$WORK/lucent-full.config"
env "${KMAKE[@]}" ./scripts/kconfig/merge_config.sh -m .config "$WORK/lucent-full.config" > /dev/null
make -s "${KMAKE[@]}" CC="$KCC" olddefconfig
# Prüfen, ob wichtige Optionen wirklich gesetzt sind (Abhängigkeiten können sie verwerfen).
REQ="CONFIG_ZRAM CONFIG_ZRAM_BACKEND_LZ4 CONFIG_FUSE_FS CONFIG_CFG80211 CONFIG_USER_NS CONFIG_SECURITY_LANDLOCK CONFIG_EFI_STUB CONFIG_DRM_VIRTIO_GPU CONFIG_INPUT_EVDEV CONFIG_USB_HID CONFIG_BLK_DEV_NVME CONFIG_EXT4_FS CONFIG_VFAT_FS CONFIG_EXFAT_FS CONFIG_NTFS3_FS"
if [ "$LARCH" = arm64 ]; then
  REQ="$REQ CONFIG_SERIAL_AMBA_PL011_CONSOLE CONFIG_VIRTIO_INPUT CONFIG_VIRTIO_BLK CONFIG_VIRTIO_NET"
else
  REQ="$REQ CONFIG_SUSPEND CONFIG_ACPI_SLEEP CONFIG_BT_HCIBTUSB CONFIG_BT_HIDP CONFIG_UHID CONFIG_HIDRAW CONFIG_JOYSTICK_XPAD CONFIG_HID_PLAYSTATION CONFIG_HID_NINTENDO CONFIG_HID_MICROSOFT CONFIG_NTSYNC CONFIG_MAC80211 CONFIG_IWLWIFI CONFIG_MT7921E CONFIG_DRM_AMDGPU CONFIG_DRM_AMDGPU_USERPTR CONFIG_HMM_MIRROR CONFIG_TRANSPARENT_HUGEPAGE CONFIG_DRM_BOCHS"
fi
for opt in $REQ; do
  grep -q "^$opt=y" .config || { echo "FEHLT: $opt"; exit 1; }
done
# Die Funkregeln müssen sich mit einem im Kernel eingebauten Schlüssel prüfen lassen, sonst bleibt
# das WLAN-Land auf „00“ (Weltregeln, 5 GHz oft unsichtbar).
if [ -e "$RFS/lib/firmware/regulatory.db.p7s" ] && grep -q '^CONFIG_CFG80211_REQUIRE_SIGNED_REGDB=y' .config; then
  grep -q '^CONFIG_CFG80211_USE_KERNEL_REGDB_KEYS=y' .config || { echo "FEHLT: Schlüssel für Funkregeln"; exit 1; }
  ok=""
  for h in net/wireless/certs/*.hex; do
    python3 -c 'import re,sys; sys.stdout.buffer.write(bytes(int(x,16) for x in re.findall(r"0x([0-9a-fA-F]{2})", open(sys.argv[1]).read())))' "$h" > "$WORK/regdb-key.der"
    openssl x509 -inform DER -in "$WORK/regdb-key.der" -out "$WORK/regdb-key.pem" 2>/dev/null || continue
    openssl smime -verify -binary -inform DER -in "$RFS/lib/firmware/regulatory.db.p7s" -content "$RFS/lib/firmware/regulatory.db" \
      -certfile "$WORK/regdb-key.pem" -nointern -noverify -out /dev/null 2>/dev/null && ok="$h"
  done
  [ -n "$ok" ] || { echo "FEHLER: regulatory.db.p7s passt zu keinem Schlüssel im Kernel"; exit 1; }
  echo "Funkregeln geprüft mit $(basename "$ok")"
fi
grep -q '^CONFIG_FRAMEBUFFER_CONSOLE=y' .config && echo "WARNUNG: fbcon ist trotzdem an (von einer anderen Option gewählt)"
cp .config "$OUT/kernel.config"

log "Kernel bauen ($JOBS Kerne)"
command -v ccache > /dev/null && ccache -z > /dev/null
make -s -j"$JOBS" "${KMAKE[@]}" CC="$KCC" "$(basename "$KIMAGE")"
command -v ccache > /dev/null && ccache -s | grep -Ei "hits|misses|cache size" || true
cp "$KIMAGE" "$OUT/$EFINAME"
ls -lh "$OUT/$EFINAME"

# ---------------------------------------------------------------- 4. Image
log "Datenträger-Image erstellen"
IMG="$OUT/$IMGNAME"
# Platz für vier Kernel (Start, Standard, Update, vorherige Fassung)
EFI_SIZE_MB=$(( $(stat -c %s "$OUT/$EFINAME") * 4 / 1048576 + 16 ))
ESP="$WORK/esp.img"
rm -f "$ESP" "$IMG"
truncate -s "${EFI_SIZE_MB}M" "$ESP"
# FAT-Typ selbst wählen lassen: FAT32 braucht mindestens 65525 Cluster, sonst lehnt UEFI es ab.
mkfs.vfat -n LUCENTOS "$ESP" > /dev/null
mmd -i "$ESP" ::/EFI ::/EFI/BOOT
mcopy -i "$ESP" "$OUT/$EFINAME" "::/EFI/BOOT/$EFINAME"
# Datenpartition (ext4) für Benutzerdaten, Einstellungen und Passwort. Sie ist im Image
# klein; lucent-init vergrößert sie beim ersten Start auf den ganzen freien Platz.
DATA_SIZE_MB=64
DATA="$WORK/data.img"
rm -f "$DATA"
truncate -s "${DATA_SIZE_MB}M" "$DATA"
mkfs.ext4 -q -F -L lucent-data -b 4096 -T default -m 1 "$DATA"

# GPT: 1 MiB Vorlauf, EFI-Systempartition, Datenpartition, 1 MiB für die Sicherungstabelle.
truncate -s $(( EFI_SIZE_MB + DATA_SIZE_MB + 2 ))M "$IMG"
printf 'label: gpt\nstart=2048, size=%d, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="LucentOS"\nstart=%d, size=%d, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="lucent-data"\n' \
  $(( EFI_SIZE_MB * 2048 )) $(( (EFI_SIZE_MB + 1) * 2048 )) $(( DATA_SIZE_MB * 2048 )) | sfdisk -q "$IMG"
dd if="$ESP" of="$IMG" bs=1M seek=1 conv=notrunc status=none
dd if="$DATA" of="$IMG" bs=1M seek=$(( EFI_SIZE_MB + 1 )) conv=notrunc status=none
ls -lh "$IMG"

# ISO (UEFI, hybrid: als CD/DVD, in VirtualBox/VMware oder mit Rufus/Ventoy/dd auf USB).
# Die EFI-Partition hängt als eigene GPT-Partition an; der Kernel liegt zusätzlich im
# ISO9660-Baum, damit lucent-install ihn beim Installieren findet. Ohne Datenpartition
# läuft das Live-System im Arbeitsspeicher.
if command -v xorriso > /dev/null; then
  ISO="$OUT/${IMGNAME%.img}.iso"
  ISOESP="$WORK/iso-esp.img"
  rm -rf "$WORK/iso" "$ISO" "$ISOESP"
  mkdir -p "$WORK/iso/EFI/BOOT"
  cp "$OUT/$EFINAME" "$WORK/iso/EFI/BOOT/$EFINAME"
  truncate -s $(( $(stat -c %s "$OUT/$EFINAME") / 1048576 + 4 ))M "$ISOESP"
  mkfs.vfat -n LUCENTOS "$ISOESP" > /dev/null
  mmd -i "$ISOESP" ::/EFI ::/EFI/BOOT
  mcopy -i "$ISOESP" "$OUT/$EFINAME" "::/EFI/BOOT/$EFINAME"
  xorriso -as mkisofs -quiet -iso-level 3 -full-iso9660-filenames -joliet -rational-rock \
    -volid LUCENTOS \
    -partition_offset 16 --mbr-force-bootable \
    -append_partition 2 C12A7328-F81F-11D2-BA4B-00A0C93EC93B "$ISOESP" -appended_part_as_gpt \
    -e --interval:appended_partition_2:all:: -no-emul-boot \
    -o "$ISO" "$WORK/iso"
  ls -lh "$ISO"
else
  echo "xorriso fehlt – keine ISO"
fi
log "Fertig: $IMG"
