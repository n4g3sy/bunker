<picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/n4g3sy/bunker/baec766197bd3c8cfd6536f0b472d1d4e00ac29d/brand/banners/header-night.svg"><img src="https://raw.githubusercontent.com/n4g3sy/bunker/baec766197bd3c8cfd6536f0b472d1d4e00ac29d/brand/banners/header-day.svg" width="100%" alt="Bunker. One Linux app for your Silo library, live TV and sport."></picture>

Bunker is a native Linux player for your [Silo](https://github.com/Silo-Server/silo-server) server and your IPTV playlists.

**New in 1.0.1:** releases are now signed. Before Bunker installs an update, it checks that the signature comes from Bunker's own key, which isn't kept on GitHub. If the signature is missing or wrong, nothing is installed.

**If you have 1.0.0,** install this version by hand, with the same steps as below. 1.0.0 doesn't see pre-releases, so it won't tell you about this one. Your sign-in, playlists and settings stay.

https://github.com/user-attachments/assets/8d56fb95-d8f8-4206-9749-0c68e1c14620

> [!IMPORTANT]
> **Bunker is only a player.** It doesn't come with films, series, channels or playlists. Bring your own Silo server, your own IPTV playlist, or both.

> [!NOTE]
> **This is a pre-release,** until Bunker has been tested on more graphics cards and distros. Every feature below is built, but Bunker is new, so expect bugs. To report one, open **Settings > About** and press **Report a problem**.

## Install

You need a Wayland desktop and a graphics card with a Vulkan driver. Download the file for your distro from **Assets** at the bottom of this page, then run its command in the folder you saved it to.

| Distro | File | Command |
|:--|:--|:--|
| Arch, CachyOS, EndeavourOS | `bunker-x86_64.pkg.tar.zst` | `sudo pacman -U bunker-x86_64.pkg.tar.zst` |
| Debian 13, Ubuntu 26.04 or later | `bunker-amd64.deb` | `sudo apt install ./bunker-amd64.deb` |
| Fedora | `bunker-x86_64.rpm` | `sudo dnf install ./bunker-x86_64.rpm` |
| Any other, including Ubuntu 24.04 | `bunker.flatpak` | `flatpak install --user bunker.flatpak` |

Bunker is then in your app launcher, like any other app. The first time it opens, it helps you connect your Silo server, add a playlist and pick a theme.

From here on, Bunker tells you when there's an update. Open **Settings > About** and press **Update** to install it. To check this download yourself, see [how releases are signed](https://github.com/n4g3sy/bunker/blob/main/docs/releasing.md#check-a-download-yourself).

To watch trailers inside Bunker, also install `yt-dlp` and `deno`. The Flatpak already has them.

## What's in it

### Films and series

- Your Silo library, with artwork, cast, ratings and hardware decoding
- Trailers inside the app
- Collections, watch history, and a calendar of what's coming out over four weeks
- Requests for titles your server doesn't have, followed from approval to download

### Live TV

- M3U playlists, Xtream logins and your own XMLTV guide
- A guide from yesterday to six days ahead, and a group for your favourites
- Hide the channels you don't watch, and put the rest in the order you like
- Multiview for up to four channels, in seven layouts. It's off until you turn it on, because each channel counts as one stream with your provider

### Sport

- The week's matches for the teams and leagues you follow, with live scores you can hide
- The channels in your playlist that show each match
- Multiview for up to four matches
- Alerts 30, 10 and 5 minutes before a team you follow plays, and when the match starts

### On your desktop

- Picture in Picture, on any monitor. It opens by itself when you minimise Bunker
- Five colour schemes, each dark and light: Bunker, Catppuccin, Tokyo Night, Gruvbox and Rosé Pine
- Backup and restore, for moving to another distro or PC

<table>
<tr>
<td width="50%"><img src="https://raw.githubusercontent.com/n4g3sy/bunker/baec766197bd3c8cfd6536f0b472d1d4e00ac29d/brand/screens/home.webp" width="100%" alt="The Home page"></td>
<td width="50%"><img src="https://raw.githubusercontent.com/n4g3sy/bunker/baec766197bd3c8cfd6536f0b472d1d4e00ac29d/brand/screens/sport-multiview.webp" width="100%" alt="Multiview on the Sport page"></td>
</tr>
</table>

The [project page](https://github.com/n4g3sy/bunker#readme) has more pictures, and help with requests, trailers and ratings.

## What has been tested

**Tested on a real PC,** with Arch Linux and an AMD graphics card: films from a Silo server, live TV from a real provider, multiview with four channels, requests, match alerts, backup and restore, and Picture in Picture across several monitors.

**Tested automatically:** the Arch, Debian, Ubuntu and Fedora packages install and find everything they need, and the Flatpak builds.

**Not tested yet:**

- NVIDIA and Intel graphics cards
- Video playback on a real PC with Debian, Ubuntu, Fedora or the Flatpak
- Updating from inside the app with a real release, since this is the first signed one

**Good to know:**

- HDR films play in standard range.
- On GNOME, you choose yourself whether Picture in Picture stays on top. GNOME also shows match alerts as ordinary notifications.
- Match alerts need Bunker to be open, but it can be minimised.
- Live scores come from ESPN's public scoreboard, which isn't an official service for apps, so they can stop working.

## Credits

Bunker is built on [Rushes](https://github.com/Xeriioo/rushes) by [Xeriioo](https://github.com/Xeriioo), whose Silo client, library and video player are the foundation of this app. Thank you.

It also relies on [Silo](https://github.com/Silo-Server/silo-server), [mpv](https://mpv.io) and [GPUI](https://github.com/zed-industries/gpui). The full list is in [THIRD_PARTY.md](https://github.com/n4g3sy/bunker/blob/main/THIRD_PARTY.md). The films pictured are [Blender open movies](https://studio.blender.org/films/) (CC BY), and the channels, teams, matches and scores are invented.

Bunker is free and open source under the [MIT licence](https://github.com/n4g3sy/bunker/blob/main/LICENSE). It is an independent project, not affiliated with or endorsed by Silo. This product uses the TMDB API but is not endorsed or certified by TMDB.
