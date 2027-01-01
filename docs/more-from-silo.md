# Get more from Silo

Bunker shows two extras when your Silo server has them: Rotten Tomatoes scores, and requests for films and series you don't have yet.

Both are set up once, on the Silo server, by whoever runs it. If that isn't you, send them this page. Nothing needs to be installed on your computer, and your library and channels work without either.

| Extra | What it needs | How long it takes |
|:--|:--|:--|
| [Rotten Tomatoes scores](#rotten-tomatoes-scores) | Silo's MDBList plugin and a free MDBList account | A few minutes |
| [Requests](#requests) | Silo's requests plugin, with Sonarr and Radarr already running | A few minutes |

## Rotten Tomatoes scores

The scores come from [MDBList](https://mdblist.com), through a plugin for Silo.

1. Sign in to MDBList, open your preferences there, and create an API key.
2. In Silo, install the [MDBList plugin](https://github.com/Silo-Server/silo-plugin-metadata-mdblist) and paste the key into its settings.
3. In each library's metadata providers, add MDBList **below** TMDB.
4. Still in Silo, turn the scores on in **Settings > Library & Metadata > Ratings**.

**Check it worked:** open a well-known film in Bunker. The score is under the title, next to the one from TMDB.

If there's no score:

- Silo adds scores when it refreshes a title, so refresh the library's metadata once.
- Check that the key is saved. Without one, the plugin does nothing.
- Very new or little-known titles may not have a score.

## Requests

Requests go from Bunker to Silo, and Silo passes them to Sonarr for series and Radarr for films. Apps that work like them, such as HolyArrs, are added the same way.

1. In Silo, open **Admin > Requests > Settings** and turn on **Allow requests**.
2. Install Silo's requests plugin for Sonarr and Radarr.
3. Add your Sonarr and Radarr servers to the plugin, each with its address and API key. In Sonarr and Radarr, the key is in **Settings > General**.

**Check it worked:** open **Requests** in Bunker, search for a film and ask for it. An admin approves it on Silo's Requests page, then Bunker shows the download's progress.

If Silo can't reach Sonarr or Radarr:

- Use an address that works from the Silo server, not only from your own computer.
- If they all run in Docker, put them on the same Docker network and use the container's name, such as `http://sonarr:8989` or `http://radarr:7878`.

### Using HolyArrs

Add HolyArrs to the plugin twice, once for each type of library:

| Add it as | Address | API key |
|:--|:--|:--|
| Sonarr | `http://holyarrs:6262/sonarr` | Its Shows key |
| Radarr | `http://holyarrs:6262/radarr` | Its Movies key |

`holyarrs` is the container's name, so Silo and HolyArrs need to share a Docker network. Change it if yours has another name.

HolyArrs is the only one tested with Bunker so far.

## Back in Bunker

Open **Settings > Servers and playlists** and press **Check again**. Each extra says **On** once Bunker finds it.
