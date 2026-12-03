#!/bin/bash
# Mesures sous sway headless (rendu logiciel : le CPU du fond d'écran est donc un majorant).
# Affiche : délai de démarrage, mémoire (RSS) et CPU moyen sur 10 s, au repos et en pause.
# Usage : tests/bench.sh [dossier des binaires]
set -u
BIN="${1:-$(dirname "$0")/../target/release}"
T="$(mktemp -d)"; trap 'kill $(jobs -p) 2>/dev/null; pkill -x hyprsimple-widg 2>/dev/null; rm -rf "$T"' EXIT
export XDG_RUNTIME_DIR="$T/run" XDG_CONFIG_HOME="$T/cfg" HOME="$T/home"
export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
mkdir -p "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME/hyprsimple" "$HOME"; chmod 700 "$XDG_RUNTIME_DIR"
: > "$T/sway.conf"; sway -c "$T/sway.conf" >/dev/null 2>&1 &
for _ in $(seq 50); do ls "$XDG_RUNTIME_DIR" | grep -q '^wayland-[0-9]*$' && break; sleep 0.1; done
export WAYLAND_DISPLAY="$(ls "$XDG_RUNTIME_DIR" | grep -E '^wayland-[0-9]+$' | head -1)"
python3 -c "
from PIL import Image; Image.new('RGB',(1920,1080),(30,60,90)).save('$T/a.png')"
printf 'path = "%s"\nfps = 30\n' "$T/a.png" > "$XDG_CONFIG_HOME/hyprsimple/wallpaper.toml"
printf 'widgets = ["clock","sysinfo"]\n' > "$XDG_CONFIG_HOME/hyprsimple/core.toml"

now() { date +%s.%N; }
t0=$(now)
PATH="$BIN:$PATH" "$BIN/hyprsimple-core" run >/dev/null 2>&1 & CORE=$!
until [ -S "$XDG_RUNTIME_DIR/hyprsimple/core.sock" ]; do sleep 0.01; done
t1=$(now)
"$BIN/hyprsimple-wallpaper" >/dev/null 2>&1 & WP=$!
until [ -S "$XDG_RUNTIME_DIR/hyprsimple/wallpaper.sock" ]; do sleep 0.01; done
t2=$(now)
sleep 3
printf 'démarrage cœur (socket prêt)        : %.0f ms\n' "$(echo "($t1-$t0)*1000" | bc -l)"
printf 'démarrage fond d écran (socket prêt): %.0f ms\n' "$(echo "($t2-$t1)*1000" | bc -l)"

ticks() { awk '{print $14+$15}' "/proc/$1/stat"; }
rss() { awk '/VmRSS/{printf "%.1f", $2/1024}' "/proc/$1/status"; }
cpu() { # pid, secondes → % d'un cœur
  local a b; a=$(ticks "$1"); sleep "$2"; b=$(ticks "$1")
  echo "scale=2; ($b-$a)/$(getconf CLK_TCK)/$2*100" | bc -l
}
row() { printf '%-34s RSS %6s Mo   CPU %6s %%\n' "$1" "$(rss "$2")" "$3"; }
row "cœur (repos)" $CORE "$(cpu $CORE 10)"
WIDGETS=$(pgrep -x hyprsimple-widg | tr '\n' ' ')
for p in $WIDGETS; do row "widget $(tr -d '\0' < /proc/$p/comm)" $p "$(cpu $p 5)"; done
row "fond d écran image 1080p @30 (actif)" $WP "$(cpu $WP 10)"
"$BIN/hyprsimple-core" wallpaper pause; sleep 1
row "fond d écran en pause" $WP "$(cpu $WP 10)"
