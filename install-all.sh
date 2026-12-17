#!/usr/bin/env bash
# Hyprsimple : installation complète.
#
# Installe Hyprland, Hyprlock, Hypridle et Ironbar, puis récupère la dernière version de
# Hyprsimple et l'installe : binaires précompilés si disponibles pour ce commit, sinon compilation.
#
#   ./install-all.sh                 installation complète
#   ./install-all.sh --dry-run       affiche ce qui serait fait, sans rien exécuter
#   ./install-all.sh --yes           ne demande aucune confirmation
#   ./install-all.sh --no-system     saute Hyprland/Hyprlock/Hypridle/Ironbar (Hyprsimple seul)
#   ./install-all.sh --no-ironbar    ne compile pas Ironbar si aucun paquet n'existe
#   ./install-all.sh --plymouth      installe aussi l'écran de démarrage Plymouth (optionnel)
#   ./install-all.sh --build         compile Hyprsimple ici au lieu d'utiliser les binaires précompilés
#   ./install-all.sh --keyring-unlock  déverrouille aussi le trousseau à la connexion (modifie /etc/pam.d, sauvegardé)
#   ./install-all.sh --no-keyring    n'installe pas le trousseau de mots de passe (gnome-keyring, installé par défaut)
#
# Variables : HYPRSIMPLE_REPO (défaut xnico103-ux/Hyprsimple), HYPRSIMPLE_SRC (défaut
# ~/.local/src/hyprsimple), HYPRSIMPLE_BRANCH (défaut main).
#
# Distributions prises en charge : Arch/CachyOS/Manjaro/EndeavourOS, Fedora, Debian/Ubuntu.
# Rien n'est supprimé ; ta config Hyprland existante n'est jamais écrasée.
set -euo pipefail

# Compilation sur tous les cœurs (valeur modifiable : CARGO_BUILD_JOBS=4 ./install-all.sh).
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-$(nproc 2>/dev/null || echo 2)}"

REPO="${HYPRSIMPLE_REPO:-xnico103-ux/Hyprsimple}"
BRANCH="${HYPRSIMPLE_BRANCH:-main}"
SRC="${HYPRSIMPLE_SRC:-$HOME/.local/src/hyprsimple}"
IRONBAR_REF="${HYPRSIMPLE_IRONBAR_REF:-v0.19.1}"
# Correctif d'Ironbar (PR #1633, fusionné après la v0.19.1, pas encore publié) : sous Hyprland, un
# bureau déjà actif ne reste plus « urgent » (Hyprland n'envoie jamais l'événement qui l'efface, d'où
# deux numéros allumés). Appliqué en cherry-pick sur la version fixée ; vide = ne pas l'appliquer.
IRONBAR_FIX="${HYPRSIMPLE_IRONBAR_FIX:-6ccf7c154f804c1caae15613d4f3d5b46dda90f5}"
IRONBAR_STAMP="${XDG_DATA_HOME:-$HOME/.local/share}/hyprsimple/ironbar-build"
DRY=0 YES=0 SYSTEM=1 IRONBAR=1 PLYMOUTH=0 KEYRING=1 KEYRING_UNLOCK=0 BUILD=0 NOCONF=""

for a in "$@"; do
    case "$a" in
        --dry-run) DRY=1 ;;
        --yes | -y) YES=1; NOCONF="--noconfirm" ;;
        --no-system) SYSTEM=0 ;;
        --no-ironbar) IRONBAR=0 ;;
        --plymouth) PLYMOUTH=1 ;;
        --build) BUILD=1 ;;
        --keyring-unlock) KEYRING_UNLOCK=1 ;;
        --no-keyring) KEYRING=0 ;;
        --keyring) KEYRING=1 ;;   # ancien nom : c'est maintenant le défaut
        -h | --help) sed -n '2,21p' "$0"; exit 0 ;;
        *) echo "option inconnue : $a (voir --help)" >&2; exit 2 ;;
    esac
done

say() { printf '\033[1;36m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m!!\033[0m %s\n' "$*" >&2; }
die() { printf '\033[1;31mErreur :\033[0m %s\n' "$*" >&2; exit 1; }
# Exécute (ou affiche en --dry-run) une commande.
run() {
    if [ "$DRY" = 1 ]; then printf '   $ %s\n' "$*"; else "$@"; fi
}
have() { command -v "$1" >/dev/null 2>&1; }

[ "$DRY" = 1 ] || [ "$(id -u)" -ne 0 ] || die "lance ce script avec ton utilisateur (sudo est utilisé quand il faut), pas en root."
[ "$(uname -m)" = x86_64 ] || warn "architecture $(uname -m) : seul x86_64 est testé."

SUDO=""
if [ "$DRY" = 0 ] && [ "$SYSTEM" = 1 ]; then
    have sudo || die "sudo est requis pour installer les paquets système."
    SUDO="sudo"
elif [ "$SYSTEM" = 1 ]; then
    SUDO="sudo"
fi

# Mot de passe sudo : demandé UNE fois, ici, puis gardé valide pendant toute l'installation (une
# compilation dépasse le délai de 5 minutes de sudo). Le petit processus qui le renouvelle est lancé
# par ce script et arrêté à sa fin, quelle que soit la façon dont il se termine.
KEEPALIVE_PID=""
if [ "$DRY" = 0 ] && [ -n "$SUDO" ]; then
    if sudo -v; then
        ( while kill -0 "$$" 2>/dev/null; do sudo -n -v 2>/dev/null || exit 0; sleep 45; done ) &
        KEEPALIVE_PID=$!
        trap '[ -z "$KEEPALIVE_PID" ] || kill "$KEEPALIVE_PID" 2>/dev/null' EXIT
    else
        warn "mot de passe sudo non validé : il sera redemandé à chaque étape."
    fi
fi

# Toutes les questions d'avance : ensuite l'installation tourne sans t'attendre.
# Déverrouillage automatique du trousseau : modifie UN fichier de /etc/pam.d (sauvegardé, lignes
# « optional »). Jamais appliqué avec --yes ou en --dry-run : seulement sur ta réponse ou --keyring-unlock.
if [ "$KEYRING" = 1 ] && [ "$SYSTEM" = 1 ] && [ "$KEYRING_UNLOCK" = 0 ] && [ "$YES" = 0 ] && [ "$DRY" = 0 ] && [ -t 0 ] \
    && ! grep -qs '^# Généré par Hyprsimple' "${XDG_DATA_HOME:-$HOME/.local/share}/dbus-1/services/org.freedesktop.secrets.service"; then
    printf '\033[1;33m!!\033[0m Déverrouiller le trousseau automatiquement à la connexion ?\n'
    printf '   Cela ajoute 2 lignes à UN fichier de /etc/pam.d (copie de sauvegarde faite, annulable).\n'
    printf '   Le trousseau devra avoir le même mot de passe que ton compte. Voir : ./install-keyring-unlock.sh --dry-run\n'
    printf '   Appliquer ? [o/N] '
    read -r r
    case "$r" in o | O | y | Y) KEYRING_UNLOCK=1 ;; esac
fi

# ---------- distribution ----------
ID="" LIKE=""
if [ -r /etc/os-release ]; then
    # shellcheck disable=SC1091
    . /etc/os-release
    ID="${ID:-}"; LIKE="${ID_LIKE:-}"
fi
FAMILY=""
case " $ID $LIKE " in
    *" arch "* | *" cachyos "*) FAMILY=arch ;;
    *" fedora "*) FAMILY=fedora ;;
    *" debian "* | *" ubuntu "*) FAMILY=debian ;;
esac
FAMILY="${HYPRSIMPLE_FAMILY:-$FAMILY}"   # forçable : arch | fedora | debian
say "Distribution : ${PRETTY_NAME:-inconnue} (famille : ${FAMILY:-non reconnue})"

confirm() {
    [ "$YES" = 1 ] || [ "$DRY" = 1 ] && return 0
    printf '%s [o/N] ' "$1"
    read -r r
    case "$r" in o | O | y | Y) return 0 ;; *) return 1 ;; esac
}

# Dépendances de compilation de Hyprsimple (voir README).
BUILD_ARCH="base-devel git curl pkgconf wayland libglvnd fontconfig libxkbcommon gstreamer gst-plugins-base rust"
BUILD_FEDORA="@development-tools git curl pkgconf-pkg-config wayland-devel mesa-libEGL-devel mesa-libGLES-devel fontconfig-devel libxkbcommon-devel gstreamer1-devel gstreamer1-plugins-base-devel cargo rust"
BUILD_DEBIAN="build-essential git curl pkg-config libwayland-dev libegl-dev libgles-dev libfontconfig1-dev libxkbcommon-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev"

# Dépendances de compilation d'Ironbar (GTK 4 >= 4.20 requis par la dernière version).
IRON_ARCH="gtk4 gtk4-layer-shell dbus libpulse libinput libevdev luajit"
IRON_FEDORA="gtk4-devel gtk4-layer-shell-devel dbus-devel pulseaudio-libs-devel libinput-devel libevdev-devel luajit-devel"
IRON_DEBIAN="libgtk-4-dev libgtk4-layer-shell-dev libdbus-1-dev libpulse-dev libinput-dev libevdev-dev libluajit-5.1-dev"

# ---------- Rust ----------
ensure_rust() {
    if have cargo; then return 0; fi
    say "Rust absent : installation de rustup (toolchain stable, dans ~/.cargo)"
    if [ "$DRY" = 1 ]; then
        echo "   \$ curl https://sh.rustup.rs | sh -s -- -y --profile minimal"
        return 0
    fi
    curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal
    # shellcheck disable=SC1091
    . "$HOME/.cargo/env"
}

# ---------- Ironbar depuis les sources ----------
# Vrai si l'Ironbar de ~/.local/bin (celui que ce script compile) ne correspond plus à la version
# et au correctif demandés : on le recompile. Un Ironbar installé par la distribution n'est jamais touché.
ironbar_stale() {
    [ "$IRONBAR" = 1 ] && [ -x "$HOME/.local/bin/ironbar" ] \
        && [ "$(cat "$IRONBAR_STAMP" 2>/dev/null)" != "$IRONBAR_REF $IRONBAR_FIX" ]
}

build_ironbar() {
    [ "$IRONBAR" = 1 ] || { warn "Ironbar ignoré (--no-ironbar). La barre ne s'affichera pas."; return 0; }
    say "Ironbar : compilation depuis les sources (GTK 4.20+ requis)"
    local tmp
    tmp="$(mktemp -d)"
    # Version fixée (HYPRSIMPLE_IRONBAR_REF pour en changer) : deux installations donnent le même Ironbar.
    run git clone --depth 1 --branch "$IRONBAR_REF" https://github.com/JakeStanger/ironbar "$tmp/ironbar"
    if [ "$DRY" = 1 ]; then
        [ -z "$IRONBAR_FIX" ] || echo "   \$ (cd $tmp/ironbar && git fetch --depth 2 origin $IRONBAR_FIX && git cherry-pick --no-commit FETCH_HEAD)"
        echo "   \$ (cd $tmp/ironbar && cargo build --locked --release) && install -Dm755 target/release/ironbar ~/.local/bin/ironbar"
        rm -rf "$tmp"
        return 0
    fi
    if [ -n "$IRONBAR_FIX" ]; then
        # Si le correctif ne s'applique pas proprement, on garde la version fixée telle quelle.
        if ! (cd "$tmp/ironbar" && git fetch --quiet --depth 2 origin "$IRONBAR_FIX" \
            && git -c user.name=hyprsimple -c user.email=hyprsimple@localhost cherry-pick --no-commit FETCH_HEAD); then
            warn "Correctif Ironbar $IRONBAR_FIX non appliqué : Ironbar $IRONBAR_REF sans correctif (un bureau actif peut rester « urgent »)."
            (cd "$tmp/ironbar" && git cherry-pick --quit 2>/dev/null; git reset --quiet --hard HEAD) || true
        fi
    fi
    if (cd "$tmp/ironbar" && cargo build --locked --release); then
        install -Dm755 "$tmp/ironbar/target/release/ironbar" "$HOME/.local/bin/ironbar"
        mkdir -p "$(dirname "$IRONBAR_STAMP")"
        printf '%s %s\n' "$IRONBAR_REF" "$IRONBAR_FIX" > "$IRONBAR_STAMP"
        say "Ironbar installé dans ~/.local/bin/ironbar"
    else
        warn "La compilation d'Ironbar a échoué (GTK 4 trop ancien ?). Hyprsimple fonctionne sans barre."
    fi
    rm -rf "$tmp"
}

# ---------- trousseau de mots de passe (par défaut ; désactivable dans les réglages) ----------
# Le trousseau fournit le service D-Bus « org.freedesktop.secrets » (Discord, lanceurs Minecraft,
# Git, nm-applet… s'en servent). Il est lancé par D-Bus à la demande : aucun démon permanent.
# Je n'ajoute JAMAIS un second fournisseur : deux services se disputeraient ce nom.
if [ "$KEYRING" = 1 ] && [ "$SYSTEM" != 1 ]; then
    warn "Trousseau ignoré (--no-system : aucun paquet système n'est installé)."
elif [ "$KEYRING" = 1 ] && grep -qs '^# Généré par Hyprsimple' "${XDG_DATA_HOME:-$HOME/.local/share}/dbus-1/services/org.freedesktop.secrets.service"; then
    say "Trousseau désactivé dans les réglages Hyprsimple : je le laisse tel quel (réglages > Démarrage pour le réactiver)."
elif [ "$KEYRING" = 1 ]; then
    PY=""; [ "$YES" = 1 ] && PY="-y"
    say "Trousseau de mots de passe (gnome-keyring, paquet de la distribution)"
    provider=""
    for f in /usr/share/dbus-1/services/*.service; do
        [ -e "$f" ] || continue
        if grep -qs '^Name=org.freedesktop.secrets$' "$f"; then provider="$f"; break; fi
    done
    if [ -n "$provider" ]; then
        say "Un fournisseur existe déjà ($(basename "$provider")) : rien à installer."
    else
        case "$FAMILY" in
            arch) run $SUDO pacman -S --needed $NOCONF gnome-keyring libsecret ;;
            fedora) run $SUDO dnf install $PY gnome-keyring libsecret ;;
            debian) run $SUDO apt-get install $PY gnome-keyring libsecret-tools ;;
            *) warn "Distribution non reconnue : installe gnome-keyring et libsecret toi-même." ;;
        esac
    fi
    say "Sans réglage de plus, il demande son mot de passe à la première utilisation de chaque session."
    [ "$KEYRING_UNLOCK" = 1 ] || say "Déverrouillage automatique : ./install-keyring-unlock.sh --dry-run (aperçu), puis ./install-keyring-unlock.sh"
    say "Test : secret-tool store --label=test hyprsimple test  puis  secret-tool lookup hyprsimple test"
fi

# ---------- composants système ----------
install_arch() {
    say "Paquets (pacman) : Hyprland, Hyprlock, Hypridle + dépendances de compilation"
    # shellcheck disable=SC2086
    run $SUDO pacman -S --needed $NOCONF hyprland hyprlock hypridle \
        xdg-desktop-portal-hyprland xdg-desktop-portal-gtk pipewire wireplumber libpulse libnotify foot fuzzel zenity brightnessctl hwdata \
        gst-plugins-good gst-plugins-bad gst-libav gst-plugin-va $BUILD_ARCH
    if [ "$IRONBAR" != 1 ]; then
        warn "Ironbar ignoré (--no-ironbar). La barre ne s'affichera pas."
    elif ironbar_stale; then
        say "Ironbar de ~/.local/bin : mise à jour ($IRONBAR_REF + correctif d'urgence)"
        ensure_rust
        build_ironbar
    elif have ironbar; then
        say "Ironbar déjà présent."
    elif pacman -Si ironbar >/dev/null 2>&1; then
        # shellcheck disable=SC2086
        run $SUDO pacman -S --needed $NOCONF ironbar
    elif have paru; then
        run paru -S --needed $NOCONF ironbar
    elif have yay; then
        run yay -S --needed $NOCONF ironbar
    else
        # shellcheck disable=SC2086
        run $SUDO pacman -S --needed $NOCONF $IRON_ARCH
        ensure_rust
        build_ironbar
    fi
}

install_fedora() {
    say "Paquets (dnf) : Hyprland, Hyprlock, Hypridle + dépendances de compilation"
    local y=""; [ "$YES" = 1 ] && y="-y"
    if ! dnf info hyprland >/dev/null 2>&1; then
        warn "Hyprland absent des dépôts : activation du COPR solopasha/hyprland"
        run $SUDO dnf $y copr enable solopasha/hyprland
    fi
    # shellcheck disable=SC2086
    run $SUDO dnf $y install hyprland hyprlock hypridle xdg-desktop-portal-hyprland xdg-desktop-portal-gtk \
        pipewire wireplumber pulseaudio-libs libnotify foot fuzzel zenity brightnessctl hwdata \
        gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugin-libav $BUILD_FEDORA
    if [ "$IRONBAR" = 1 ] && { ! have ironbar || ironbar_stale; }; then
        if dnf info ironbar >/dev/null 2>&1; then
            run $SUDO dnf $y install ironbar
        else
            # shellcheck disable=SC2086
            run $SUDO dnf $y install $IRON_FEDORA
            ensure_rust
            build_ironbar
        fi
    fi
}

install_debian() {
    say "Paquets (apt) : dépendances de compilation"
    local y=""; [ "$YES" = 1 ] && y="-y"
    run $SUDO apt-get update
    # shellcheck disable=SC2086
    run $SUDO apt-get install $y $BUILD_DEBIAN pipewire wireplumber libnotify-bin
    local missing=""
    for p in hyprland hyprlock hypridle foot fuzzel; do
        if apt-cache show "$p" >/dev/null 2>&1; then
            run $SUDO apt-get install $y "$p"
        else
            missing="$missing $p"
        fi
    done
    if [ -n "$missing" ]; then
        warn "Non disponibles dans tes dépôts apt :$missing"
        warn "Ubuntu/Debian stable n'empaquettent pas (ou pas assez récemment) Hyprland >= 0.55."
        warn "Compile-les depuis https://github.com/hyprwm (Hyprland, hyprlock, hypridle) ou utilise"
        warn "Arch/CachyOS/Fedora. Hyprsimple sera quand même installé."
    fi
    if [ "$IRONBAR" = 1 ] && { ! have ironbar || ironbar_stale; }; then
        if apt-cache show ironbar >/dev/null 2>&1; then
            run $SUDO apt-get install $y ironbar
        elif apt-cache show libgtk4-layer-shell-dev >/dev/null 2>&1; then
            # shellcheck disable=SC2086
            run $SUDO apt-get install $y $IRON_DEBIAN
            ensure_rust
            build_ironbar
        else
            warn "Ironbar demande GTK 4.20+ et gtk4-layer-shell : indisponibles ici. Ironbar ignoré."
        fi
    fi
}

if [ "$SYSTEM" = 1 ]; then
    confirm "Installer les paquets système (sudo) ?" || die "annulé."
    case "$FAMILY" in
        arch) install_arch ;;
        fedora) install_fedora ;;
        debian) install_debian ;;
        *) warn "Distribution non reconnue : installe toi-même Hyprland (>= 0.55), Hyprlock, Hypridle, Ironbar, Rust et les dépendances du README." ;;
    esac
fi

# ---------- dernière version de Hyprsimple ----------
if [ -f "$(dirname "$0")/Cargo.toml" ] && [ -f "$(dirname "$0")/install.sh" ] && [ -d "$(dirname "$0")/core" ]; then
    # Lancé depuis une copie du dépôt : on met cette copie à jour si c'est un clone git propre.
    SRC="$(cd "$(dirname "$0")" && pwd)"
    if [ -d "$SRC/.git" ] && [ -z "$(git -C "$SRC" status --porcelain 2>/dev/null)" ]; then
        say "Mise à jour de $SRC ($BRANCH)"
        run git -C "$SRC" pull --ff-only origin "$BRANCH" || warn "mise à jour impossible, version locale utilisée."
    else
        say "Copie locale utilisée telle quelle : $SRC"
    fi
elif [ -d "$SRC/.git" ]; then
    say "Mise à jour de $SRC ($BRANCH)"
    run git -C "$SRC" fetch --depth 1 origin "$BRANCH"
    if [ -n "$(git -C "$SRC" status --porcelain 2>/dev/null)" ]; then
        # reset --hard détruirait ces modifications : on ne le fait pas sans que tu l'aies demandé.
        warn "modifications locales dans $SRC : mise à jour ignorée (rien n'est écrasé)."
    else
        run git -C "$SRC" checkout -q "$BRANCH"
        run git -C "$SRC" reset --hard "origin/$BRANCH"
    fi
else
    say "Téléchargement de la dernière version : https://github.com/$REPO ($BRANCH)"
    run mkdir -p "$(dirname "$SRC")"
    run git clone --depth 1 --branch "$BRANCH" "https://github.com/$REPO" "$SRC"
fi

# Déverrouillage automatique du trousseau (après la récupération du code : le script en fait partie).
if [ "$KEYRING" = 1 ] && [ "$SYSTEM" = 1 ] && [ "$KEYRING_UNLOCK" = 1 ] && [ "$DRY" = 0 ]; then
    (cd "$SRC" && ./install-keyring-unlock.sh) || warn "déverrouillage automatique non appliqué (voir le message ci-dessus) ; Hyprsimple continue."
fi

# ---------- Plymouth (optionnel) ----------
if [ "$PLYMOUTH" = 1 ]; then
    PY=""; [ "$YES" = 1 ] && PY="-y"
    say "Plymouth : thème Hyprsimple (fond uni, aucun fichier image)"
    case "$FAMILY" in
        arch) run $SUDO pacman -S --needed $NOCONF plymouth ;;
        fedora) run $SUDO dnf install $PY plymouth plymouth-scripts ;;
        debian) run $SUDO apt-get install $PY plymouth plymouth-themes ;;
        *) warn "Distribution non reconnue : installe Plymouth toi-même." ;;
    esac
    run $SUDO install -d /usr/share/plymouth/themes/hyprsimple
    run $SUDO install -m644 "$SRC"/plymouth/hyprsimple/hyprsimple.plymouth "$SRC"/plymouth/hyprsimple/hyprsimple.script "$SRC"/plymouth/hyprsimple/preview.png /usr/share/plymouth/themes/hyprsimple/
    run $SUDO plymouth-set-default-theme hyprsimple
    warn "Le thème est installé mais PAS activé au démarrage : je ne modifie ni ton chargeur de démarrage ni ton initramfs."
    warn "Étapes manuelles (une erreur ici peut empêcher le démarrage : garde un live USB sous la main) :"
    warn "  1. ajouter « plymouth » aux HOOKS de /etc/mkinitcpio.conf, après « base udev » (Arch) ;"
    warn "  2. ajouter « quiet splash » à la ligne de commande du noyau (systemd-boot, GRUB, Limine…) ;"
    warn "  3. reconstruire l'initramfs :  sudo mkinitcpio -P   (Fedora : sudo dracut -f ; Debian : sudo update-initramfs -u)."
fi

# Binaires précompilés (publiés par la CI pour chaque commit de main) : aucune compilation ici.
# Ils ne sont pris que s'ils correspondent EXACTEMENT au code récupéré ; sinon on compile.
prebuilt_done=0
if [ "$BUILD" = 0 ] && [ -z "${HYPRSIMPLE_BUILD:-}" ]; then
    COMMIT="$(git -C "$SRC" rev-parse HEAD 2>/dev/null || true)"
    if [ -z "$COMMIT" ]; then
        warn "version du code inconnue : binaires précompilés ignorés."
    elif [ "$DRY" = 1 ]; then
        say "Hyprsimple : binaires précompilés si disponibles pour $COMMIT, sinon compilation"
        echo "   \$ (cd $SRC && HYPRSIMPLE_COMMIT=$COMMIT ./install.sh --prebuilt)"
    else
        say "Hyprsimple : recherche des binaires précompilés pour ${COMMIT:0:8}"
        if (cd "$SRC" && HYPRSIMPLE_REPO="$REPO" HYPRSIMPLE_COMMIT="$COMMIT" HYPRSIMPLE_FROM_ALL=1 ./install.sh --prebuilt); then
            prebuilt_done=1
        else
            warn "pas de binaires précompilés utilisables (la CI les publie quelques minutes après chaque mise à jour) : compilation ici."
        fi
    fi
fi
if [ "$prebuilt_done" = 0 ]; then
    say "Compilation et installation de Hyprsimple"
    ensure_rust
    if [ "$DRY" = 1 ]; then
        echo "   \$ (cd $SRC && ./install.sh --from-source)"
    else
        (cd "$SRC" && HYPRSIMPLE_FROM_ALL=1 ./install.sh --from-source)
    fi
fi

# ---------- configuration Hyprland ----------
HYPR="${XDG_CONFIG_HOME:-$HOME/.config}/hypr"
if [ "$DRY" = 0 ]; then
    if [ ! -e "$HYPR/hyprland.lua" ]; then
        say "Aucune config Hyprland : exemple Hyprsimple copié dans $HYPR/hyprland.lua"
        mkdir -p "$HYPR"
        cp "$SRC/config/hypr/hyprland.lua" "$HYPR/hyprland.lua"
    elif ! grep -q 'hyprsimple/generated' "$HYPR/hyprland.lua"; then
        warn "$HYPR/hyprland.lua existe déjà : ajoute-y cette ligne (je ne la modifie pas) :"
        warn '    require("hyprsimple/generated")'
    fi
    export PATH="$HOME/.local/bin:$PATH"
    if have systemctl && systemctl --user daemon-reload 2>/dev/null; then
        say "hyprsimple.target sera lancé par la config Hyprland (hl.exec_cmd) à chaque session"
    else
        warn "systemd utilisateur indisponible : lance-le à la main avec  systemctl --user start hyprsimple.target"
    fi
    case ":$PATH:" in *":$HOME/.local/bin:"*) ;; *) warn "Ajoute ~/.local/bin à ton PATH." ;; esac
else
    echo "   \$ copie de la config d'exemple si hypr/hyprland.lua est absent (dans $XDG_CONFIG_HOME ou ~/.config)"
    echo "   \$ systemctl --user daemon-reload  (le target est lancé par hyprland.lua)"
fi

say "Terminé. Ferme ta session, relance-la sous Hyprland, puis ouvre : hyprset"
