# lucent-box design / theme: Symbole und Designs für fremde Apps (Arch, AUR, Flatpak).
# Läuft als Benutzer im Container. Aufruf: sh -c "$DESIGN" design BEFEHL …
#   liste                      installierte Symbolthemen und GTK-Themen
#   hat ART ORDNER,…           0, wenn alle da sind (ART: symbole | gtk)
#   laden ART ADRESSE ORDNER,… herunterladen und nach ~/.local/share legen
#   weg ART ORDNER,…           vom Store geladene Ordner entfernen
#   vorschau ORDNER            Beispielsymbole nach ~/.cache/lucent/designs/ORDNER/1..8.png
#   anwenden SCHEMA GTK SYMBOLE   für GTK 3/4, libadwaita, Qt/KDE und Flatpak
#                              (- = nie gewählt, nichts anfassen; Adwaita = zurück auf Standard)
set -u
ICONS_U="$HOME/.local/share/icons"
THEMES_U="$HOME/.local/share/themes"
CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/lucent/designs"

fail() { echo "$*" >&2; exit 1; }
# Nur einfache Ordnernamen (kein Pfad, keine Leerzeichen)
ok_name() {
    case "$1" in '' | - | .* | -* | */* | *[[:space:]]* | *\\*) return 1 ;; esac
    [ ${#1} -le 120 ]
}
icon_theme() {
    for d in "$ICONS_U" "$HOME/.icons" /usr/share/icons; do
        [ -f "$d/$1/index.theme" ] && { echo "$d/$1"; return 0; }
    done
    return 1
}
gtk_ok() { [ -f "$1/gtk-3.0/gtk.css" ] || [ -f "$1/gtk-3.0/gtk.gresource" ]; }
gtk_theme() {
    for d in "$THEMES_U" "$HOME/.themes" /usr/share/themes; do
        gtk_ok "$d/$1" && { echo "$d/$1"; return 0; }
    done
    return 1
}
base_of() { case "$1" in symbole) echo "$ICONS_U" ;; gtk) echo "$THEMES_U" ;; *) fail "unbekannte Art $1" ;; esac; }

# Wert in einer INI-Datei setzen; leerer Wert entfernt die Zeile. Symlinks bleiben erhalten.
ini() {
    f=$1
    mkdir -p "${f%/*}"
    [ -e "$f" ] || : > "$f"
    # Leerzeilen zurückhalten: Die neue Zeile gehört vor den Abstand zum nächsten Abschnitt
    awk -v s="[$2]" -v k="$3" -v v="$4" '
        BEGIN { done = 0; ins = 0; gap = "" }
        /^[ \t]*$/ { gap = gap $0 "\n"; next }
        /^\[/ { if (ins && !done && v != "") { print k "=" v; done = 1 } ins = ($0 == s) }
        { printf "%s", gap; gap = ""; t = $0; sub(/[ \t]*=.*/, "", t) }
        ins && t == k && index($0, "=") { if (!done && v != "") print k "=" v; done = 1; next }
        { print }
        END { if (!done && v != "") { if (!ins) print s; print k "=" v } printf "%s", gap }' "$f" > "$f.neu" && cat "$f.neu" > "$f"
    rm -f "$f.neu"
}

liste() {
    # Gerade eingestellt, auch von Hand (ohne die Einstellungen)
    if command -v gsettings > /dev/null; then
        for k in gtk icon; do
            v=$(gsettings get org.gnome.desktop.interface $k-theme 2> /dev/null | tr -d "'")
            printf 'aktiv\t%s\t%s\n' "$k" "$v"
        done
    fi
    seen=" "
    for d in "$ICONS_U" "$HOME/.icons" /usr/share/icons; do
        for t in "$d"/*/; do
            t=${t%/}
            n=${t##*/}
            [ -f "$t/index.theme" ] || continue
            # Mauszeiger-Themen haben keine Symbolordner
            grep -q '^Directories=' "$t/index.theme" || continue
            case "$n" in hicolor | locolor | default | AdwaitaLegacy) continue ;; esac
            case "$seen" in *" $n "*) continue ;; esac
            seen="$seen$n "
            name=$(sed -n 's/^Name=//p' "$t/index.theme" | head -n 1)
            wo=system
            [ "$d" = /usr/share/icons ] || wo=eigen
            [ -f "$t/.vom-store" ] && wo=store
            printf 'symbole\t%s\t%s\t%s\n' "$n" "${name:-$n}" "$wo"
        done
    done
    seen=" "
    for d in "$THEMES_U" "$HOME/.themes" /usr/share/themes; do
        for t in "$d"/*/; do
            t=${t%/}
            n=${t##*/}
            gtk_ok "$t" || continue
            case "$seen" in *" $n "*) continue ;; esac
            seen="$seen$n "
            wo=system
            [ "$d" = /usr/share/themes ] || wo=eigen
            [ -f "$t/.vom-store" ] && wo=store
            printf 'gtk\t%s\t%s\t%s\n' "$n" "$n" "$wo"
        done
    done
}

hat() {
    old=$IFS
    IFS=,
    for d in $2; do
        IFS=$old
        if [ "$1" = symbole ]; then icon_theme "$d" > /dev/null || return 1; else gtk_theme "$d" > /dev/null || return 1; fi
    done
    return 0
}

laden() {
    kind=$1 url=$2 dirs=$3
    dest=$(base_of "$kind")
    case "$url" in https://*) ;; *) fail "nur https-Adressen" ;; esac
    mkdir -p "$dest" "$CACHE"
    tmp=$(mktemp -d "$CACHE/.laden.XXXXXX") || fail "kein Platz für den Download"
    trap 'rm -rf "$tmp"' EXIT
    echo "Lädt ${url##*/} …"
    curl -fsSL --retry 2 --connect-timeout 20 -o "$tmp/paket" "$url" || fail "Download fehlgeschlagen: $url"
    echo "Entpackt …"
    mkdir "$tmp/x"
    case "$url" in
        # bsdtar gehört zu pacman und ist immer da, unzip nicht
        *.zip) bsdtar -xf "$tmp/paket" -C "$tmp/x" ;;
        *) tar -xf "$tmp/paket" -C "$tmp/x" --no-same-owner ;;
    esac || fail "Paket lässt sich nicht entpacken"
    old=$IFS
    IFS=,
    for d in $dirs; do
        IFS=$old
        ok_name "$d" || fail "ungültiger Ordner $d"
        src=$(find "$tmp/x" -mindepth 1 -maxdepth 2 -type d -name "$d" | head -n 1)
        [ -n "$src" ] || fail "$d fehlt im Paket"
        echo "Richtet $d ein …"
        rm -rf "$dest/$d.alt"
        [ -e "$dest/$d" ] || [ -L "$dest/$d" ] && mv "$dest/$d" "$dest/$d.alt"
        mv "$src" "$dest/$d"
        rm -rf "$dest/$d.alt"
        : > "$dest/$d/.vom-store"
        rm -rf "$CACHE/$d"
        [ "$kind" = symbole ] && command -v gtk-update-icon-cache > /dev/null && gtk-update-icon-cache -q -f -t "$dest/$d" 2> /dev/null
    done
    links
    echo "Fertig"
}

weg() {
    dest=$(base_of "$1")
    old=$IFS
    IFS=,
    for d in $2; do
        IFS=$old
        ok_name "$d" || continue
        [ -f "$dest/$d/.vom-store" ] || continue
        rm -rf "${dest:?}/$d" "$CACHE/$d"
    done
    links
}

# Flatpak-Apps sehen ~/.local/share nicht als Datenordner, wohl aber ~/.icons und ~/.themes:
# dort auf die eigenen Themen zeigen. Verwaiste Verweise von früher entfernen.
links() {
    for pair in "$ICONS_U:$HOME/.icons" "$THEMES_U:$HOME/.themes"; do
        src=${pair%%:*} to=${pair#*:}
        [ -d "$src" ] || continue
        mkdir -p "$to"
        for l in "$to"/*; do
            [ -L "$l" ] && case "$(readlink "$l")" in "$src"/*) [ -e "$l" ] || rm -f "$l" ;; esac
        done
        for t in "$src"/*/; do
            t=${t%/}
            [ -e "$to/${t##*/}" ] || [ -L "$to/${t##*/}" ] || ln -s "$t" "$to/${t##*/}"
        done
    done
}

# Beispielsymbol suchen: erst im Thema, dann in dem, von dem es erbt
find_icon() {
    for t in $chain; do
        for n in "$@"; do
            f=$(find -L "$t" -maxdepth 3 \( -name "$n.svg" -o -name "$n.png" \) 2> /dev/null | awk '
                /symbolic/ { next }
                { s = 1 }
                /scalable|\/64|64x64|\/48|48x48|128|96/ { s = 3 }
                /\/(16|22|24)(x|\/|@)/ { s = 0 }
                { print s "\t" $0 }' | sort -rn | head -n 1 | cut -f 2)
            [ -n "$f" ] && { echo "$f"; return 0; }
        done
    done
    return 1
}

vorschau() {
    ok_name "$1" || fail "ungültiger Name"
    t=$(icon_theme "$1") || fail "Symbolthema $1 fehlt"
    out="$CACHE/$1"
    [ -f "$out/.fertig" ] && [ "$out/.fertig" -nt "$t/index.theme" ] && return 0
    chain=$t
    for i in $(sed -n 's/^Inherits=//p' "$t/index.theme" | head -n 1 | tr ',' ' '); do
        [ "$i" = hicolor ] && continue
        p=$(icon_theme "$i") && chain="$chain $p"
    done
    rm -rf "$out"
    mkdir -p "$out"
    k=0
    for set in "folder inode-directory folder-blue" "firefox web-browser" "utilities-terminal org.gnome.Terminal terminal" "steam" \
        "preferences-system systemsettings gnome-settings" "multimedia-audio-player audio-x-generic" "accessories-text-editor text-editor" "user-trash"; do
        k=$((k + 1))
        # shellcheck disable=SC2086
        f=$(find_icon $set) || continue
        case "$f" in
            *.svg) rsvg-convert -w 96 -h 96 -a "$f" -o "$out/$k.png" 2> /dev/null || rm -f "$out/$k.png" ;;
            *) cp "$f" "$out/$k.png" ;;
        esac
    done
    : > "$out/.fertig"
}

anwenden() {
    gtk=$2 icons=$3
    ok_name "$gtk" || gtk=-
    ok_name "$icons" || icons=-
    if [ "$1" = light ]; then s=prefer-light n=0; else s=prefer-dark n=1; fi
    # Portal: Browser, Electron, GTK 4, Qt 6 und alle Flatpak-Apps fragen hier
    gs() { command -v gsettings > /dev/null && gsettings set org.gnome.desktop.interface "$1" "$2" 2> /dev/null; }
    gs color-scheme $s
    ini "$HOME/.config/gtk-3.0/settings.ini" Settings gtk-application-prefer-dark-theme $n
    # Hier noch nie etwas gewählt: von Hand Eingestelltes bleibt, wie es ist
    [ "$gtk$icons" = -- ] && return 0
    ini "$HOME/.config/gtk-4.0/settings.ini" Settings gtk-application-prefer-dark-theme $n

    if [ "$gtk" != - ]; then
        gs gtk-theme "$gtk"
        # In den Dateien heißt Standard: kein Eintrag. „Adwaita-dark“ gibt es ohne Zusatzpaket
        # nicht, GTK 3 würde damit wieder hell.
        [ "$gtk" = Adwaita ] && gtk=""
        # Thema nur im Container-System: für Flatpak-Apps eine Kopie in den eigenen Ordner
        if [ -n "$gtk" ] && [ ! -d "$THEMES_U/$gtk" ] && [ ! -d "$HOME/.themes/$gtk" ] && [ -d "/usr/share/themes/$gtk" ]; then
            mkdir -p "$THEMES_U"
            cp -r "/usr/share/themes/$gtk" "$THEMES_U/$gtk"
        fi
        ini "$HOME/.config/gtk-3.0/settings.ini" Settings gtk-theme-name "$gtk"
        ini "$HOME/.config/gtk-4.0/settings.ini" Settings gtk-theme-name "$gtk"
        # libadwaita kennt keine Themen, lädt aber ~/.config/gtk-4.0/gtk.css: dorthin verweisen.
        # Eigene Dateien des Benutzers bleiben.
        c="$HOME/.config/gtk-4.0"
        for f in gtk.css gtk-dark.css assets; do
            [ -L "$c/$f" ] && case "$(readlink "$c/$f")" in "$THEMES_U"/*) rm -f "$c/$f" ;; esac
            [ -n "$gtk" ] && [ -f "$THEMES_U/$gtk/gtk-4.0/gtk.css" ] && [ -e "$THEMES_U/$gtk/gtk-4.0/$f" ] &&
                [ ! -e "$c/$f" ] && [ ! -L "$c/$f" ] && ln -s "$THEMES_U/$gtk/gtk-4.0/$f" "$c/$f"
        done
    fi
    if [ "$icons" != - ]; then
        gs icon-theme "$icons"
        [ "$icons" = Adwaita ] && icons=""
        ini "$HOME/.config/gtk-3.0/settings.ini" Settings gtk-icon-theme-name "$icons"
        ini "$HOME/.config/gtk-4.0/settings.ini" Settings gtk-icon-theme-name "$icons"
        ini "$HOME/.config/kdeglobals" Icons Theme "$icons"
    fi
    # Qt-Apps folgen GTK, solange etwas gewählt ist (Marke für lucent-box)
    mkdir -p "$HOME/.config/lucent"
    case "$gtk/$icons" in
        / | -/ | /-) rm -f "$HOME/.config/lucent/qt-gtk"; return 0 ;;
    esac
    : > "$HOME/.config/lucent/qt-gtk"
    links
    # Flatpak: Themen und Einstellungen lesen dürfen (einmal reicht)
    if command -v flatpak > /dev/null && [ ! -f "$HOME/.config/lucent/flatpak-designs" ]; then
        flatpak override --user --filesystem=~/.themes:ro --filesystem=~/.icons:ro --filesystem=xdg-data/themes:ro --filesystem=xdg-data/icons:ro \
            --filesystem=xdg-config/gtk-3.0:ro --filesystem=xdg-config/gtk-4.0:ro --filesystem=xdg-config/kdeglobals:ro 2> /dev/null &&
            : > "$HOME/.config/lucent/flatpak-designs"
    fi
    return 0
}

cmd=${1:-}
[ $# -gt 0 ] && shift
case "$cmd" in
    liste) liste ;;
    hat) hat "$1" "$2" ;;
    laden) laden "$1" "$2" "$3" ;;
    weg) weg "$1" "$2" ;;
    vorschau) vorschau "$1" ;;
    anwenden) anwenden "${1:-dark}" "${2:--}" "${3:--}" ;;
    # Alter Aufruf (lucent-box theme dark|light)
    dark | light) anwenden "$cmd" "${1:--}" "${2:--}" ;;
    *) fail "design: liste | hat | laden | weg | vorschau | anwenden" ;;
esac
