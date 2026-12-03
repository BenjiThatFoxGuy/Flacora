# Flacora in Docker

This image runs the fork's **headless server**: Flacora's download engine plus a
web UI, with no desktop, GPU or VNC involved. Paste links, manage the queue,
install extensions and browse the downloaded files from the browser.

## Run

```sh
mkdir -p config music
docker run -d --name flacora --restart unless-stopped \
  -p 127.0.0.1:8080:8080 \
  -v "$PWD/config:/config" \
  -v "$PWD/music:/output" \
  ghcr.io/benjithatfoxguy/flacora:latest
```

or with Compose:

```sh
docker compose up -d
```

Then open <http://localhost:8080>.

- `/config` holds settings, history, installed extensions and their data.
- `/output` holds downloads. New configurations default to `/output`.
- Built-in downloads and custom layouts use a per-job workspace in the system
  temp directory (normally `/tmp` in Docker). Keep it on local storage, outside
  the music mount. Flacora copies finished files to their final paths; it does
  not create staging directories or use hard links or renames on the mount.
- Both mounts are created if missing and chowned to the in-container `flacora`
  user (uid 1000) on startup.
- To share a library with Navidrome, mount the same host folder as Flacora's
  `/output` and leave Navidrome's music mount unchanged.
- Keep the port on a trusted network or behind an authenticated proxy; the web
  UI has no login.

## Octo integration API (source branch; not yet published)

Use the server's trusted Docker network; the API has no authentication. Mount
Flacora's `/output` as the same library root in the consumer. The integration
endpoints do not read or change the browser's catalog selection, draft or
preferred provider. Catalog results use extension-provided track URLs as stable
identifiers (`kind`, `title`, `detail`, `url`, `artwork`). The `detail` field is
provider prose, not separately parsed artist/album metadata.

- `POST /api/integration/catalog/search` — JSON `{"query":"name","provider":"optional-id"}`.
- `GET /api/integration/catalog/lookup?url=<encoded-https-url>&provider=<optional-id>` —
  browse a track, album or playlist URL. Both return `{"provider":"id","page":
  {"title":"…","note":"…","items":[…],"next":null,"artwork":null,"sections":[]}}`.
  A provider is required if more than one installed catalog extension matches;
  the `next` cursor is returned but pagination is not yet exposed here.
- `POST /api/integration/downloads/ensure` — JSON `{"url":"https://…/track/…"}`.
  Returns `{"id":1,"url":"…","status":"queued|running|done|failed|cancelled",
  "error":null,"file":null}`. The same exact URL joins the same job while it
  remains in the process's queue, even if a resolver changes the download URL.
  Resolver choices use the existing downloader priority automatically.
- `GET /api/integration/jobs/{id}` — poll that job in the same shape. Only
  `status: "done"` with a non-null `file` may be served. `file` is a validated,
  absolute container path to the existing audio file. Changing the default
  download directory does not change paths returned for completed jobs.
  Flacora does not provide a direct streaming endpoint here; mount the shared
  volume at the same path in both containers and validate containment before serving.

Downloads continue if the HTTP connection closes. Failed/cancelled jobs are
not automatically retried. The idempotency record is in-memory: restarting
Flacora or removing/clearing a finished job discards its job ID and a later
ensure can download again. Existing web queue controls can still cancel jobs.
Do not expose this unauthenticated API on a public interface.

## Extensions

Open **Extensions**, pick a `.fext` package and install it. Packages are listed
at <https://rentry.org/flacora>. FFmpeg is included in the image. Browser-backed
extensions download their browser on first use.

## Built-in SoundCloud downloads

SoundCloud track downloads need no extension or extra installation. The image
fetches the latest standalone yt-dlp release at build time, including Mutagen,
and includes FFmpeg and ffprobe.
Paste an individual track or share link into Downloads. An installed matching
downloader or link resolver still takes priority.

The original audio codec is retained, with embedded tags and artwork where
available. The container check downloads a real track through the web API and
checks the saved file's title, artist, album, genre, date and cover with ffprobe.

## Builds

GitHub Actions builds the image from source on every push to `main` and publishes
it to `ghcr.io/benjithatfoxguy/flacora` (`latest`, plus the short SHA). The image
is `linux/amd64`.
