#!/bin/bash
# Vérifie le CSS d'Ironbar généré pour chaque thème avec un vrai GTK 4 (libgtk-4).
#
#   tests/gtk-css/run.sh check [thème…]   analyse : erreur ou propriété inconnue = échec
#   tests/gtk-css/run.sh shot  [thème…]   capture une maquette de la barre + popup (sway + grim)
#
# Pourquoi : Ironbar est en GTK 4 et son CSS n'est qu'un sous-ensemble du CSS du web (pas de gap,
# backdrop-filter, width…). Une propriété inconnue est ignorée en silence au démarrage de la barre :
# autant l'attraper ici. La libgtk-4 locale peut être plus ancienne que celle de l'utilisateur
# (4.20+ requise) : « aucune erreur » ici vaut donc aussi pour la sienne, pas l'inverse.
# Prérequis : python3, libgtk-4 ; pour `shot` : sway, grim. Le binaire du cœur est celui de `cargo build`.
set -u
cd "$(dirname "$0")/../.." || exit 1
BIN=${BIN:-target/debug/hyprsimple-core}
[ -x "$BIN" ] || { echo "construis d'abord le cœur : cargo build -p hyprsimple-core"; exit 1; }
mode=${1:-check}; shift || true
themes=("$@"); [ ${#themes[@]} -eq 0 ] && for f in themes/*.toml; do themes+=("$(basename "$f" .toml)"); done
tmp=$(mktemp -d); trap 'kill ${sway:-} 2>/dev/null; rm -rf "$tmp"' EXIT
mkdir -p "$tmp/rt" "$tmp/home"; chmod 700 "$tmp/rt"
if [ "$mode" = shot ]; then
    XDG_RUNTIME_DIR=$tmp/rt WLR_BACKENDS=headless WLR_RENDERER=pixman sway -c /dev/null >/dev/null 2>&1 & sway=$!
    sleep 3
fi
bad=0
for n in "${themes[@]}"; do
    rm -rf "$tmp/cfg"; mkdir -p "$tmp/cfg/hyprsimple"; cp "themes/$n.toml" "$tmp/cfg/hyprsimple/theme.toml"
    XDG_CONFIG_HOME=$tmp/cfg HOME=$tmp/home XDG_RUNTIME_DIR=$tmp/rt "$BIN" generate >"$tmp/gen.log" 2>&1 \
        || { echo "$n : génération échouée"; cat "$tmp/gen.log"; bad=1; continue; }
    css=$tmp/cfg/hyprsimple/generated/ironbar.css
    case $mode in
    check) out=$(python3 tests/gtk-css/check.py "$css" 2>&1) && echo "ok  $n" || { echo "KO  $n"; echo "$out"; bad=1; } ;;
    shot) XDG_RUNTIME_DIR=$tmp/rt WAYLAND_DISPLAY=wayland-1 GDK_BACKEND=wayland NO_AT_BRIDGE=1 \
            python3 -I tests/gtk-css/mock.py "$css" "${OUT:-/tmp}/shot-$n.png" >/dev/null 2>&1 \
            && echo "${OUT:-/tmp}/shot-$n.png" || { echo "KO  $n"; bad=1; } ;;
    *) echo "usage : $0 check|shot [thème…]"; exit 2 ;;
    esac
done
exit $bad
