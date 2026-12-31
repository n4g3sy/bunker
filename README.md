<picture><source media="(prefers-color-scheme: dark)" srcset="brand/banners/header-night.svg"><img src="brand/banners/header-day.svg" width="100%" alt="Bunker. One Linux app for your Silo library, live TV and sport."></picture>

<p align="center">
<a href="#features"><picture><source media="(prefers-color-scheme: dark)" srcset="brand/buttons/features-night.svg"><img src="brand/buttons/features-day.svg" height="36" alt="Features"></picture></a>
<a href="#install"><picture><source media="(prefers-color-scheme: dark)" srcset="brand/buttons/install-night.svg"><img src="brand/buttons/install-day.svg" height="36" alt="Install"></picture></a>
<a href="#questions"><picture><source media="(prefers-color-scheme: dark)" srcset="brand/buttons/questions-night.svg"><img src="brand/buttons/questions-day.svg" height="36" alt="Questions"></picture></a>
<a href="#credits"><picture><source media="(prefers-color-scheme: dark)" srcset="brand/buttons/credits-night.svg"><img src="brand/buttons/credits-day.svg" height="36" alt="Credits"></picture></a>
</p>

<h3 align="center">A silo goes up. A bunker goes down.</h3>

<p align="center">Bunker is a native Linux player for your <a href="https://github.com/Silo-Server/silo-server">Silo</a> server and your IPTV playlists.<br>
It's written in Rust, plays through mpv, and uses your graphics card instead of a web browser.</p>

<img src="brand/screens/title.webp" width="100%" alt="A film's page: its artwork, poster, description, and buttons to resume or watch the trailer">

<p align="center"><sub>A preview of the new interface. Live TV has it today, and the other pages are on the way.</sub></p>

> [!IMPORTANT]
> **Bunker is only a player.** It doesn't come with films, series, channels or playlists. Bring your own Silo server, your own IPTV playlist, or both.

## Features

<picture><source media="(prefers-color-scheme: dark)" srcset="brand/banners/films-night.svg"><img src="brand/banners/films-day.svg" width="100%" alt="Films and series, from your own Silo server"></picture>

Browse your Silo library with its posters, artwork, ratings and cast, then play it with hardware decoding.

<picture><source media="(prefers-color-scheme: dark)" srcset="brand/banners/live-night.svg"><img src="brand/banners/live-day.svg" width="100%" alt="Live TV, with your playlists and your guide"></picture>

Add an M3U playlist or an Xtream login, and your own XMLTV guide. Channels keep their groups, and the guide shows what's on now and what's next.

<picture><source media="(prefers-color-scheme: dark)" srcset="brand/banners/sport-night.svg"><img src="brand/banners/sport-day.svg" width="100%" alt="Sport: find the channel with your match"></picture>

Pick the teams and leagues you follow. Bunker looks through your channels and shows which ones have the match.

<table>
<tr>
<td width="50%"><img src="brand/screens/films.webp" width="100%" alt="The Movies page: a wall of posters"></td>
<td width="50%"><img src="brand/screens/guide.webp" width="100%" alt="The TV guide: channels down the side and programmes across, with a line at the time now"></td>
</tr>
<tr>
<td align="center">Movies</td>
<td align="center">TV guide</td>
</tr>
</table>

### Progress

Bunker is in active development, and the first release isn't out yet.

| Feature | Status |
|:--|:--|
| Silo library and playback | Working, in testing |
| Live TV: playlists, channels, search and player | Working, in testing |
| Full TV guide and favourite channels | Working, in testing |
| Sport | In progress |
| New interface | Live TV done, other pages in progress |
| Trailers inside the app, through yt-dlp | Working, in testing |
| Watching several channels at once | Planned, and off unless you turn it on |
| Update checker | Planned |
| Packages for all major distros | Planned |

## Install

There are no packages yet, so for now you build Bunker from source. You need:

- a Wayland desktop
- a graphics card with a Vulkan driver, such as `vulkan-radeon` for AMD
- mpv 0.38 or later

On Arch Linux:

```bash
sudo pacman -S --needed base-devel clang cmake git mold rustup wayland-protocols \
  fontconfig freetype2 libglvnd libva libxkbcommon mesa mpv vulkan-icd-loader wayland
git clone https://github.com/n4g3sy/bunker
cd bunker
rustup toolchain install
cargo run --release -p bunker
```

When it opens, enter your Silo server's address and sign in. Then open Live TV to add a playlist.

## Questions

**Does Bunker include any channels or films?**<br>
No, and it never will. It plays what you already have.

**Do I need a Silo server?**<br>
For films and series, yes. Live TV only needs a playlist.

**Which graphics cards work?**<br>
AMD is what Bunker is tested on. NVIDIA hasn't been tried yet. HDR films play in standard range.

**Where are my logins kept?**<br>
On your computer. Your Silo login goes in your desktop's keyring. Playlists are kept in a file only your user account can read.

**How do I report a bug?**<br>
[Open an issue](https://github.com/n4g3sy/bunker/issues) with your distro, desktop and graphics card. Leave out playlist links, because they often contain your password.

## Credits

**Bunker is built on [Rushes](https://github.com/Xeriioo/rushes) by [Xeriioo](https://github.com/Xeriioo).** Its Silo client, library and video player are the foundation of this app. Thank you.

It also relies on [Silo](https://github.com/Silo-Server/silo-server), [mpv](https://mpv.io) and [GPUI](https://github.com/zed-industries/gpui). The films pictured are [Blender open movies](https://studio.blender.org/films/) (CC BY), and the channels are invented. [THIRD_PARTY.md](THIRD_PARTY.md) has the full list.

Bunker is free and open source under the [MIT licence](LICENSE).

<sub>Bunker is an independent project, not affiliated with or endorsed by Silo.<br>This product uses the TMDB API but is not endorsed or certified by TMDB.</sub>
