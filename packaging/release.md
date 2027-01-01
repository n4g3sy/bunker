**Fixes for live TV and Silo playback.** Playlists now keep themselves up to date, and changing one no longer upsets the others.

### Live TV
- **Added:** playlists and guides refresh by themselves every 12 hours while Bunker is open. (#49)
- **Fixed:** changing a playlist could lose a working login or bring old channels back. (#48)
- **Fixed:** changing or removing a guide could affect another playlist that uses it. (#50)
- **Fixed:** Picture in Picture and multiview could get stuck after a playlist was switched or changed. (#47, #51)
- **Fixed:** multiview only remembered channels from the first playlist. (#52)
- **Fixed:** programme times were wrong for channels with a time shift in the playlist. (#53)

### Films and series
- **Fixed:** a film left paused could move your resume point back on every device. (#45)
- **Fixed:** films that the server takes a while to convert were cut off before they started. (#46)
- **Fixed:** the next episode could start with a different subtitle track from the one you chose. (#54)

### Updating
In Bunker, open **Settings > About** and press **Update**. If you still have 1.0.0, install this version by hand once.

Thanks to blurbery, who reported all of these.

[How to install](https://github.com/n4g3sy/bunker#readme) · [Report a problem](https://github.com/n4g3sy/bunker/issues)
