<picture><source media="(prefers-color-scheme: dark)" srcset="brand/banners/header-night.svg"><img src="brand/banners/header-day.svg" width="100%" alt="Bunker. One Linux app for your Silo library, live TV and sport."></picture>

<p align="center">
<a href="#features"><picture><source media="(prefers-color-scheme: dark)" srcset="brand/buttons/features-night.svg"><img src="brand/buttons/features-day.svg" height="36" alt="Features"></picture></a>
<a href="#install"><picture><source media="(prefers-color-scheme: dark)" srcset="brand/buttons/install-night.svg"><img src="brand/buttons/install-day.svg" height="36" alt="Install"></picture></a>
<a href="#setup"><picture><source media="(prefers-color-scheme: dark)" srcset="brand/buttons/setup-night.svg"><img src="brand/buttons/setup-day.svg" height="36" alt="Setup"></picture></a>
<a href="#questions"><picture><source media="(prefers-color-scheme: dark)" srcset="brand/buttons/questions-night.svg"><img src="brand/buttons/questions-day.svg" height="36" alt="Questions"></picture></a>
<a href="#credits"><picture><source media="(prefers-color-scheme: dark)" srcset="brand/buttons/credits-night.svg"><img src="brand/buttons/credits-day.svg" height="36" alt="Credits"></picture></a>
</p>

<h3 align="center">A silo goes up. A bunker goes down.</h3>

<p align="center">Bunker is a native Linux player for your <a href="https://github.com/Silo-Server/silo-server">Silo</a> server and your IPTV playlists.<br>
It's written in Rust, plays through mpv, and uses your graphics card instead of a web browser.</p>

<img src="brand/screens/home.webp" width="100%" alt="Bunker's Home page: a featured film, what's on live TV now, films to continue and recent additions">

> [!IMPORTANT]
> **Bunker is only a player.** It doesn't come with films, series, channels or playlists. Bring your own Silo server, your own IPTV playlist, or both.

## Features

<picture><source media="(prefers-color-scheme: dark)" srcset="brand/banners/films-night.svg"><img src="brand/banners/films-day.svg" width="100%" alt="Films and series, from your own Silo server"></picture>

Browse your Silo library with its posters, artwork and cast, then play it with hardware decoding. Home picks up where you left off.

- **Title pages** have the trailer, ratings, and a cast you can open to see what else they're in.
- **Requests** ask your server for something it doesn't have, then follow it from approval to download.
- **Calendar** shows what's coming out over four weeks. Collections and History have pages of their own.
- **Movies, Shows and Anime** appear only when your server has a library for them. You choose which library fills each one.

<picture><source media="(prefers-color-scheme: dark)" srcset="brand/banners/live-night.svg"><img src="brand/banners/live-day.svg" width="100%" alt="Live TV, with your playlists and your guide"></picture>

Add an M3U playlist or an Xtream login, and your own XMLTV guide. Channels keep their groups, and your favourites get a group of their own. Got a playlist with thousands of channels? Hide everything, switch on the categories you watch, and keep only the best quality of each channel.

The guide runs from yesterday to six days ahead, and works with the mouse or the keyboard.

<picture><source media="(prefers-color-scheme: dark)" srcset="brand/banners/sport-night.svg"><img src="brand/banners/sport-day.svg" width="100%" alt="Sport: find the channel with your match"></picture>

Follow your teams and leagues to see their matches for the week, with live scores you can hide. Bunker looks through your channels, shows which ones have the match and how sure it is, and opens the one you pick.

<table>
<tr>
<td width="50%"><img src="brand/screens/films.webp" width="100%" alt="The Movies page: a wall of posters, with filters for genre and year"></td>
<td width="50%"><img src="brand/screens/guide.webp" width="100%" alt="The TV guide: channels down the side and programmes across, with a line at the time now"></td>
</tr>
<tr>
<td align="center">Movies</td>
<td align="center">TV guide</td>
</tr>
<tr>
<td width="50%"><img src="brand/screens/title.webp" width="100%" alt="A film's page: its artwork, poster, description, and buttons to resume or watch the trailer"></td>
<td width="50%"><img src="brand/screens/sport.webp" width="100%" alt="The Sport page: live matches with their scores, and the channel showing the one selected"></td>
</tr>
<tr>
<td align="center">A title</td>
<td align="center">Sport</td>
</tr>
</table>

### Progress

Bunker is in active development, so expect bugs.

| Feature | Status |
|:--|:--|
| Silo library and playback | Working, in testing |
| Live TV, full guide and favourite channels | Working, in testing |
| Sport, followed teams and live scores | Working, in testing |
| Requests | Working, in testing |
| Trailers inside the app | Working, in testing |
| Calendar, Collections and History | Working, in testing |
| Updates from inside the app | Working, in testing |
| Packages for Arch, Debian, Ubuntu and Fedora, and a Flatpak | Working, in testing |
| Watching several channels at once | Planned, and off unless you turn it on |

## Install

Bunker needs a Wayland desktop and a graphics card with a Vulkan driver. Download the file for your distro, then run its command in the folder you saved it to.

| Distro | Download | Command |
|:--|:--|:--|
| Arch, CachyOS, EndeavourOS | [bunker-x86_64.pkg.tar.zst](https://github.com/n4g3sy/bunker/releases/latest/download/bunker-x86_64.pkg.tar.zst) | `sudo pacman -U bunker-x86_64.pkg.tar.zst` |
| Debian 13, Ubuntu 26.04 or later | [bunker-amd64.deb](https://github.com/n4g3sy/bunker/releases/latest/download/bunker-amd64.deb) | `sudo apt install ./bunker-amd64.deb` |
| Fedora | [bunker-x86_64.rpm](https://github.com/n4g3sy/bunker/releases/latest/download/bunker-x86_64.rpm) | `sudo dnf install ./bunker-x86_64.rpm` |
| Any other, including Ubuntu 24.04 | [bunker.flatpak](https://github.com/n4g3sy/bunker/releases/latest/download/bunker.flatpak) | `flatpak install --user bunker.flatpak` |

When it opens, enter your Silo server's address and sign in. Then open Live TV to add a playlist.

<details>
<summary><b>Build from source</b></summary>
<br>

You need mpv 0.38 or later. On Arch Linux:

```bash
sudo pacman -S --needed base-devel clang cmake git mold rustup wayland-protocols \
  fontconfig freetype2 libglvnd libva libxkbcommon mesa mpv vulkan-icd-loader wayland
git clone https://github.com/n4g3sy/bunker
cd bunker
rustup toolchain install
cargo run --release -p bunker
```

</details>

### Updates

Bunker looks for a new version when it opens, then once a day, and puts a dot on **Settings** when there is one. To install it, open **Settings > About** and press **Update**. You can turn the check off there.

- **Arch, Debian, Ubuntu and Fedora:** your package manager installs the update, after asking for your password.
- **Flatpak:** the update opens in your desktop's software app, where you finish it.
- **Built from source:** the button opens the release page.

## Setup

Everything here is optional. Your library and channels work without it.

### Requests

<img src="brand/screens/requests.webp" width="100%" alt="The Requests page: films to ask for, one request downloading at 56 percent, and another waiting for approval">

Requests go from Bunker to Silo, and Silo passes them to Sonarr, Radarr or an app that works like them, such as HolyArrs. Whoever runs the Silo server sets this up once:

1. In Silo, open **Admin > Requests > Settings** and turn on **Allow requests**.
2. Install Silo's requests plugin for Sonarr and Radarr.
3. Add your Sonarr and Radarr servers to the plugin, each with its address and API key.

After that, anyone on the server can use it:

1. Open **Requests** in Bunker, search for a film or series, and ask for it.
2. An admin approves it on Silo's Requests page.
3. Bunker shows the download's progress, and the title joins your library when it's ready.

<details>
<summary><b>Using HolyArrs</b></summary>
<br>

Add HolyArrs to the plugin twice, once for each type of library:

| Add it as | Address | API key |
|:--|:--|:--|
| Sonarr | `http://holyarrs:6262/sonarr` | Its Shows key |
| Radarr | `http://holyarrs:6262/radarr` | Its Movies key |

`holyarrs` is the container's name, so Silo and HolyArrs need to share a Docker network. Change it if yours has another name.

</details>

HolyArrs is the only one tested with Bunker so far.

### Trailers inside the app

Trailers come from YouTube. To watch them in Bunker, install [yt-dlp](https://github.com/yt-dlp/yt-dlp) and [Deno](https://deno.com). The Flatpak already includes them. On Arch Linux:

```bash
sudo pacman -S --needed yt-dlp deno
```

Without them, the **Trailer** button opens your web browser.

YouTube sometimes refuses to play a trailer without a sign-in. If that happens:

1. Sign in to YouTube in your web browser.
2. In Bunker, open **Settings > Playback > Trailers** and choose that browser under **YouTube sign-in**.
3. For Chrome, Chromium, Brave, Edge or another browser based on them, also install `python-secretstorage`.

This is off until you choose a browser, and it's used only when YouTube refuses.

> [!WARNING]
> The sign-in lets yt-dlp read all of that browser's cookies on your computer. Bunker doesn't read or keep them. YouTube may restrict an account used this way, so a spare account is safer.

### Rotten Tomatoes scores

These come from your Silo server:

1. Install the [MDBList plugin](https://github.com/Silo-Server/silo-plugin-metadata-mdblist) in Silo.
2. In each library's metadata providers, put MDBList below TMDB.
3. Still in Silo, turn the scores on in **Settings > Library & Metadata > Ratings**.

## Questions

**Does Bunker include any channels or films?**<br>
No, and it never will. It plays what you already have.

**Do I need a Silo server?**<br>
For films and series, yes. Live TV only needs a playlist.

**Where do live scores come from?**<br>
From ESPN's public scoreboard, which isn't an official service for apps. If it changes, scores can stop until Bunker is updated.

**Which graphics cards work?**<br>
AMD is what Bunker is tested on. NVIDIA hasn't been tried yet. HDR films play in standard range.

**Where are my logins kept?**<br>
On your computer. Your Silo login goes in your desktop's keyring. Playlists are kept in a file only your user account can read.

**How do I report a bug?**<br>
[Open an issue](https://github.com/n4g3sy/bunker/issues) with your distro, desktop and graphics card. Leave out playlist links, because they often contain your password.

## Credits

**Bunker is built on [Rushes](https://github.com/Xeriioo/rushes) by [Xeriioo](https://github.com/Xeriioo).** Its Silo client, library and video player are the foundation of this app. Thank you.

It also relies on [Silo](https://github.com/Silo-Server/silo-server), [mpv](https://mpv.io) and [GPUI](https://github.com/zed-industries/gpui). The films pictured are [Blender open movies](https://studio.blender.org/films/) (CC BY), and the channels, teams and scores are invented. [THIRD_PARTY.md](THIRD_PARTY.md) has the full list.

Bunker is free and open source under the [MIT licence](LICENSE).

<sub>Bunker is an independent project, not affiliated with or endorsed by Silo.<br>This product uses the TMDB API but is not endorsed or certified by TMDB.</sub>
