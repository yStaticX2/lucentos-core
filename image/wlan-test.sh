#!/bin/bash
# WLAN-Test: zwei simulierte Funkkarten (mac80211_hwsim), hostapd als Zugangspunkt,
# lucent-net als Client. Läuft auf dem CI-Rechner (nicht in QEMU).
set -u
uname -r
modprobe mac80211_hwsim radios=2 && echo "hwsim geladen" || { echo "FEHLER: kein mac80211_hwsim"; exit 1; }
sleep 1
iw dev
hostapd -v 2>&1 | head -1
