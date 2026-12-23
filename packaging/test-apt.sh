#!/bin/sh
# Installs the packages of a folder with the real apt, first as a file and then
# by name from a source on this computer, and removes them again. Needs root.
# Only for computers that can be thrown away, such as the ones that run the CI.
#
#   packaging/test-apt.sh FOLDER
set -eu

project="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
source=/etc/apt/sources.list.d/stockstar.sources
server=
finish() {
    [ -z "$server" ] || kill "$server"
    rm -rf "$work" "$source"
}
trap finish EXIT
chmod 755 "$work"
cp "$1"/stockstar_*.deb "$work"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$project/Cargo.toml" | head -n 1)"

try() {
    [ "$(command -v stockstar)" = /usr/bin/stockstar ]
    [ "$(stockstar --version)" = "stockstar $version" ]
    STOCKSTAR_DB="$work/test.db" stockstar companies
}

echo "== as a file"
apt-get install --yes "$work/stockstar_$(dpkg --print-architecture).deb"
try
apt-get remove --yes stockstar
[ ! -e /usr/bin/stockstar ]

echo "== by name"
GNUPGHOME="$work/keys"
export GNUPGHOME
mkdir -m 700 "$GNUPGHOME"
gpg --batch --quiet --passphrase '' --quick-generate-key "Only for a test" ed25519 sign never
"$project/packaging/apt.sh" "$work" http://127.0.0.1:8124/latest
# GitHub sends every request for the latest release on to another address.
python3 - "$work" <<'END' &
import functools, http.server, sys

class Handler(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        if self.path.startswith("/latest/"):
            self.send_response(302)
            self.send_header("Location", "http://127.0.0.1:8124/v1/" + self.path[8:])
            self.send_header("Content-Length", "0")
            self.end_headers()
        elif self.path.startswith("/v1/"):
            self.path = self.path[3:]
            super().do_GET()
        else:
            self.send_error(404)

handler = functools.partial(Handler, directory=sys.argv[1])
http.server.ThreadingHTTPServer(("127.0.0.1", 8124), handler).serve_forever()
END
server=$!
sleep 1
cp "$work/stockstar.sources" "$source"
only="-o Dir::Etc::SourceList=/dev/null -o Dir::Etc::SourceParts=$work/parts"
mkdir "$work/parts"
cp "$source" "$work/parts"
# shellcheck disable=SC2086
apt-get update $only
apt-cache policy stockstar | grep -F "127.0.0.1:8124/latest"
apt-get install --yes stockstar
try
apt-get purge --yes stockstar

echo "== with a changed list"
sed -i 's/^Version: ./Version: 9/' "$work/Packages"
rm -rf /var/lib/apt/lists/127.0.0.1*
# shellcheck disable=SC2086
if apt-get update --error-on=any $only; then
    echo "error: apt accepted a list that was changed" >&2
    exit 1
fi
echo "== all good"
