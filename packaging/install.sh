#!/bin/sh
# Puts what was built where a package keeps it: `packaging/install.sh <bunker> <destination>`, the prefix included.
set -eu
bin=$1 to=$2 id=io.github.n4g3sy.Bunker
cd "$(dirname "$0")/.."
install -Dm755 "$bin" "$to/bin/bunker"
install -Dm644 "data/$id.desktop" -t "$to/share/applications/"
install -Dm644 "data/$id.svg" -t "$to/share/icons/hicolor/scalable/apps/"
install -Dm644 "data/$id.metainfo.xml" -t "$to/share/metainfo/"
install -Dm644 LICENSE THIRD_PARTY.md crates/ui/fonts/OFL.txt vendor/LICENSE-APACHE -t "$to/share/licenses/bunker/"
