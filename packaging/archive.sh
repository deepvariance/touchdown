#!/bin/sh
# Packs one finished program with its checksum.
#   packaging/archive.sh target/release darwin-arm64 dist
set -eu
mkdir -p "$3"
file="touchdown-$2.tar.gz"
tar -czf "$3/$file" -C "$1" touchdown
cd "$3"
shasum -a 256 "$file" > "$file.sha256"
