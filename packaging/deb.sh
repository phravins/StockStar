#!/bin/sh
# Makes the package for Debian, Ubuntu and their relatives.
#
#   packaging/deb.sh PROGRAM ARCHITECTURE LICENSES FOLDER
#
# ARCHITECTURE is amd64 or arm64, and LICENSES the output of scripts/licenses.py.
# Writes FOLDER/stockstar_ARCHITECTURE.deb.
set -eu

[ $# -eq 4 ] || { echo "usage: $0 PROGRAM ARCHITECTURE LICENSES FOLDER" >&2; exit 2; }
program=$1 architecture=$2 licenses=$3 folder=$4
project="$(cd "$(dirname "$0")/.." && pwd)"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$project/Cargo.toml" | head -n 1)"
root="$(mktemp -d)"
trap 'rm -rf "$root"' EXIT
chmod 755 "$root"

install -D -m 755 "$program" "$root/usr/bin/stockstar"
documents="$root/usr/share/doc/stockstar"
install -d -m 755 "$documents"
{
    cat "$project/LICENSE"
    echo
    cat "$licenses"
} >"$documents/copyright"
chmod 644 "$documents/copyright"

install -d -m 755 "$root/DEBIAN"
cat >"$root/DEBIAN/control" <<END
Package: stockstar
Version: $version
Architecture: $architecture
Maintainer: phravins <phravins@users.noreply.github.com>
Installed-Size: $(du -sk "$root/usr" | cut -f 1)
Depends: ca-certificates
Suggests: xdg-utils
Section: utils
Priority: optional
Homepage: https://github.com/phravins/StockStar
Description: prices, results and ratings of listed companies in the terminal
 StockStar shows the daily prices and the results of companies that are listed
 in India (NSE and BSE) and in the United States. It rates companies in India
 from 1 to 5 stars and writes a PDF, an Excel file and CSV files about each
 company. It needs no account and no API key.
END
(cd "$root" && find usr -type f -exec md5sum {} +) >"$root/DEBIAN/md5sums"
chmod 644 "$root/DEBIAN/control" "$root/DEBIAN/md5sums"

mkdir -p "$folder"
# Older systems cannot read the newest compression.
dpkg-deb --root-owner-group -Zxz --build "$root" "$folder/stockstar_$architecture.deb"
