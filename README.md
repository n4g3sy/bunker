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

https://github.com/user-attachments/assets/8d56fb95-d8f8-4206-9749-0c68e1c14620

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

<table>
<tr>
<td width="50%"><img src="brand/screens/player.webp" width="100%" alt="A film playing, with the controls along the bottom"></td>
<td width="50%"><img src="brand/screens/title.webp" width="100%" alt="A film's page: its artwork, poster, description, and buttons to resume or watch the trailer"></td>
</tr>
<tr>
<td align="center">Player</td>
<td align="center">Title page</td>
</tr>
<tr>
<td width="50%"><img src="brand/screens/films.webp" width="100%" alt="The Movies page: a wall of posters, with filters for genre and year"></td>
<td width="50%"><img src="brand/screens/collections.webp" width="100%" alt="The Collections page: collections from the Silo server, and one made from the library"></td>
</tr>
<tr>
<td align="center">Movies</td>
<td align="center">Collections</td>
</tr>
<tr>
<td width="50%"><img src="brand/screens/calendar.webp" width="100%" alt="The Calendar page: four weeks of release dates with posters"></td>
<td width="50%"><img src="brand/screens/requests.webp" width="100%" alt="The Requests page: films to ask for, one request downloading, and another waiting for approval"></td>
</tr>
<tr>
<td align="center">Calendar</td>
<td align="center">Requests</td>
</tr>
</table>

<picture><source media="(prefers-color-scheme: dark)" srcset="brand/banners/live-night.svg"><img src="brand/banners/live-day.svg" width="100%" alt="Live TV, with your playlists and your guide"></picture>

Add an M3U playlist or an Xtream login, and your own XMLTV guide. Channels keep their groups, and your favourites get a group of their own. The guide runs from yesterday to six days ahead, and works with the mouse or the keyboard.

<table>
<tr>
<td width="50%"><img src="brand/screens/channels.webp" width="100%" alt="The Live TV page: groups on the left, and a card for each channel with what's on now"></td>
<td width="50%"><img src="brand/screens/guide.webp" width="100%" alt="The TV guide: channels down the side and programmes across, with a line at the time now"></td>
</tr>
<tr>
<td align="center">Channels</td>
<td align="center">TV guide</td>
</tr>
</table>

#### Keep only the channels you watch

Got a playlist with thousands of channels? Hide everything, switch on the categories you want, and keep only the best quality of each channel. Then drag categories, channels and favourites into the order you like.

<img src="brand/screens/choose.webp" width="100%" alt="The Choose channels window: eight categories with switches, three of them off, and 1,612 of 2,086 channels shown">

#### Multiview

Watch up to four channels at once, in seven layouts, with the sound of the one you choose. It's off until you turn it on, because each channel counts as one stream with your provider.

<img src="brand/screens/multiview.webp" width="100%" alt="Multiview with four channels in a grid, each showing a different film">

<picture><source media="(prefers-color-scheme: dark)" srcset="brand/banners/sport-night.svg"><img src="brand/banners/sport-day.svg" width="100%" alt="Sport: find the channel with your match"></picture>

Follow your teams and leagues to see their matches for the week, with live scores you can hide. Bunker looks through your channels, shows which ones have the match and how sure it is, and opens the one you pick.

Several matches at once? **Multiview** is on this page too, for up to four. Pick a match from the list, or drag it to where you want it.

<table>
<tr>
<td width="50%"><img src="brand/screens/sport.webp" width="100%" alt="The Sport page: live matches with their scores, later matches, and the channel showing the one selected"></td>
<td width="50%"><img src="brand/screens/sport-multiview.webp" width="100%" alt="Multiview on the Sport page: one large match, two smaller ones, and the list of today's matches"></td>
</tr>
<tr>
<td align="center">Matches</td>
<td align="center">Multiview</td>
</tr>
</table>

#### Match alerts

Bunker tells you 30, 10 and 5 minutes before a team you follow plays, and again when the match starts. The alert appears over whatever you're watching. Switch off any of them in **Settings > Notifications**. They need Bunker to be open, but it can be minimised.

<img src="brand/screens/alert.webp" width="100%" alt="A film playing full screen, with a match alert in the corner: Brackwater v Stonebridge, 9 minutes to go">

### On your desktop

**Picture in Picture** keeps a film or channel playing in a small window over your other apps. Press <kbd>V</kbd>, or minimise Bunker and it opens by itself. Drag it wherever you like, on any monitor, and resize it from its edges. On GNOME, you choose yourself whether it stays on top.

<img src="brand/screens/pip.webp" width="100%" alt="A film playing in a small window in the corner, with its own controls, over the Movies page">

**Five colour schemes:** Bunker's own, Catppuccin, Tokyo Night, Gruvbox and Rosé Pine. Each has a dark and a light side, and **Auto** follows your desktop.

<img src="brand/screens/themes.webp" width="100%" alt="Bunker's Home page in four themes: Catppuccin, Gruvbox, Tokyo Night, and the light side of Rosé Pine">

## Install

Bunker needs a Wayland desktop and a graphics card with a Vulkan driver. Download the file for your distro, then run its command in the folder you saved it to.

Version 1.0.3 is a pre-release. It's tested on Arch with an AMD graphics card, but not yet on NVIDIA, Intel or a real PC with the other distros.

| Distro | Download | Command |
|:--|:--|:--|
| Arch, CachyOS, EndeavourOS | [bunker-x86_64.pkg.tar.zst](https://github.com/n4g3sy/bunker/releases/download/v1.0.3/bunker-x86_64.pkg.tar.zst) | `sudo pacman -U bunker-x86_64.pkg.tar.zst` |
| Debian 13, Ubuntu 26.04 or later | [bunker-amd64.deb](https://github.com/n4g3sy/bunker/releases/download/v1.0.3/bunker-amd64.deb) | `sudo apt install ./bunker-amd64.deb` |
| Fedora | [bunker-x86_64.rpm](https://github.com/n4g3sy/bunker/releases/download/v1.0.3/bunker-x86_64.rpm) | `sudo dnf install ./bunker-x86_64.rpm` |
| Any other, including Ubuntu 24.04 | [bunker.flatpak](https://github.com/n4g3sy/bunker/releases/download/v1.0.3/bunker.flatpak) | `flatpak install --user bunker.flatpak` |

**On 64-bit ARM (ARM64)**, use these instead. They haven't been tried on a real ARM device yet, so [tell us how Bunker runs](https://github.com/n4g3sy/bunker/issues) on yours.

| Distro | Download | Command |
|:--|:--|:--|
| Debian 13, Ubuntu 26.04 or later | [bunker-arm64.deb](https://github.com/n4g3sy/bunker/releases/download/v1.0.3/bunker-arm64.deb) | `sudo apt install ./bunker-arm64.deb` |
| Fedora | [bunker-aarch64.rpm](https://github.com/n4g3sy/bunker/releases/download/v1.0.3/bunker-aarch64.rpm) | `sudo dnf install ./bunker-aarch64.rpm` |
| Any other, including Ubuntu 24.04 | [bunker-aarch64.flatpak](https://github.com/n4g3sy/bunker/releases/download/v1.0.3/bunker-aarch64.flatpak) | `flatpak install --user bunker-aarch64.flatpak` |

The first time it opens, Bunker helps you connect your Silo server, add a playlist and pick a theme. You can skip any step.

<img src="brand/screens/setup.webp" width="100%" alt="The last step of the first setup, where you pick a colour scheme and see it in a preview">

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

Bunker installs an update only if it's [signed with Bunker's own key](docs/releasing.md), which isn't kept on GitHub. If you have 1.0.0, install the newest version by hand once: 1.0.0 doesn't check signatures, and won't tell you about pre-releases.

## Setup

Everything here is optional. Your library and channels work without it.

### Requests

Ask for a film or series in Bunker, and Silo passes it to Sonarr, Radarr or an app that works like them, such as HolyArrs. Whoever runs the Silo server turns this on once: [how to set up requests](docs/more-from-silo.md#requests).

After that, anyone on the server can use it:

1. Open **Requests** in Bunker, search for a film or series, and ask for it.
2. An admin approves it on Silo's Requests page.
3. Bunker shows the download's progress, and the title joins your library when it's ready.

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

These come from your Silo server, through its MDBList plugin. Whoever runs the server turns them on once: [how to set up the scores](docs/more-from-silo.md#rotten-tomatoes-scores).

### Backup and restore

Moving to another distro or PC? **Settings > Servers and playlists > Back up** saves your setup to one file: playlists, favourites, hidden channels and their order, followed teams, theme and settings. On the new system, choose **Used Bunker before?** on the first screen and pick the file.

Your Silo sign-in is never in the file, so you sign in again once. Playlist links and passwords are in it unless you switch them off.

> [!WARNING]
> A backup with playlist links and passwords is plain text. Anyone who opens it can use your playlists, so keep it private.

### Starting over

**Settings > Servers and playlists** is where you change or remove your Silo server and playlists. **Start over** at the bottom removes your sign-in, playlists, followed teams and settings from your computer, then runs the first setup again. Your Silo server and video files aren't touched.

## Questions

**Is it finished?**<br>
Every feature on this page is built, but Bunker is new and still being tested, so expect bugs.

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
In Bunker, open **Settings > About** and press **Report a problem**. It opens a form on GitHub with your version, distro, desktop and graphics card filled in, and nothing is posted until you submit it. If Bunker won't open, [fill in the form yourself](https://github.com/n4g3sy/bunker/issues/new/choose). Leave out playlist links, because they often contain your password.

## Credits

**Bunker is built on [Rushes](https://github.com/Xeriioo/rushes) by [Xeriioo](https://github.com/Xeriioo).** Its Silo client, library and video player are the foundation of this app. Thank you.

It also relies on [Silo](https://github.com/Silo-Server/silo-server), [mpv](https://mpv.io) and [GPUI](https://github.com/zed-industries/gpui). The films pictured are [Blender open movies](https://studio.blender.org/films/) (CC BY), and the channels, teams, matches and scores are invented. [THIRD_PARTY.md](THIRD_PARTY.md) has the full list.

Bunker is free and open source under the [MIT licence](LICENSE).

<sub>Bunker is an independent project, not affiliated with or endorsed by Silo.<br>This product uses the TMDB API but is not endorsed or certified by TMDB.</sub>
