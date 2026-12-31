#!/usr/bin/env bash
# Builds books.tar.gz: everything a server needs to run this version.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:?usage: build.sh OUTPUT_DIR}

npm ci
# The browser finds the socket at the address of the page, so both copies can use the same build.
VITE_REVERB_APP_KEY=books npm run build
cargo build --release --locked

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/resources" "$out"
cp "${CARGO_TARGET_DIR:-target}/release/books" "$work/books"
cp -R public "$work/public"
cp -R lang "$work/lang"
cp -R resources/views "$work/resources/views"
tar -czf "$out/books.tar.gz" -C "$work" .
