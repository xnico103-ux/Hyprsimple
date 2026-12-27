#!/bin/bash
# Test de bout en bout sous sway headless (sans GPU) : cœur + fond d'écran + widgets horloge, sysinfo et batterie.
# Prérequis : sway, grim, python3 (Pillow). Usage : tests/e2e.sh [dossier des binaires]
set -u
BIN="${1:-$(dirname "$0")/../target/release}"
pkill -x hyprsimple-widg 2>/dev/null
T="$(mktemp -d)"; trap 'kill $(jobs -p) 2>/dev/null; pkill -x hyprsimple-widg 2>/dev/null; rm -rf "$T"' EXIT
export XDG_RUNTIME_DIR="$T/run" XDG_CONFIG_HOME="$T/cfg" HOME="$T/home"
export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
mkdir -p "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME/hyprsimple" "$HOME"; chmod 700 "$XDG_RUNTIME_DIR"
: > "$T/sway.conf"
sway -c "$T/sway.conf" >"$T/sway.log" 2>&1 &
for _ in $(seq 50); do ls "$XDG_RUNTIME_DIR" | grep -q '^wayland-[0-9]*$' && break; sleep 0.1; done
export WAYLAND_DISPLAY="$(ls "$XDG_RUNTIME_DIR" | grep -E '^wayland-[0-9]+$' | head -1)"
fail=0; ok() { echo "OK   $1"; }; ko() { echo "FAIL $1"; fail=1; }
check() { if eval "$2"; then ok "$1"; else ko "$1"; fi; }

# Image de test : moitié rouge, moitié bleue.
python3 -c "
from PIL import Image; im=Image.new('RGB',(640,360),(255,0,0)); im.paste((0,0,255),(320,0,640,360)); im.save('$T/a.png')
im=Image.new('RGB',(640,360),(0,255,0)); im.save('$T/b.png')"
printf 'path = "%s"\nfps = 10\n' "$T/a.png" > "$XDG_CONFIG_HOME/hyprsimple/wallpaper.toml"
# Seuls les widgets placés dans la barre sont lancés.
printf 'right = ["widget:clock", "widget:sysinfo", "widget:battery", "widget:volume"]\n' > "$XDG_CONFIG_HOME/hyprsimple/bar.toml"

# Faux Hyprland : le cœur lit ses événements (plein écran) et lui envoie reload / activeworkspace.
OUT="$(swaymsg -s "$(ls "$XDG_RUNTIME_DIR"/sway-ipc.*.sock | head -1)" -t get_outputs | python3 -c 'import json,sys; print(json.load(sys.stdin)[0]["name"])')"
export HYPRLAND_INSTANCE_SIGNATURE=fake
FH="$XDG_RUNTIME_DIR/hypr/fake"
python3 "$(dirname "$0")/fake_hyprland.py" "$FH" "$OUT" &
sleep 0.5
PATH="$BIN:$PATH" "$BIN/hyprsimple-core" run >"$T/core.log" 2>&1 &
"$BIN/hyprsimple-wallpaper" >"$T/wp.log" 2>&1 &
# Premier démarrage lent sur les machines de la CI : on attend que le fond réponde (20 s au plus),
# puis que la première image soit dessinée.
for _ in $(seq 100); do
  "$BIN/hyprsimple-core" status 2>/dev/null | grep -q '"wallpaper_running": true' && break
  sleep 0.2
done
sleep 2
px() { grim "$T/s.png"; python3 -c "
from PIL import Image; im=Image.open('$T/s.png').convert('RGB'); print(im.getpixel(($1,$2)))"; }
# La première image arrive après le chargement d'OpenGL, lent sur une machine sans GPU.
for _ in $(seq 100); do [ "$(px 100 200)" = '(255, 0, 0)' ] && break; sleep 0.2; done

check "génération du Lua"      "grep -q 'hl.bind' '$XDG_CONFIG_HOME/hypr/hyprsimple/generated.lua'"
check "génération Ironbar"     "grep -q 'position' '$XDG_CONFIG_HOME/hyprsimple/generated/ironbar.toml'"
check "cœur : status"          "'$BIN/hyprsimple-core' status | grep -q '\"wallpaper_running\": true'"
check "widget horloge inscrit" "'$BIN/hyprsimple-core' widgets | grep -q clock"
check "watch horloge (1 ligne)" "timeout 3 '$BIN/hyprsimple-core' watch clock | grep -Eq '^[0-9]{2}:[0-9]{2}\$'"
check "widgets sysinfo, battery et volume inscrits" "'$BIN/hyprsimple-core' widgets | grep -q sysinfo && '$BIN/hyprsimple-core' widgets | grep -q battery && '$BIN/hyprsimple-core' widgets | grep -q volume"
check "un seul exemplaire par widget" "[ \"\$(pgrep -fc hyprsimple-widget-sysinfo)\" = 1 ]"
check "fond rouge à gauche"    "[ \"\$(px 100 200)\" = '(255, 0, 0)' ]"
check "fond bleu à droite"     "[ \"\$(px 1000 200)\" = '(0, 0, 255)' ]"

printf 'path = "%s"\nfps = 10\n' "$T/b.png" > "$T/new.toml"
check "apply wallpaper"        "'$BIN/hyprsimple-core' apply wallpaper '$T/new.toml'"
sleep 1.5
check "fond vert après reload" "[ \"\$(px 100 200)\" = '(0, 255, 0)' ]"
check "apply invalide refusé"  "! '$BIN/hyprsimple-core' apply theme <(echo 'rounding = 999') 2>/dev/null"
check "rollback restaure"      "'$BIN/hyprsimple-core' rollback wallpaper"
sleep 1.5
check "fond rouge après rollback" "[ \"\$(px 100 200)\" = '(255, 0, 0)' ]"
# Vidéo : sans GPU, le chemin DMA-BUF est indisponible → le repli logiciel doit afficher l'image.
if command -v ffmpeg >/dev/null; then
  ffmpeg -loglevel error -f lavfi -i "color=c=0x00ff00:s=320x180:r=10:d=3" -pix_fmt yuv420p "$T/v.mp4"
  printf 'path = "%s"\nfps = 10\nhw_decode = true\n' "$T/v.mp4" > "$T/vid.toml"
  check "apply vidéo"          "'$BIN/hyprsimple-core' apply wallpaper '$T/vid.toml'"
  sleep 3
  check "vidéo affichée (vert)" "[ \"\$(px 100 200)\" = '(0, 255, 0)' ] || python3 -c \"
from PIL import Image; p=Image.open('$T/s.png').convert('RGB').getpixel((100,200)); import sys; sys.exit(0 if p[1]>200 and p[0]<60 and p[2]<60 else 1)\""
  check "vidéo : pas de crash" "'$BIN/hyprsimple-core' status | grep -q '\"wallpaper_running\": true'"
fi

check "thèmes listés"          "'$BIN/hyprsimple-core' theme list | grep -qx braise"
check "thème appliqué"         "'$BIN/hyprsimple-core' theme braise && grep -q 'braise' '$XDG_CONFIG_HOME/hyprsimple/theme.toml'"
check "mode flottant appliqué"  "'$BIN/hyprsimple-core' windows floating && grep -q 'window_mode = \"floating\"' '$XDG_CONFIG_HOME/hyprsimple/hyprland.toml' && grep -q 'hyprsimple-floating' '$XDG_CONFIG_HOME/hypr/hyprsimple/generated.lua'"
check "bascule vers la mosaïque" "'$BIN/hyprsimple-core' windows toggle && grep -q 'window_mode = \"tiling\"' '$XDG_CONFIG_HOME/hyprsimple/hyprland.toml' && ! grep -q 'hyprsimple-floating' '$XDG_CONFIG_HOME/hypr/hyprsimple/generated.lua'"
check "mode inconnu refusé"     "! '$BIN/hyprsimple-core' windows nexistepas 2>/dev/null"
check "thème inconnu refusé"   "! '$BIN/hyprsimple-core' theme nexistepas 2>/dev/null"

# Thèmes : copiés chez l'utilisateur au démarrage du cœur, appliqués à toute la pile, supprimables.
G="$XDG_CONFIG_HOME/hyprsimple/generated"
check "thèmes fournis installés"   "for t in nothing industriel naturel android; do '$BIN/hyprsimple-core' theme list | grep -qx \$t || exit 1; done"
check "thème Nothing → verrouillage" "'$BIN/hyprsimple-core' theme nothing && grep -q 'rgba(d71921ff)' '$G/hyprlock.conf' && grep -q 'halign = left' '$G/hyprlock.conf'"
check "thème Nothing → barre"        "grep -q 'border: 1px solid' '$G/ironbar.css' && grep -q 'margin.left = 6' '$G/ironbar.toml'"
check "thème Android → pastilles"    "'$BIN/hyprsimple-core' theme android && grep -q 'border-radius: 999px' '$G/ironbar.css' && grep -q 'rounding = 22' '$XDG_CONFIG_HOME/hypr/hyprsimple/generated.lua'"
check "palette depuis une couleur"   "'$BIN/hyprsimple-core' theme from-color '#3584e4' light && grep -q 'dynamique-clair' '$XDG_CONFIG_HOME/hyprsimple/theme.toml'"
check "couleur invalide refusée"     "! '$BIN/hyprsimple-core' theme from-color rouge 2>/dev/null"
check "thème actif enregistré"       "'$BIN/hyprsimple-core' theme save mon-theme && '$BIN/hyprsimple-core' theme list | grep -qx mon-theme"
check "nom réservé refusé"           "! '$BIN/hyprsimple-core' theme save list 2>/dev/null"
PK="$(cd "$(dirname "$0")" && pwd)/../config/examples/theme-pack"
export XDG_DATA_HOME="$T/data"
check "pack importé, pas appliqué"   "'$BIN/hyprsimple-core' theme import '$PK' && '$BIN/hyprsimple-core' theme list | grep -qx exemple && ! grep -q 'name = \"exemple\"' '$XDG_CONFIG_HOME/hyprsimple/theme.toml'"
check "pack appliqué : CSS dédié"    "'$BIN/hyprsimple-core' theme exemple && grep -q 'letter-spacing' '$G/ironbar.css' && grep -q '#bar #hs-clock label { color: #7cc4ff; }' '$G/ironbar.css'"
check "widget habillé par le thème"  "[ \"\$(timeout 2 '$BIN/hyprsimple-core' watch clock | head -1 | cut -c1)\" = '[' ]"
check "pack : pas d'écrasement"      "! '$BIN/hyprsimple-core' theme import '$PK' 2>/dev/null"
mkdir -p "$T/mauvais" && printf 'name = "mauvais"\n' > "$T/mauvais/theme.toml" && echo '@import "x.css";' > "$T/mauvais/bar.css"
check "pack avec @import refusé"     "! '$BIN/hyprsimple-core' theme import '$T/mauvais' 2>/dev/null && ! '$BIN/hyprsimple-core' theme list | grep -qx mauvais"
check "pack supprimé en entier"      "'$BIN/hyprsimple-core' theme remove exemple && [ ! -e '$XDG_CONFIG_HOME/hyprsimple/themes/exemple' ]"
check "thème supprimé"               "'$BIN/hyprsimple-core' theme remove neon && ! '$BIN/hyprsimple-core' theme list | grep -qx neon"
check "supprimé = ne revient pas"    "'$BIN/hyprsimple-core' theme seed && ! '$BIN/hyprsimple-core' theme list | grep -qx neon"
check "suppression : nom piégé refusé" "! '$BIN/hyprsimple-core' theme remove '../theme' 2>/dev/null && [ -f '$XDG_CONFIG_HOME/hyprsimple/theme.toml' ]"

cp "$XDG_CONFIG_HOME/hyprsimple/bar.toml" "$T/c1.toml"; printf 'right = ["tray"]\n' > "$T/c0.toml"
check "apply bar"              "'$BIN/hyprsimple-core' apply bar '$T/c0.toml'"
check "widget retiré à chaud"  "sleep 1; ! pgrep -x hyprsimple-widg"
check "widget rajouté à chaud" "'$BIN/hyprsimple-core' apply bar '$T/c1.toml' && sleep 1 && pgrep -x hyprsimple-widg"

check "pause d'un seul écran"  "'$BIN/hyprsimple-core' wallpaper pause '$OUT' && sleep 0.5 && grep -q \"pause ($OUT)\" '$T/wp.log'"
check "reprise de cet écran"   "'$BIN/hyprsimple-core' wallpaper resume '$OUT' && sleep 0.5 && grep -q \"reprise ($OUT)\" '$T/wp.log'"
check "écran inconnu signalé"  "'$BIN/hyprsimple-core' wallpaper pause ZZ-9 && sleep 0.5 && grep -q 'écran inconnu : ZZ-9' '$T/wp.log'"

# Plein écran simulé : l'événement Hyprland doit mettre en pause cet écran, puis le reprendre.
N0=$(grep -c "pause ($OUT)" "$T/wp.log"); R0=$(grep -c "reprise ($OUT)" "$T/wp.log")
echo 'fullscreen>>1' >> "$FH/events.in"
check "plein écran → pause auto" "sleep 1; [ \$(grep -c 'pause ($OUT)' '$T/wp.log') -gt $N0 ]"
echo 'fullscreen>>0' >> "$FH/events.in"
check "fin du plein écran → reprise auto" "sleep 1; [ \$(grep -c 'reprise ($OUT)' '$T/wp.log') -gt $R0 ]"

# Écran éteint (DPMS) : pause de cet écran, puis reprise à l'allumage.
N1=$(grep -c "pause ($OUT)" "$T/wp.log"); R1=$(grep -c "reprise ($OUT)" "$T/wp.log")
echo "dpms>>$OUT,0" >> "$FH/events.in"
check "écran éteint → pause auto" "sleep 1; [ \$(grep -c 'pause ($OUT)' '$T/wp.log') -gt $N1 ]"
echo "dpms>>$OUT,1" >> "$FH/events.in"
check "écran rallumé → reprise auto" "sleep 1; [ \$(grep -c 'reprise ($OUT)' '$T/wp.log') -gt $R1 ]"

check "pause du fond"          "'$BIN/hyprsimple-core' wallpaper pause"

# Signaux : SIGHUP recharge, SIGTERM arrête proprement et retire le socket.
check "SIGHUP recharge"        "kill -HUP \$(pgrep -x hyprsimple-wall) && sleep 0.7 && grep -q 'configuration rechargée' '$T/wp.log'"
check "SIGTERM arrêt propre"   "kill -TERM \$(pgrep -x hyprsimple-wall) && sleep 1 && grep -q 'arrêté proprement' '$T/wp.log' && [ ! -e '$XDG_RUNTIME_DIR/hyprsimple/wallpaper.sock' ]"

# Résilience : tuer le fond d'écran ne gêne ni le cœur ni le widget.
kill %4 2>/dev/null; sleep 0.5  # déjà arrêté par SIGTERM ci-dessus
check "cœur vivant sans fond"  "'$BIN/hyprsimple-core' status | grep -q '\"wallpaper_running\": false'"
check "widget vivant"          "'$BIN/hyprsimple-core' widgets | grep -q clock"
[ $fail = 0 ] && echo "TOUT EST OK" || { echo "ÉCHECS"; tail -n 5 "$T/core.log" "$T/wp.log"; }
exit $fail
