#!/bin/sh
# Installs StockStar on Linux and macOS for the current user, or updates it.
#
#   curl -fsSL https://raw.githubusercontent.com/phravins/StockStar/main/install.sh | sh
#
# It downloads the latest release from GitHub, compares its SHA-256 checksum,
# and puts the program into ~/.local/bin. No administrator rights are needed.
# STOCKSTAR_TO chooses another folder, and STOCKSTAR_FROM another source.
set -eu

fail() {
    echo "error: $1" >&2
    exit 1
}

download() {
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL --retry 3 -o "$2" "$1"
    elif command -v wget >/dev/null 2>&1; then
        wget -q -O "$2" "$1"
    else
        fail "curl or wget is needed"
    fi || fail "cannot download $1
If a new version has just come out, the program for your system may follow a little later. Then try again."
}

checksum() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1"
    else
        shasum -a 256 "$1"
    fi | cut -d ' ' -f 1
}

# Lets new terminals find the program.
add_to_path() {
    # The profile must hold $PATH itself, not its value of today.
    # shellcheck disable=SC2016
    line='export PATH="'"$1"':$PATH"'
    case "${SHELL:-}" in
        */zsh) profile="${ZDOTDIR:-$HOME}/.zshrc" ;;
        */bash) if [ "$2" = macos ]; then profile="$HOME/.bash_profile"; else profile="$HOME/.bashrc"; fi ;;
        */fish)
            echo "Run this once so that your terminal finds it: fish_add_path $1"
            return
            ;;
        *) profile="$HOME/.profile" ;;
    esac
    if ! grep -qsF "$line" "$profile"; then
        printf '\n# Added by the StockStar installer\n%s\n' "$line" >>"$profile"
        echo "Added $1 to your PATH in $profile"
    fi
    echo "Open a new terminal, or run this in the current one:"
    echo "  $line"
}

main() {
    from="${STOCKSTAR_FROM:-https://github.com/phravins/StockStar/releases/latest/download}"
    to="${STOCKSTAR_TO:-$HOME/.local/bin}"

    case "$(uname -s)" in
        Linux) system=linux ;;
        Darwin) system=macos ;;
        *) fail "this installer is for Linux and macOS; on Windows use install.ps1" ;;
    esac
    case "$(uname -m)" in
        x86_64 | amd64) processor=x86_64 ;;
        arm64 | aarch64) processor=aarch64 ;;
        *) fail "there is no ready-made program for $(uname -m); see docs/install.md to build it" ;;
    esac
    # A terminal under Rosetta says x86_64 on a Mac with an Apple chip.
    if [ "$system" = macos ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ]; then
        processor=aarch64
    fi

    file="stockstar-$system-$processor.tar.gz"
    work="$(mktemp -d)"
    trap 'rm -rf "$work"' EXIT
    echo "Downloading $file"
    download "$from/$file" "$work/$file"
    download "$from/SHA256SUMS" "$work/SHA256SUMS"
    expected="$(awk -v file="$file" '$2 == file { print $1 }' "$work/SHA256SUMS")"
    [ -n "$expected" ] || fail "the list of checksums does not name $file"
    [ "$(checksum "$work/$file")" = "$expected" ] || fail "the checksum of $file is wrong; nothing was installed"

    tar -xzf "$work/$file" -C "$work"
    mkdir -p "$to"
    # Moving works also while an older version is running.
    cp "$work/stockstar" "$to/stockstar.new"
    chmod 755 "$to/stockstar.new"
    mv "$to/stockstar.new" "$to/stockstar"
    echo "Installed $("$to/stockstar" --version) in $to"

    case ":$PATH:" in
        *":$to:"*) ;;
        *) add_to_path "$to" "$system" ;;
    esac
    echo "Try it: stockstar search tata steel"
}

# All of the script has to arrive before any of it runs.
main
