#!/bin/sh
# Hyprsimple : installation en une commande.
set -eu
REPO="${HYPRSIMPLE_REPO:-CHANGE-MOI/Hyprsimple}"
BIN="$HOME/.local/bin"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
mkdir -p "$BIN"
URL="https://github.com/$REPO/releases/latest/download"
curl -fsSL "$URL/hyprsimple-x86_64.tar.gz" -o "$TMP/h.tar.gz"
curl -fsSL "$URL/hyprsimple-x86_64.tar.gz.sha256" -o "$TMP/h.sha256"
(cd "$TMP" && sha256sum -c h.sha256 >/dev/null) || { echo "checksum invalide"; exit 1; }
tar -xzf "$TMP/h.tar.gz" -C "$BIN"
echo "Hyprsimple installé dans $BIN"
