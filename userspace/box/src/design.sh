# lucent-box design / theme: Symbole und Designs für fremde Apps (Arch, AUR, Flatpak).
# Läuft als Benutzer im Container. Aufruf: sh -c "$DESIGN" design BEFEHL …
#   liste                      installierte Symbolthemen und GTK-Themen
#   hat ART ORDNER,…           0, wenn alle da sind (ART: symbole | gtk)
#   laden ART ADRESSE ORDNER,… herunterladen und nach ~/.local/share legen
#   weg ART ORDNER,…           vom Store geladene Ordner entfernen
#   importieren PFAD           eigenes Paket (Archiv oder Ordner) übernehmen: Symbolthema, GTK-Thema
#                              oder einfach ein Ordner voller Bilder (steam.png, folder.svg …)
#   weglegen ART ORDNER        eigenes Paket in den Papierkorb
#   melden                     eigene Programme zeichnen neu (Symbole sind fertig)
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
            [ -f "$t/.importiert" ] && wo=import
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
            [ -f "$t/.importiert" ] && wo=import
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

# Eigener Ordner in $tmp, verschwindet am Ende von selbst
arbeitsordner() {
    mkdir -p "$CACHE"
    tmp=$(mktemp -d "$CACHE/.laden.XXXXXX") || fail "kein Platz für den Download"
    trap 'rm -rf "$tmp"' EXIT
}

laden() {
    kind=$1 url=$2 dirs=$3
    dest=$(base_of "$kind")
    case "$url" in https://*) ;; *) fail "nur https-Adressen" ;; esac
    mkdir -p "$dest" "$CACHE"
    arbeitsordner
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

# Ordnername aus einem Dateinamen: Leerzeichen und Schrägstriche werden zu Bindestrichen
plain() { printf '%s' "$1" | tr -s ' \t/\\' '-' | sed 's/^[-.]*//; s/-*$//' | cut -c 1-80; }

# Ordner in den Papierkorb legen; „Dateien“ kann ihn dort wiederherstellen
papierkorb() {
    t="$HOME/.local/share/Trash"
    mkdir -p "$t/files" "$t/info"
    b="${1##*/}-$(date +%Y%m%d-%H%M%S)-$$"
    printf '[Trash Info]\nPath=%s\nDeletionDate=%s\n' "$1" "$(date +%Y-%m-%dT%H:%M:%S)" > "$t/info/$b.trashinfo"
    mv "$1" "$t/files/$b"
}

# Fertigen Themenordner übernehmen: $1 = Art, $2 = Quelle, $3 = Name
nimm() {
    dest=$(base_of "$1")
    n=$(plain "$3")
    ok_name "$n" || fail "Der Name „$3“ geht nicht"
    mkdir -p "$dest"
    # Erst vollständig kopieren, dann tauschen: Bricht es ab, bleibt das alte Paket heil
    cp -r --no-preserve=ownership "$2" "$tmp/bereit" || fail "Kopieren fehlgeschlagen – genug Platz frei?"
    if [ -e "$dest/$n" ] || [ -L "$dest/$n" ]; then papierkorb "$dest/$n"; fi
    mv "$tmp/bereit" "$dest/$n"
    : > "$dest/$n/.importiert"
    touch "$dest/$n/index.theme"
    [ "$1" = symbole ] && command -v gtk-update-icon-cache > /dev/null && gtk-update-icon-cache -q -f -t "$dest/$n" 2> /dev/null
    printf '%s\t%s\n' "$1" "$n"
}

# Lose Bilder zu einem Symbolthema machen. Der Dateiname entscheidet: steam.png, folder.svg …
lose() {
    out="$tmp/lose"
    for p in apps places mimetypes devices status actions; do mkdir -p "$out/scalable/$p"; done
    find "$1" -type f \( -name '*.svg' -o -name '*.png' \) ! -path '*/.*' > "$tmp/liste"
    k=0
    while IFS= read -r f; do
        b=${f##*/}
        # Klein geschrieben, damit „Steam.png“ und „steam.png“ beide gefunden werden
        low=$(printf '%s' "$b" | tr '[:upper:] ' '[:lower:]-')
        case "$low" in
            folder* | user-* | inode-directory.* | network-server.*) d=places ;;
            text-* | image-* | audio-x* | audio-mpeg* | video-x* | video-mp4* | application-* | package-* | x-office-* | unknown.*) d=mimetypes ;;
            drive-* | media-optical* | media-removable* | computer.* | printer*) d=devices ;;
            audio-volume* | network-wireless* | battery* | bluetooth*) d=status ;;
            edit-* | go-* | list-* | window-* | document-* | view-* | media-*) d=actions ;;
            *) d=apps ;;
        esac
        cp "$f" "$out/scalable/$d/$b"
        [ -e "$out/scalable/$d/$low" ] || cp "$f" "$out/scalable/$d/$low"
        k=$((k + 1))
    done < "$tmp/liste"
    [ "$k" -gt 0 ] || fail "Darin sind weder ein Symbolthema noch ein GTK-Thema noch Bilder (PNG oder SVG)"
    {
        printf '[Icon Theme]\nName=%s\nComment=Eigenes Paket\nInherits=Adwaita,hicolor\nDirectories=' "$2"
        printf 'scalable/apps,scalable/places,scalable/mimetypes,scalable/devices,scalable/status,scalable/actions\n'
        for p in apps:Applications places:Places mimetypes:MimeTypes devices:Devices status:Status actions:Actions; do
            printf '\n[scalable/%s]\nSize=64\nMinSize=8\nMaxSize=512\nType=Scalable\nContext=%s\n' "${p%%:*}" "${p#*:}"
        done
    } > "$out/index.theme"
}

importieren() {
    src=${1%/}
    [ -e "$src" ] || fail "$src gibt es nicht"
    arbeitsordner
    name=${src##*/}
    if [ -f "$src" ]; then
        mkdir "$tmp/x"
        # bsdtar erkennt zip, tar.gz, tar.xz, tar.zst, 7z … und bleibt im Zielordner
        bsdtar -xf "$src" -C "$tmp/x" 2> /dev/null || fail "Das Archiv lässt sich nicht entpacken"
        src="$tmp/x"
        name=$(printf '%s' "$name" | sed -E 's/(\.tar)?\.(zip|gz|xz|zst|bz2|tgz|txz|7z|tar)$//')
    fi
    # Ein Paket enthält oft mehrere Fassungen (hell, dunkel): alle übernehmen
    find "$src" -maxdepth 4 -name index.theme > "$tmp/themen"
    find "$src" -maxdepth 5 -type d -name gtk-3.0 > "$tmp/gtk"
    got=0
    while IFS= read -r f; do
        d=${f%/index.theme}
        n=${d##*/}
        [ "$d" = "$src" ] && n=$name
        if ! gtk_ok "$d" && grep -q '^Directories=' "$f"; then
            nimm symbole "$d" "$n"
            got=$((got + 1))
        fi
    done < "$tmp/themen"
    while IFS= read -r f; do
        d=${f%/gtk-3.0}
        n=${d##*/}
        [ "$d" = "$src" ] && n=$name
        if gtk_ok "$d"; then
            nimm gtk "$d" "$n"
            got=$((got + 1))
        fi
    done < "$tmp/gtk"
    if [ "$got" = 0 ]; then
        lose "$src" "$name"
        nimm symbole "$tmp/lose" "$name"
    fi
    links
}

# Eigenes Paket weg: nur, was hier hinzugefügt wurde, nie Systemthemen
weglegen() {
    ok_name "$2" || fail "ungültiger Name"
    dest=$(base_of "$1")
    [ -f "$dest/$2/.importiert" ] || fail "$2 wurde nicht hier hinzugefügt"
    papierkorb "$dest/$2"
    links
}

# Die Datei nur anfassen, nichts ändern: Eigene Programme lesen sie dann neu
melden() {
    c="${XDG_CONFIG_HOME:-$HOME/.config}/lucent/settings.conf"
    [ -f "$c" ] && : >> "$c"
    return 0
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
    importieren) importieren "$1" ;;
    weglegen) weglegen "$1" "$2" ;;
    melden) melden ;;
    anwenden) anwenden "${1:-dark}" "${2:--}" "${3:--}" ;;
    # Alter Aufruf (lucent-box theme dark|light)
    dark | light) anwenden "$cmd" "${1:--}" "${2:--}" ;;
    *) fail "design: liste | hat | laden | weg | importieren | weglegen | melden | vorschau | anwenden" ;;
esac
