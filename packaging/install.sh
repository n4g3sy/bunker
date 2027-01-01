#!/bin/sh
# Puts what was built where a package keeps it: `packaging/install.sh <bunker> <destination>`, the prefix included.
# With `update` after that, also what lets Bunker update itself through the package manager.
set -eu
bin=$1 to=$2 id=io.github.n4g3sy.Bunker
cd "$(dirname "$0")/.."
install -Dm755 "$bin" "$to/bin/bunker"
install -Dm644 "data/$id.desktop" -t "$to/share/applications/"
install -Dm644 "data/$id.svg" -t "$to/share/icons/hicolor/scalable/apps/"
# For the launchers that do not draw SVG.
for size in 48 64 128 256 512; do
  install -Dm644 "brand/logo/bunker-app-icon-$size.png" "$to/share/icons/hicolor/${size}x$size/apps/$id.png"
done
install -Dm644 "data/$id.metainfo.xml" -t "$to/share/metainfo/"
install -Dm644 LICENSE THIRD_PARTY.md crates/ui/fonts/OFL.txt vendor/LICENSE-APACHE -t "$to/share/licenses/bunker/"
# Who signs the releases. Without it, no update could be checked: there is no package either.
install -Dm644 packaging/update/signers -t "$to/lib/bunker/"
if [ "${3-}" = update ]; then
  install -Dm755 packaging/update/update -t "$to/lib/bunker/"
  install -Dm644 "packaging/update/$id.policy" -t "$to/share/polkit-1/actions/"
fi
