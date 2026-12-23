#!/bin/sh
# Makes the lists that turn a folder with packages into a source for apt, so
# that `sudo apt install stockstar` finds them.
#
#   packaging/apt.sh FOLDER ADDRESS
#
# ADDRESS is where the files of FOLDER will be. Everything is signed with the
# only secret key that gpg has. Writes Packages, Release, InRelease and
# stockstar.sources, the file that people add to their system, into FOLDER.
set -eu

[ $# -eq 2 ] || { echo "usage: $0 FOLDER ADDRESS" >&2; exit 2; }
cd "$1"
address=$2
key="$(gpg --batch --list-secret-keys --with-colons | awk -F: '$1 == "fpr" { print $10; exit }')"
[ -n "$key" ] || { echo "error: gpg has no secret key" >&2; exit 1; }

apt-ftparchive packages . | sed 's|^Filename: \./|Filename: |' >Packages
# Written elsewhere first, or it would list itself.
release="$(mktemp)"
trap 'rm -f "$release"' EXIT
rm -f Release InRelease
apt-ftparchive \
    -o APT::FTPArchive::Release::Origin=StockStar \
    -o APT::FTPArchive::Release::Label=StockStar \
    -o APT::FTPArchive::Release::Suite=stable \
    -o "APT::FTPArchive::Release::Architectures=amd64 arm64" \
    -o APT::FTPArchive::Release::Patterns::=Packages \
    release . >"$release"
install -m 644 "$release" Release
gpg --batch --yes --local-user "$key" --clearsign --output InRelease Release

{
    echo "Types: deb"
    echo "URIs: $address"
    echo "Suites: /"
    echo "Signed-By:"
    gpg --batch --armor --export "$key" | sed 's/^$/./; s/^/ /'
} >stockstar.sources
