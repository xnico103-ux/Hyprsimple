#!/bin/sh
# Vérifie que `install.sh --prebuilt` installe bien la version publiée (sans réseau : faux `curl`
# qui sert une archive fabriquée comme dans release.yml). Rien n'est écrit hors d'un dossier temporaire.
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
mkdir -p "$TMP/pkg" "$TMP/release" "$TMP/fake" "$TMP/home"

# Archive : faux binaires (scripts qui ne font rien) + les vrais fichiers livrés.
for b in hyprsimple-core hyprshot hyprshot-menu hyprset; do
    printf '#!/bin/sh\nexit 0\n' > "$TMP/pkg/$b"
done
cp -r "$ROOT/systemd" "$ROOT/integrations" "$ROOT/themes" "$TMP/pkg/"
(cd "$TMP/release" && tar -czf hyprsimple-x86_64.tar.gz -C "$TMP/pkg" . \
    && sha256sum hyprsimple-x86_64.tar.gz > hyprsimple-x86_64.tar.gz.sha256)
echo abc > "$TMP/release/commit.txt"

cat > "$TMP/fake/curl" <<'CURL'
#!/bin/sh
out="" url=""
while [ $# -gt 0 ]; do
    case "$1" in -o) out="$2"; shift ;; -*) ;; *) url="$1" ;; esac
    shift
done
if [ -n "$out" ]; then cp "$RELEASE/${url##*/}" "$out"; else cat "$RELEASE/${url##*/}"; fi
CURL
# Aucun appel au vrai bus de la session.
printf '#!/bin/sh\nexit 0\n' > "$TMP/fake/busctl"
chmod +x "$TMP/fake/curl" "$TMP/fake/busctl"

env -u XDG_CONFIG_HOME -u XDG_DATA_HOME HOME="$TMP/home" PATH="$TMP/fake:$PATH" RELEASE="$TMP/release" \
    HYPRSIMPLE_REPO=test/test HYPRSIMPLE_COMMIT=abc "$ROOT/install.sh" --prebuilt >/dev/null
for f in .local/bin/hyprsimple-core .local/bin/hyprshot .local/bin/hyprshot-menu .local/bin/hyprset \
    .local/share/applications/hyprshot.desktop; do
    [ -f "$TMP/home/$f" ] || { echo "KO : $f non installé"; exit 1; }
done
[ ! -e "$TMP/home/.local/bin/hyprsimple-x86_64.tar.gz" ] || { echo "KO : archive copiée dans bin"; exit 1; }
echo "OK : installation précompilée"
