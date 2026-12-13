#!/usr/bin/env bash
# Hyprsimple : déverrouillage automatique du trousseau (gnome-keyring) à la connexion.
#
# Sans cela, le trousseau demande son mot de passe à la première utilisation de chaque session.
# Avec cela, il s'ouvre tout seul avec le mot de passe que tu tapes sur l'écran de connexion.
#
#   ./install-keyring-unlock.sh             détecte ton gestionnaire de connexion et ajoute 2 lignes PAM
#   ./install-keyring-unlock.sh --dry-run   montre la modification (diff) sans rien changer
#   ./install-keyring-unlock.sh --undo      retire ces 2 lignes
#
# SÛRETÉ : modifie UN fichier de /etc/pam.d (avec sudo). Les lignes ajoutées sont « optional » : si le
# trousseau échoue, la connexion marche quand même. Une copie est faite avant (<fichier>.hyprsimple.bak).
# Si la connexion graphique ne marchait plus : Ctrl+Alt+F3, connecte-toi en texte, puis
#   sudo cp /etc/pam.d/<fichier>.hyprsimple.bak /etc/pam.d/<fichier>
#
# Limites : le mot de passe du trousseau doit être celui de ton compte ; impossible en connexion
# automatique sans mot de passe.
#
# Variables (tests) : HYPRSIMPLE_PAM_DIR (défaut /etc/pam.d), HYPRSIMPLE_DM (force le gestionnaire).
set -euo pipefail

PAM_DIR="${HYPRSIMPLE_PAM_DIR:-/etc/pam.d}"
DRY=0 UNDO=0
for a in "$@"; do
    case "$a" in
        --dry-run) DRY=1 ;;
        --undo) UNDO=1 ;;
        -h | --help) sed -n '2,19p' "$0"; exit 0 ;;
        *) echo "option inconnue : $a (voir --help)" >&2; exit 2 ;;
    esac
done

say() { printf '\033[1;36m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m!!\033[0m %s\n' "$*" >&2; }
die() { printf '\033[1;31mErreur :\033[0m %s\n' "$*" >&2; exit 1; }

# ---------- gestionnaire de connexion -> fichier PAM ----------
dm="${HYPRSIMPLE_DM:-}"
if [ -z "$dm" ]; then
    if [ -e /etc/systemd/system/display-manager.service ]; then
        dm="$(basename "$(readlink -f /etc/systemd/system/display-manager.service)" .service)"
    else
        dm="tty"
    fi
fi
# Noms d'unité : « ly@tty2 » (modèle) devient « ly », « sddm-plymouth » (variante sans scintillement) « sddm ».
dm="${dm%%@*}"
dm="${dm%-plymouth}"
case "$dm" in
    sddm) file=sddm ;;
    lightdm) file=lightdm ;;
    greetd) file=greetd ;;
    ly) file=ly ;;
    lxdm) file=lxdm ;;
    tty) file=login ;;
    gdm | gdm3)
        say "GDM déverrouille déjà le trousseau tout seul : rien à faire."
        exit 0 ;;
    *)
        die "gestionnaire de connexion « $dm » non reconnu : je ne devine pas le fichier PAM. Ajoute toi-même, dans son fichier de /etc/pam.d/, à la fin des lignes « auth » puis « session » :
    auth     optional  pam_gnome_keyring.so
    session  optional  pam_gnome_keyring.so auto_start" ;;
esac
conf="$PAM_DIR/$file"
[ -f "$conf" ] || die "$conf introuvable."
say "Gestionnaire de connexion : $dm (fichier PAM : $conf)"

SUDO=""
[ -w "$conf" ] || { [ "$DRY" = 1 ] || SUDO="sudo"; }

# ---------- retrait ----------
if [ "$UNDO" = 1 ]; then
    grep -q 'pam_gnome_keyring' "$conf" || { say "Rien à retirer."; exit 0; }
    new="$(mktemp)"; trap 'rm -f "$new"' EXIT
    grep -v 'pam_gnome_keyring' "$conf" > "$new" || true
    if [ "$DRY" = 1 ]; then diff -u "$conf" "$new" || true; exit 0; fi
    $SUDO sh -c 'cat "$1" > "$2"' _ "$new" "$conf"
    say "Lignes retirées de $conf (la copie $conf.hyprsimple.bak, si elle existe, est conservée)."
    exit 0
fi

# ---------- vérifications ----------
if grep -q 'pam_gnome_keyring' "$conf"; then
    say "Déjà en place dans $conf : rien à faire."
    exit 0
fi
if grep -q 'pam_kwallet' "$conf"; then
    warn "$conf utilise déjà KWallet. Ajouter gnome-keyring ferait deux trousseaux : je ne fais rien."
    exit 0
fi
if [ -z "${HYPRSIMPLE_PAM_DIR:-}" ]; then
    mod=""
    for d in /usr/lib/security /usr/lib64/security /lib/security /lib64/security /usr/lib/x86_64-linux-gnu/security; do
        [ -e "$d/pam_gnome_keyring.so" ] && mod="$d/pam_gnome_keyring.so"
    done
    [ -n "$mod" ] || die "pam_gnome_keyring.so est absent : installe d'abord le trousseau (./install-all.sh)."
fi
grep -qE '^-?auth[[:space:]]' "$conf" && grep -qE '^-?session[[:space:]]' "$conf" \
    || die "$conf n'a pas de lignes « auth » et « session » classiques : je n'y touche pas. Ajoute les lignes à la main (voir --help)."

# ---------- nouvelle version : 2 lignes ajoutées après la DERNIÈRE ligne auth et session ----------
new="$(mktemp)"; trap 'rm -f "$new"' EXIT
awk '
    { l[NR] = $0 }
    /^-?auth[ \t]/    { la = NR }
    /^-?session[ \t]/ { ls = NR }
    END {
        for (i = 1; i <= NR; i++) {
            print l[i]
            if (i == la) print "auth       optional     pam_gnome_keyring.so"
            if (i == ls) print "session    optional     pam_gnome_keyring.so auto_start"
        }
    }' "$conf" > "$new"
# Garde-fou : exactement deux lignes de plus, et rien de perdu.
[ "$(wc -l < "$new")" -eq "$(( $(wc -l < "$conf") + 2 ))" ] || die "modification inattendue : abandon, rien n'a été changé."
[ "$(grep -c 'pam_gnome_keyring' "$new")" -eq 2 ] || die "modification inattendue : abandon, rien n'a été changé."

if [ "$DRY" = 1 ]; then
    say "Modification prévue (rien n'est écrit) :"
    diff -u "$conf" "$new" || true
    exit 0
fi

bak="$conf.hyprsimple.bak"
[ -e "$bak" ] || $SUDO cp -a "$conf" "$bak"
$SUDO sh -c 'cat "$1" > "$2"' _ "$new" "$conf"
say "Fait : $conf modifié (copie : $bak)."
say "Déconnecte-toi puis reconnecte-toi avec ton mot de passe habituel."
warn "Si un trousseau « login » existe déjà avec un AUTRE mot de passe que celui de ton compte, il ne s'ouvrira pas tout seul."
warn "  Le recréer efface les secrets qu'il contient (je ne le fais jamais moi-même) ; sinon change son mot de passe pour celui du compte (application « Mots de passe et clés », seahorse)."
