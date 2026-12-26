#!/bin/sh
# Hyprsimple : installation.
#   ./install.sh --from-source   compile ici (Rust requis) et installe dans ~/.local
#   ./install.sh --prebuilt      installe les binaires déjà compilés de la version `rolling` (aucune
#                                compilation), seulement s'ils correspondent au commit HYPRSIMPLE_COMMIT ;
#                                sinon sort avec le code 3 SANS rien avoir installé
#   ./install.sh                 télécharge la dernière version publiée (vérifie le SHA-256)
set -eu
# Compilation sur tous les cœurs (modifiable : CARGO_BUILD_JOBS=4).
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-$(nproc 2>/dev/null || echo 2)}"
BIN="$HOME/.local/bin"
CFG="${XDG_CONFIG_HOME:-$HOME/.config}"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
UNITS="$CFG/systemd/user"
HYPR="$CFG/hypr"
mkdir -p "$BIN" "$UNITS" "$HYPR/hyprsimple"

if [ "${1:-}" = "--from-source" ]; then
    cd "$(dirname "$0")"
    cargo build --release --workspace
    for b in hyprsimple-core hyprsimple-wallpaper hyprset hyprsimple-widget-clock hyprsimple-widget-sysinfo hyprsimple-widget-battery hyprsimple-widget-volume hyprsimple-monitor hyprsimple-panel hyprshot hyprshot-menu hyprsimple-askpass hyprsimple-notify; do
        install -m755 "target/release/$b" "$BIN/$b"
    done
    cp systemd/*.service systemd/*.target "$UNITS/"
    mkdir -p "$DATA/applications"
    cp integrations/applications/*.desktop "$DATA/applications/"
    mkdir -p "$DATA/hyprsimple/themes"
    cp themes/*.toml "$DATA/hyprsimple/themes/"
else
    REPO="${HYPRSIMPLE_REPO:?définir HYPRSIMPLE_REPO=utilisateur/depot}"
    TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
    if [ "${1:-}" = "--prebuilt" ]; then
        WANT="${HYPRSIMPLE_COMMIT:?définir HYPRSIMPLE_COMMIT=<sha du commit>}"
        URL="https://github.com/$REPO/releases/download/rolling"
        GOT="$(curl -fsSL "$URL/commit.txt" 2>/dev/null | tr -d '[:space:]' || true)"
        if [ "$GOT" != "$WANT" ]; then
            echo "binaires précompilés absents ou d'une autre version (${GOT:-aucun} au lieu de $WANT)." >&2
            exit 3
        fi
    else
        URL="https://github.com/$REPO/releases/latest/download"
    fi
    # Mêmes noms que dans la version publiée : le fichier .sha256 désigne l'archive par son nom.
    TAR=hyprsimple-x86_64.tar.gz
    curl -fsSL "$URL/$TAR" -o "$TMP/$TAR" || { echo "téléchargement impossible." >&2; exit 3; }
    curl -fsSL "$URL/$TAR.sha256" -o "$TMP/$TAR.sha256" || { echo "somme SHA-256 introuvable." >&2; exit 3; }
    (cd "$TMP" && sha256sum -c "$TAR.sha256" >/dev/null) || { echo "checksum invalide"; exit 1; }
    mkdir "$TMP/x"
    tar -xzf "$TMP/$TAR" -C "$TMP/x"
    # Les binaires ont été compilés ailleurs : on vérifie qu'ils se chargent ici (bibliothèques et
    # version de la glibc) AVANT d'installer quoi que ce soit.
    if command -v ldd >/dev/null 2>&1; then
        for b in "$TMP"/x/hypr*; do
            [ -f "$b" ] || continue
            if ldd "$b" 2>&1 | grep -q "not found"; then
                echo "$(basename "$b") ne se charge pas sur ce système (bibliothèque ou glibc trop ancienne)." >&2
                [ "${1:-}" = "--prebuilt" ] && exit 3
                exit 1
            fi
        done
    fi
    install -m755 "$TMP"/x/hypr* "$BIN/"
    cp "$TMP"/x/systemd/* "$UNITS/"
    mkdir -p "$DATA/applications" "$DATA/hyprsimple/themes"
    cp "$TMP"/x/integrations/applications/*.desktop "$DATA/applications/"
    cp "$TMP"/x/themes/*.toml "$DATA/hyprsimple/themes/"
fi

# Ancien nom des Réglages (renommés Hyprset) : on retire nos anciens fichiers, sinon deux entrées.
rm -f "$BIN/hyprsimple-settings" "$DATA/applications/hyprsimple-settings.desktop"

# Ancien nom de Hyprshot (hyprsimple-shot, hyprsimple-capture) : même nettoyage.
rm -f "$BIN/hyprsimple-shot" "$BIN/hyprsimple-capture" "$DATA/applications/hyprsimple-shot.desktop"

# Thèmes fournis : copiés chez toi une seule fois (tu peux les supprimer, ils ne reviennent pas).
"$BIN/hyprsimple-core" theme seed

# Notifications : un service D-Bus lancé à la demande (pas un démon), seulement si aucun autre
# serveur de notifications n'est installé. Le fichier de KDE ne compte pas : sous Hyprland il attend
# Plasma, qui ne tourne pas, et les applications restent bloquées.
NOTIF="$DATA/dbus-1/services/org.freedesktop.Notifications.service"
MARK='# Généré par Hyprsimple'
other=""
IFS_OLD="$IFS"; IFS=:
for d in $DATA ${XDG_DATA_DIRS:-/usr/local/share:/usr/share}; do
    for f in "$d"/dbus-1/services/*.service; do
        [ -f "$f" ] || continue
        grep -qx 'Name=org.freedesktop.Notifications' "$f" || continue
        grep -q "^$MARK" "$f" && continue
        grep -q 'plasma_waitforname' "$f" && continue
        other="$f"
    done
done
IFS="$IFS_OLD"
if [ -z "$other" ]; then
    mkdir -p "${NOTIF%/*}"
    printf '%s (supprime ce fichier pour désactiver les notifications)\n[D-BUS Service]\nName=org.freedesktop.Notifications\nExec=%s\n' \
        "$MARK" "$BIN/hyprsimple-notify" > "$NOTIF"
else
    echo "Un autre service de notifications est installé ($other) : hyprsimple-notify n'est pas activé."
    if grep -qs "^$MARK" "$NOTIF"; then rm -f "$NOTIF"; fi
fi
# Le bus relit ses fichiers de service sans attendre la prochaine connexion.
if command -v busctl >/dev/null 2>&1; then
    busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null 2>&1 || true
fi

# Le fichier Lua généré doit exister avant que Hyprland ne le require.
"$BIN/hyprsimple-core" generate
echo "Hyprsimple installé dans $BIN."
# install-all.sh fait déjà ces deux étapes lui-même (HYPRSIMPLE_FROM_ALL=1).
if [ -z "${HYPRSIMPLE_FROM_ALL:-}" ]; then
    echo "Étapes restantes :"
    echo "  1. ajouter à $HYPR/hyprland.lua :  require(\"hyprsimple/generated\")   (exemple : config/hypr/hyprland.lua)"
    echo "  2. systemctl --user daemon-reload  (hyprsimple.target est lancé par hyprland.lua)"
fi
