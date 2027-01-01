The first release of Bunker, a native Linux player for your Silo server and your IPTV playlists.

- Your Silo library, with trailers, ratings, collections, a calendar and requests
- Live TV from M3U playlists and Xtream logins, with a full guide and favourite channels
- Sport, with live scores and the channels that show your match
- Playback through mpv, with hardware decoding

Bunker is only a player. It comes with no films, series, channels or playlists.

## Install

You need a Wayland desktop and a graphics card with a Vulkan driver.

| System | File | Command, from the folder it is in |
|:--|:--|:--|
| Arch, CachyOS, EndeavourOS | `bunker-x86_64.pkg.tar.zst` | `sudo pacman -U bunker-x86_64.pkg.tar.zst` |
| Debian 13, Ubuntu 26.04 and later | `bunker-amd64.deb` | `sudo apt install ./bunker-amd64.deb` |
| Fedora | `bunker-x86_64.rpm` | `sudo dnf install ./bunker-x86_64.rpm` |
| Any other distro | `bunker.flatpak` | `flatpak install --user bunker.flatpak` |

Bunker is then in your app launcher, like any other app.

To update, open Settings, About and press **Update** when Bunker says there is a new version. Installing the new file the same way also works.
