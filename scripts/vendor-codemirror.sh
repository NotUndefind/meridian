#!/usr/bin/env bash
# Régénère apps/desktop/ui/vendor/codemirror/ (bundle ESM + LICENSE). Idempotent, réseau requis.
# Usage : scripts/vendor-codemirror.sh (depuis n'importe où)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC="$ROOT/scripts/codemirror"
OUT="$ROOT/apps/desktop/ui/vendor/codemirror"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/meridian-cm.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT

cp "$SRC/package.json" "$SRC/entry.js" "$TMP/"
cd "$TMP"
npm install --no-audit --no-fund --no-package-lock --loglevel=error
mkdir -p "$OUT"
npx esbuild entry.js --bundle --format=esm --minify --legal-comments=none --outfile="$OUT/codemirror.js"

# Licences MIT de tous les paquets embarqués (dépendances transitives comprises).
{
  echo "Licences des paquets embarqués dans codemirror.js"
  for dir in node_modules/@codemirror/* node_modules/@lezer/* node_modules/style-mod node_modules/w3c-keyname node_modules/crelt; do
    [ -f "$dir/LICENSE" ] || continue
    version="$(node -p "require('./$dir/package.json').version")"
    echo
    echo "=================================================="
    echo "${dir#node_modules/}@$version"
    echo "=================================================="
    cat "$dir/LICENSE"
  done
} > "$OUT/LICENSE"
echo "OK : $OUT"
