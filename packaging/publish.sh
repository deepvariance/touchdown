#!/bin/sh
# Publishes the npm packages that build.mjs made. Safe to run again: what is already there is skipped.
#   packaging/publish.sh out/npm
set -eu
cd "$1"
# The package that people install comes last, when the ones it needs exist.
for d in darwin-arm64 darwin-x64 linux-arm64 linux-x64 main; do
    name=$(node -p "require('./$d/package.json').name")
    version=$(node -p "require('./$d/package.json').version")
    # A preview must not become what everybody gets.
    case "$version" in *-*) tag=next ;; *) tag=latest ;; esac
    if [ "$(npm view "$name@$version" version 2>/dev/null)" = "$version" ]; then
        echo "$name $version is already published"
    else
        (cd "$d" && npm publish --access public --tag "$tag")
    fi
done
