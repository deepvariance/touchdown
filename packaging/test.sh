#!/bin/sh
# Installs the finished packages on this computer, in a temporary folder, and starts the program.
#   packaging/test.sh <folder with touchdown-*.tar.gz> <output folder of build.mjs>
set -eu
dist=$(cd "$1" && pwd)
out=$(cd "$2" && pwd)
version=$(node -p "require('$out/npm/main/package.json').version")
name=$(node -p "require('$out/npm/main/package.json').name")
system=$(node -p 'process.platform + "-" + process.arch')
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

same() {
    [ "$2" = "touchdown $version" ] || { echo "$1: expected touchdown $version, got: $2" >&2; exit 1; }
    echo "ok  $1"
}

mkdir "$tmp/home"
HOME="$tmp/home" SHELL=/bin/sh TOUCHDOWN_URL="file://$dist" TOUCHDOWN_BIN="$tmp/bin" sh "$out/install.sh" >/dev/null
same "install script" "$("$tmp/bin/touchdown" --version)"

# A damaged download must never be installed.
mkdir "$tmp/bad"
cp "$dist/touchdown-$system.tar.gz.sha256" "$tmp/bad/"
echo broken > "$tmp/bad/touchdown-$system.tar.gz"
if TOUCHDOWN_URL="file://$tmp/bad" TOUCHDOWN_BIN="$tmp/never" TOUCHDOWN_NO_PATH=1 sh "$out/install.sh" >/dev/null 2>&1 || [ -e "$tmp/never/touchdown" ]; then
    echo "a damaged download was installed" >&2
    exit 1
fi
echo "ok  damaged download refused"

for scripts in true false; do
    dir="$tmp/npm-$scripts"
    mkdir "$dir"
    for p in main "$system"; do (cd "$out/npm/$p" && npm pack --silent --pack-destination "$dir" >/dev/null); done
    (cd "$dir" && npm init -y >/dev/null && npm install --silent --no-audit --no-fund --ignore-scripts=$scripts ./*.tgz)
    same "npm, ignore-scripts=$scripts" "$("$dir/node_modules/$name/bin/touchdown" --version)"
done
