#!/bin/bash
# Capture de la page Thème de hyprset sous sway headless (sans GPU), pour vérifier l'aperçu.
# Prérequis : sway, grim. Usage : tests/preview-shot.sh <thème> <sortie.png>   (cargo build -p hyprsimple-settings avant)
REPO="$(cd "$(dirname "$0")/.." && pwd)"
T="$(mktemp -d)"; trap 'kill $(jobs -p) 2>/dev/null; rm -rf "$T"' EXIT
export XDG_RUNTIME_DIR="$T/run" XDG_CONFIG_HOME="$T/cfg" HOME="$T/home"
export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
mkdir -p "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME/hyprsimple/themes" "$HOME"; chmod 700 "$XDG_RUNTIME_DIR"
cp $REPO/themes/*.toml "$XDG_CONFIG_HOME/hyprsimple/themes/"; touch "$XDG_CONFIG_HOME/hyprsimple/themes/.seeded"
cp $REPO/themes/$1.toml "$XDG_CONFIG_HOME/hyprsimple/theme.toml"
printf 'left = ["workspaces"]\ncenter = ["clock"]\nright = ["widget:sysinfo", "widget:volume", "tray", "panel"]\n' > "$XDG_CONFIG_HOME/hyprsimple/bar.toml"
echo 'output * resolution 1500x1000' > "$T/sway.conf"
sway -c "$T/sway.conf" >"$T/sway.log" 2>&1 &
for _ in $(seq 50); do ls "$XDG_RUNTIME_DIR" | grep -q '^wayland-[0-9]*$' && break; sleep 0.1; done
export WAYLAND_DISPLAY="$(ls "$XDG_RUNTIME_DIR" | grep -E '^wayland-[0-9]+$' | head -1)"
$REPO/target/debug/hyprset --page 1 >"$T/h.log" 2>&1 &
sleep 4
grim "$2"; tail -3 "$T/h.log"
