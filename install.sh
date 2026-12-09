#!/bin/sh
# Hyprsimple : installation.
#   ./install.sh --from-source   compile ici (Rust requis) et installe dans ~/.local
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
    for b in hyprsimple-core hyprsimple-wallpaper hyprset hyprsimple-widget-clock hyprsimple-widget-sysinfo hyprsimple-widget-battery hyprsimple-widget-volume hyprsimple-monitor hyprsimple-panel hyprsimple-shot hyprsimple-capture; do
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
    URL="https://github.com/$REPO/releases/latest/download"
    curl -fsSL "$URL/hyprsimple-x86_64.tar.gz" -o "$TMP/h.tar.gz"
    curl -fsSL "$URL/hyprsimple-x86_64.tar.gz.sha256" -o "$TMP/h.sha256"
    (cd "$TMP" && sha256sum -c h.sha256 >/dev/null) || { echo "checksum invalide"; exit 1; }
    tar -xzf "$TMP/h.tar.gz" -C "$TMP"
    install -m755 "$TMP"/hyprsimple-* "$TMP"/hyprset "$BIN/"
    cp "$TMP"/systemd/* "$UNITS/"
    mkdir -p "$DATA/applications" "$DATA/hyprsimple/themes"
    cp "$TMP"/integrations/applications/*.desktop "$DATA/applications/"
    cp "$TMP"/themes/*.toml "$DATA/hyprsimple/themes/"
fi

# Ancien nom des Réglages (renommés Hyprset) : on retire nos anciens fichiers, sinon deux entrées.
rm -f "$BIN/hyprsimple-settings" "$DATA/applications/hyprsimple-settings.desktop"

# Thèmes fournis : copiés chez toi une seule fois (tu peux les supprimer, ils ne reviennent pas).
"$BIN/hyprsimple-core" theme seed

# Le fichier Lua généré doit exister avant que Hyprland ne le require.
"$BIN/hyprsimple-core" generate
echo "Hyprsimple installé dans $BIN."
# install-all.sh fait déjà ces deux étapes lui-même (HYPRSIMPLE_FROM_ALL=1).
if [ -z "${HYPRSIMPLE_FROM_ALL:-}" ]; then
    echo "Étapes restantes :"
    echo "  1. ajouter à $HYPR/hyprland.lua :  require(\"hyprsimple/generated\")   (exemple : config/hypr/hyprland.lua)"
    echo "  2. systemctl --user daemon-reload  (hyprsimple.target est lancé par hyprland.lua)"
fi
