#!/usr/bin/env bash
# Hyprsimple : barres de titre des fenêtres flottantes (plugin hyprbars, facultatif).
# À lancer DEPUIS une session Hyprland en cours (hyprpm a besoin du Hyprland actif).
# Compile le plugin à partir des sources officielles : prévoir quelques minutes.
set -euo pipefail
command -v hyprpm >/dev/null || { echo "hyprpm introuvable : il fait partie du paquet hyprland." >&2; exit 1; }
[ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" ] || { echo "Lance ce script depuis une session Hyprland (terminal Super + Entrée)." >&2; exit 1; }
for t in git cmake meson cpio pkg-config g++; do
    command -v "$t" >/dev/null || echo "Attention : « $t » manque, hyprpm en a besoin pour compiler."
done
hyprpm update
hyprpm list | grep -q hyprland-plugins || hyprpm add https://github.com/hyprwm/hyprland-plugins
hyprpm enable hyprbars
echo "hyprbars activé. Active le mode « fenêtres flottantes » dans les réglages (ou Super + T) pour voir les barres."
