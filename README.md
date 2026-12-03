<img alt="Flacora logo" width="128" src="assets/appicon.png" align="left">

### `Flacora`<br><sub><sup>Download tracks in true FLAC from Tidal, Qobuz, Amazon Music & Deezer — no account required.</sup></sub>

[![Stars](https://img.shields.io/github/stars/spotbye/Flacora?color=ffcb47&labelColor=black&logo=github&label=Stars)](https://github.com/spotbye/Flacora/stargazers)
[![Downloads](https://img.shields.io/github/downloads/spotbye/Flacora/total?color=22c55e&labelColor=black&logo=github&label=Downloads)](https://github.com/spotbye/Flacora/releases)
[![Release](https://img.shields.io/github/v/release/spotbye/Flacora?color=8b5cf6&labelColor=black&logo=github&label=Release)](https://github.com/spotbye/Flacora/releases/latest)
[![Windows](https://img.shields.io/badge/Windows-369eff?labelColor=black&logo=data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSI1MTIiIGhlaWdodD0iNTEyIiB2aWV3Qm94PSIwIDAgMjAgMjAiPjxwYXRoIGZpbGw9IiNmZmZmZmYiIGZpbGwtcnVsZT0iZXZlbm9kZCIgZD0iTTIwIDEwLjg3M1YyMEw4LjQ3OSAxOC41MzdsLjAwMS03LjY2NEgyMFptLTEzLjEyIDBsLS4wMDEgNy40NjFMMCAxNy40NjF2LTYuNTg4aDYuODhaTTIwIDkuMjczSDguNDhsLS4wMDEtNy44MUwyMCAwdjkuMjczWk02Ljg3OSAxLjY2NmwuMDAxIDcuNjA3SDBWMi41MzlsNi44NzktLjg3M1oiLz48L3N2Zz4=)](https://github.com/spotbye/Flacora/releases/latest)
[![Linux](https://img.shields.io/badge/Linux-FCC624?labelColor=black&logo=linux&logoColor=white)](https://github.com/spotbye/Flacora/releases/latest)

## Screenshot

![Flacora](assets/screenshot.png)

#### [Troubleshooting](TROUBLESHOOTING.md)

#### Disclaimer
<sup>Flacora is an independent open-source project. Service names and logos identify compatible music services and belong to their respective owners. Most services require separately installed extensions. Use Flacora only for content you have permission to download, and follow the applicable laws and service terms.</sup>

---

## Docker / headless server

This fork packages Flacora's download engine as a headless web server: paste
links, manage the queue, install extensions and browse downloads from the
browser. No desktop, GPU or VNC. See [DOCKER.md](DOCKER.md).

```sh
docker compose up -d
```

Then open <http://localhost:8080>. The image is published to
`ghcr.io/benjithatfoxguy/flacora`.

### Octo-Fiesta integration (in development)

This fork is being extended with a separate catalog lookup and idempotent
ensure-download API for our [Octo-Fiesta hard fork](https://github.com/BenjiThatFoxGuy/octo-fiesta).
Octo-Fiesta will reach Flacora by Docker service name, ask for a track, wait
until Flacora has validated and placed the completed file, then serve it from
the shared music volume with range support. Playback will not wait for a
Navidrome library scan. The existing browser queue and catalog remain
separate from these integration requests. This API is **not shipped yet**.

## Built-in SoundCloud downloads

Paste an individual SoundCloud track URL or an `on.soundcloud.com` share link
into Downloads. An available matching downloader or link resolver extension
still takes priority. Profiles and playlists are not handled by the built-in
downloader.

For a native installation, put the standalone yt-dlp binary for your platform,
FFmpeg and ffprobe on `PATH`. If you install yt-dlp with pip, use
`yt-dlp[default]` so Mutagen is available to embed Opus artwork. Flacora saves the best
available full audio rather than converting lossy streams to FLAC. It embeds
artwork and song tags where available, retains source tags such as album, and
uses the usual output folder and naming settings.

