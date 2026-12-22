#!/bin/sh
# Installs Touchdown for this user, without sudo:
#   curl -fsSL https://github.com/deepvariance/touchdown/releases/latest/download/install.sh | bash
#
# TOUCHDOWN_VERSION   a version such as 0.1.0 instead of the latest
# TOUCHDOWN_BIN       folder to install to (default ~/.local/bin)
# TOUCHDOWN_NO_PATH   set to 1 to leave your shell settings alone
# TOUCHDOWN_URL       folder with the downloads, for mirrors
set -eu

fail() { echo "touchdown: $1" >&2; exit 1; }

main() {
    # The release fills this in, so the script always belongs to the repository that built it.
    repo="@REPO@"
    case "$(uname -s)-$(uname -m)" in
        Darwin-arm64) target=darwin-arm64 ;;
        Darwin-x86_64)
            target=darwin-x64
            # An Intel shell on Apple silicon should still get the native program.
            [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ] && target=darwin-arm64 ;;
        Linux-x86_64) target=linux-x64 ;;
        Linux-aarch64 | Linux-arm64) target=linux-arm64 ;;
        *) fail "this system is not supported yet" ;;
    esac
    if [ -n "${TOUCHDOWN_URL:-}" ]; then url=$TOUCHDOWN_URL
    else
        case "$repo" in @*) fail "this copy is not from a release; build from source instead (see README.md)" ;; esac
        if [ -n "${TOUCHDOWN_VERSION:-}" ]; then url="https://github.com/$repo/releases/download/v${TOUCHDOWN_VERSION#v}"
        else url="https://github.com/$repo/releases/latest/download"; fi
    fi
    file="touchdown-$target.tar.gz"
    dir="${TOUCHDOWN_BIN:-$HOME/.local/bin}"
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    echo "Downloading Touchdown for $target"
    get() { curl -fsSL --proto '=https,file' --proto-redir '=https' "$url/$1" -o "$tmp/$1" || fail "could not download $url/$1"; }
    get "$file"
    get "$file.sha256"
    if command -v shasum >/dev/null; then sum="shasum -a 256"; else sum=sha256sum; fi
    (cd "$tmp" && $sum -c "$file.sha256" >/dev/null 2>&1) || fail "the download is damaged; nothing was installed"
    tar -xzf "$tmp/$file" -C "$tmp" touchdown
    mkdir -p "$dir"
    # Moved into place in one step, so a running copy is never half replaced.
    mv "$tmp/touchdown" "$dir/.touchdown.new"
    mv -f "$dir/.touchdown.new" "$dir/touchdown"
    echo "Installed $("$dir/touchdown" --version) in $dir"

    case ":$PATH:" in
        *":$dir:"*) echo; echo "Start with:  touchdown"; return ;;
    esac
    line="export PATH=\"$dir:\$PATH\""
    case "$(basename "${SHELL:-sh}")" in
        zsh) rc="${ZDOTDIR:-$HOME}/.zshrc" ;;
        bash) if [ "$(uname -s)" = Darwin ]; then rc="$HOME/.bash_profile"; else rc="$HOME/.bashrc"; fi ;;
        fish) rc="${XDG_CONFIG_HOME:-$HOME/.config}/fish/config.fish"; line="fish_add_path \"$dir\"" ;;
        *) rc="$HOME/.profile" ;;
    esac
    echo
    if [ "${TOUCHDOWN_NO_PATH:-0}" = 1 ]; then
        echo "Add this to your shell settings:"
    else
        if ! grep -qsF "$line" "$rc"; then
            mkdir -p "$(dirname "$rc")"
            printf '\n# Touchdown\n%s\n' "$line" >> "$rc"
            echo "Added $dir to your PATH in $rc"
        fi
        echo "Open a new terminal, or run this once here:"
    fi
    echo "  $line"
    echo
    echo "Start with:  touchdown"
}

main
