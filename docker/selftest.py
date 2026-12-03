#!/usr/bin/env python3
"""End-to-end check for the Flacora container.

Exercises the real pipeline against a synthetic extension package:
web UI serving, package install (unpack + manifest + exec bit), link parsing,
job spawn with the filled argument contract, the `@flacora` protocol, saved
file containment, and placement from local staging to /output.

Usage: selftest.py <image>
"""

import json
from concurrent.futures import ThreadPoolExecutor
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import urllib.parse
import zipfile

HOST = "127.0.0.1"
SERVICE = "example.test"
EXT_ID = "synthetic-dl"
CATALOG_ID = "synthetic-catalog"
BASE = {"url": ""}

MANIFEST = {
    "id": EXT_ID,
    "name": "Synthetic Downloader",
    "version": "1.0.0",
    "kind": "downloader",
    "description": "CI fixture that writes one FLAC into {output}.",
    "services": ["Test"],
    "hosts": [SERVICE],
    "executable": {"linux-x64": "dl.sh"},
    "args": ["{url}", "--output", "{output}"],
}

CATALOG_MANIFEST = {
    "id": CATALOG_ID,
    "name": "Synthetic Catalog",
    "version": "1.0.0",
    "kind": "metadata",
    "description": "CI fixture that lists two tracks for any query.",
    "services": ["Test"],
    "hosts": [SERVICE],
    "catalog": True,
    "executable": {"linux-x64": "cat.sh"},
    "args": ["{file}", "--url", "{url}"],
}

# Mirrors what a real downloader prints so Flacora records the file as saved.
SCRIPT = """#!/bin/sh
# dl.sh <url> --output <dir>
url="$1"
out=""
while [ $# -gt 0 ]; do
    case "$1" in
        --output) out="$2"; shift 2 ;;
        *) shift ;;
    esac
done
if [ -z "$out" ]; then
    echo "no output directory given" >&2
    exit 3
fi
case "$url:$out" in
    */track/1:/output|*/track/1:/output/*)
        echo "download workspace was created inside the library mount: $out" >&2
        exit 4
        ;;
esac
mkdir -p "$out"
target="$out/synthetic.flac"
printf 'fake flac\\n' > "$target"
echo "@flacora {\\"event\\":\\"stage\\",\\"text\\":\\"downloaded\\"}"
echo "@flacora {\\"event\\":\\"saved\\",\\"path\\":\\"$target\\"}"
"""

# A catalog provider answers --search/--browse with one catalog page. Shell
# single quotes keep the JSON double quotes intact.
CATALOG_SCRIPT = """#!/bin/sh
# cat.sh --search <query> | --browse <url> | --home
case "$1" in
    --search)
        echo '@flacora {"event":"catalog","page":{"title":"Search","note":"synthetic","items":[{"kind":"track","title":"Track A","detail":"Synthetic","url":"https://example.test/track/1"},{"kind":"track","title":"Track B","detail":"Synthetic","url":"https://example.test/track/2"},{"kind":"album","title":"Album 1","detail":"Synthetic","url":"https://example.test/album/1"},{"kind":"album","title":"Album 2","detail":"Synthetic","url":"https://example.test/album/2"}],"next":null,"artwork":null}}'
        exit 0
        ;;
    --browse)
        case "$2" in
            *artist/*)
                echo '@flacora {"event":"catalog","page":{"title":"Artist","note":"synthetic","items":[{"kind":"album","title":"Album 1","detail":"Synthetic","url":"https://example.test/album/1"},{"kind":"album","title":"Album 2","detail":"Synthetic","url":"https://example.test/album/2"}],"next":null,"artwork":null}}'
                exit 0
                ;;
            *album/1*)
                echo '@flacora {"event":"catalog","page":{"title":"Album 1","note":"synthetic","items":[{"kind":"track","title":"Track 1","detail":"Synthetic","url":"https://example.test/track/1"},{"kind":"track","title":"Track 2","detail":"Synthetic","url":"https://example.test/track/2"},{"kind":"track","title":"Track 3","detail":"Synthetic","url":"https://example.test/track/3"}],"next":null,"artwork":null}}'
                exit 0
                ;;
            *album/2*)
                echo '@flacora {"event":"catalog","page":{"title":"Album 2","note":"synthetic","items":[{"kind":"track","title":"Track 4","detail":"Synthetic","url":"https://example.test/track/4"},{"kind":"track","title":"Track 5","detail":"Synthetic","url":"https://example.test/track/5"},{"kind":"track","title":"Track 6","detail":"Synthetic","url":"https://example.test/track/6"}],"next":null,"artwork":null}}'
                exit 0
                ;;
        esac
        ;;
esac
echo '@flacora {"event":"catalog","page":{"title":"Home","note":"synthetic","items":[],"next":null,"artwork":null}}'
"""


def free_port():
    with socket.socket() as sock:
        sock.bind((HOST, 0))
        return sock.getsockname()[1]


def build_package(path, manifest, files):
    """A plain zip is accepted: unpack() falls back to zip when the FEXT magic is absent."""
    with zipfile.ZipFile(path, "w") as archive:
        archive.writestr("extension.json", json.dumps(manifest, indent=2))
        for name, body in files.items():
            info = zipfile.ZipInfo(name)
            info.external_attr = 0o100755 << 16
            archive.writestr(info, body)


def get_json(url, timeout=5):
    with urllib.request.urlopen(url, timeout=timeout) as response:
        return response.status, json.loads(response.read().decode())


def post_json(url, payload):
    request = urllib.request.Request(
        url,
        data=json.dumps(payload).encode(),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    with urllib.request.urlopen(request, timeout=10) as response:
        return response.status

def post_json_result(url, payload):
    request = urllib.request.Request(
        url, data=json.dumps(payload).encode(),
        headers={"Content-Type": "application/json"}, method="POST",
    )
    with urllib.request.urlopen(request, timeout=60) as response:
        return json.load(response)


def wait_for(description, check, timeout=90):
    deadline = time.time() + timeout
    last = None
    while time.time() < deadline:
        try:
            last = check()
            if last:
                print(f"ok: {description}")
                return last
        except Exception as error:  # noqa: BLE001 - probe, keep polling
            last = error
        time.sleep(1)
    print(f"FAIL: {description} (last: {last})")
    try:
        state = get_json(f"{BASE['url']}/api/state")[1]
        for notice in state.get("notices", []):
            print(f"  notice: {notice.get('kind')}: {notice.get('message')}")
        catalog = state.get("catalog") or {}
        if catalog.get("error"):
            print(f"  catalog error: {catalog['error']}")
    except Exception as error:  # noqa: BLE001 - diagnostics only
        print(f"  (could not read state: {error})")
    return None


def check_soundcloud(name, base):
    """Exercise the built-in route and inspect the real media inside the image."""
    subprocess.run(
        ["docker", "exec", "--user", "flacora", name, "yt-dlp", "--version"],
        check=True,
    )
    url = "https://soundcloud.com/the80m/the-following"
    post_json(f"{base}/api/enqueue", {"urls": [url]})

    def completed():
        jobs = get_json(f"{base}/api/state")[1]["jobs"]
        return next((job for job in jobs if job["url"] == url
                     and job["status"] in ("done", "failed", "cancelled")), None)

    job = wait_for("built-in SoundCloud download completes", completed, timeout=180)
    if not job:
        return False
    if job["status"] != "done":
        print(f"FAIL: SoundCloud download: {job.get('error')}")
        print("\n".join(job.get("log", [])[-15:]))
        return False
    if job["extension"]["id"] != "builtin:soundcloud":
        print(f"FAIL: wrong SoundCloud handler: {job['extension']}")
        return False
    files = job["saved"]
    if len(files) != 1 or not files[0].startswith("/output/") or "/.flacora-" in files[0]:
        print(f"FAIL: SoundCloud file not published to /output: {files}")
        return False
    probe = subprocess.run(
        ["docker", "exec", "--user", "flacora", name, "ffprobe", "-v", "error",
         "-show_streams", "-show_format", "-of", "json", "--", files[0]],
        check=True, capture_output=True, text=True,
    )
    media = json.loads(probe.stdout)
    tags = {key.lower(): value for section in [media["format"], *media["streams"]]
            for key, value in section.get("tags", {}).items()}
    expected = {"title": "The Following", "artist": "80M", "album": "Insomnia EP",
                "genre": "Dance & EDM", "date": "2017-09-26"}
    actual = {key: tags.get(key) for key in expected}
    if actual != expected:
        print(f"FAIL: embedded SoundCloud tags: {actual} (expected {expected})")
        return False
    if not any(stream.get("disposition", {}).get("attached_pic") for stream in media["streams"]) \
            and "metadata_block_picture" not in tags:
        print("FAIL: SoundCloud file has no embedded artwork")
        return False
    codecs = [stream["codec_name"] for stream in media["streams"] if stream["codec_type"] == "audio"]
    if not codecs or any(codec not in ("aac", "opus", "mp3") for codec in codecs):
        print(f"FAIL: SoundCloud audio was unexpectedly transcoded: {codecs}")
        return False
    print(f"ok: real SoundCloud download, embedded artwork and tags: {actual}")
    return True


def run(image):
    root = tempfile.mkdtemp(prefix="flacora-selftest-")
    config = os.path.join(root, "config")
    output = os.path.join(root, "output")
    os.makedirs(config)
    os.makedirs(output)
    port = free_port()
    name = "flacora-selftest"
    base = f"http://{HOST}:{port}"
    BASE["url"] = base

    subprocess.run(["docker", "rm", "-f", name], capture_output=True, check=False)
    subprocess.run(
        [
            "docker", "run", "-d", "--name", name,
            "-p", f"{HOST}:{port}:8080",
            "-v", f"{config}:/config",
            "-v", f"{output}:/output",
            image,
        ],
        check=True,
        capture_output=True,
    )

    try:
        state_url = f"{base}/api/state"

        loaded = wait_for(
            "engine loads",
            lambda: get_json(state_url)[1].get("loaded") is True and True,
        )
        if not loaded:
            return False

        for path, marker in (("/", "Flacora"), ("/app.js", "renderDownloads"), ("/style.css", "badge")):
            try:
                with urllib.request.urlopen(f"{base}{path}", timeout=5) as response:
                    status = response.status
                    body = response.read().decode()
            except urllib.error.HTTPError as error:
                status, body = error.code, ""
            if status != 200 or marker not in body:
                print(f"FAIL: {path} served (status {status})")
                return False
        print("ok: web UI assets served")

        invalid = urllib.request.Request(
            f"{base}/api/enqueue",
            data=json.dumps({"urls": ["bad link"]}).encode(),
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        try:
            urllib.request.urlopen(invalid, timeout=5)
            print("FAIL: invalid link was accepted")
            return False
        except urllib.error.HTTPError as error:
            if error.code != 422 or "Use complete track URLs" not in error.read().decode():
                print(f"FAIL: invalid link returned {error.code} instead of 422 with guidance")
                return False
        print("ok: invalid link rejected with actionable error")

        package = os.path.join(root, "synthetic.fext")
        build_package(package, MANIFEST, {"dl.sh": SCRIPT})
        subprocess.run(
            ["curl", "-fsS", "-F", f"file=@{package}", f"{base}/api/extensions/install"],
            check=True,
            capture_output=True,
        )

        def extension_installed():
            state = get_json(state_url)[1]
            return any(item["id"] == EXT_ID for item in state["installed"]) and True

        if not wait_for("extension package installs", extension_installed):
            return False

        # Exercise a non-default layout, which needs a private workspace for tagging
        # and naming. The fixture rejects any workspace on the mounted library.
        post_json(f"{base}/api/settings/layout", {"filename": "extension-default", "folders": "artist"})
        if not wait_for("artist folders enabled", lambda: get_json(state_url)[1]["settings"]["folders"] == "artist"):
            return False
        status = post_json(f"{base}/api/enqueue", {"urls": [f"https://{SERVICE}/track/1"]})
        if status not in (200, 204):
            print(f"FAIL: enqueue rejected ({status})")
            return False

        def job_finished():
            state = get_json(state_url)[1]
            if not state["jobs"]:
                return None
            job = state["jobs"][0]
            return job["status"] if job["status"] in ("done", "failed", "cancelled") else None

        finished = wait_for("queued job runs to completion", job_finished)
        if finished != "done":
            print(f"FAIL: job ended as {finished!r}")
            print("\n".join(get_json(state_url)[1]["jobs"][0].get("log", [])[-12:]))
            return False

        placed = os.path.join(output, "Unknown Artist", "synthetic.flac")
        if not os.path.isfile(placed):
            print(f"FAIL: finished download not placed at {placed}")
            return False
        print("ok: download used local staging and published to the configured layout")

        post_json(f"{base}/api/settings/layout", {"filename": "extension-default", "folders": "single"})
        if not wait_for("single folder restored", lambda: get_json(state_url)[1]["settings"]["folders"] == "single"):
            return False

        # A second link must queue behind the first rather than being dropped.
        post_json(f"{base}/api/enqueue", {"urls": [f"https://{SERVICE}/track/2"]})
        queued = wait_for(
            "second link queues",
            lambda: len(get_json(state_url)[1]["jobs"]) >= 2 and True,
        )
        if not queued:
            return False

        # Catalog: a provider lists tracks, selecting them queues a download each.
        catalog_package = os.path.join(root, "synthetic-catalog.fext")
        build_package(catalog_package, CATALOG_MANIFEST, {"cat.sh": CATALOG_SCRIPT})
        subprocess.run(
            ["curl", "-fsS", "-F", f"file=@{catalog_package}", f"{base}/api/extensions/install"],
            check=True,
            capture_output=True,
        )

        def catalog_installed():
            state = get_json(state_url)[1]
            return any(item["id"] == CATALOG_ID for item in state["installed"]) and True

        if not wait_for("catalog extension installs", catalog_installed):
            return False

        # Independent catalog reads must not replace the browser's current page.
        original_catalog = get_json(state_url)[1]["catalog"]
        search = post_json_result(f"{base}/api/integration/catalog/search", {"query": "synthetic"})
        lookup_url = f"https://{SERVICE}/album/1"
        lookup = get_json(f"{base}/api/integration/catalog/lookup?url={urllib.parse.quote(lookup_url)}")[1]
        if (search["provider"] != CATALOG_ID or search["page"]["items"][0]["url"] != f"https://{SERVICE}/track/1"
                or lookup["page"]["title"] != "Album 1"
                or get_json(state_url)[1]["catalog"] != original_catalog):
            print("FAIL: independent integration catalog results or UI isolation")
            return False
        print("ok: independent catalog search and lookup")

        # Two callers join the same job and get its absolute container path after placement.
        track_url = f"https://{SERVICE}/track/integration"
        with ThreadPoolExecutor(max_workers=2) as pool:
            requests = [pool.submit(post_json_result, f"{base}/api/integration/downloads/ensure",
                                    {"url": track_url}) for _ in range(2)]
            first, second = [request.result() for request in requests]
        if first["id"] != second["id"]:
            print("FAIL: ensure did not join the existing job")
            return False
        def integration_done():
            job = get_json(f"{base}/api/integration/jobs/{first['id']}")[1]
            return job if job["status"] in ("done", "failed", "cancelled") else None
        completed = wait_for("integration file is placed", integration_done)
        if not completed or completed["status"] != "done" \
                or completed["file"] != "/output/synthetic.flac" \
                or not os.path.isfile(os.path.join(output, "synthetic.flac")):
            print(f"FAIL: integration completed without a validated shared file: {completed}")
            return False
        print("ok: ensure joins and returns the absolute path to the placed file")

        before = len(get_json(state_url)[1]["jobs"])
        post_json(f"{base}/api/catalog/submit", {"input": "synthetic"})

        def catalog_listed():
            catalog = get_json(state_url)[1]["catalog"]
            return len(catalog["items"]) >= 2 and True

        if not wait_for("catalog search lists tracks", catalog_listed):
            return False

        post_json(f"{base}/api/catalog/select-all", {"selected": True})
        post_json(f"{base}/api/catalog/queue", {})

        def catalog_queued():
            return len(get_json(state_url)[1]["jobs"]) >= before + 2 and True

        if not wait_for("catalog tracks queue for download", catalog_queued):
            return False

        # "All tracks" expansion test. Reuse the search page already loaded:
        # re-submitting races the expand command with a pending catalog process.
        before = len(get_json(state_url)[1]["jobs"])
        items = get_json(state_url)[1]["catalog"]["items"]
        if not any(item["kind"].lower() == "album" for item in items):
            print("FAIL: catalog page has no albums to expand")
            return False

        post_json(f"{base}/api/catalog/expand", {})

        def catalog_expanded():
            jobs = get_json(state_url)[1].get("jobs") or []
            return len(jobs) >= before + 6 and True

        if not wait_for("all tracks queued from expansion", catalog_expanded):
            state = get_json(state_url)[1]
            catalog = state["catalog"]
            print(f"  expansion: busy={catalog.get('busy')} expanding={catalog.get('expanding')} "
                  f"status={catalog.get('expand_status')} error={catalog.get('error')}")
            print(f"  jobs now: {len(state.get('jobs') or [])} (before {before})")
            return False

        if not check_soundcloud(name, base):
            return False

        print("PASS: end-to-end container check")
        return True
    finally:
        subprocess.run(["docker", "rm", "-f", name], capture_output=True, check=False)
        shutil.rmtree(root, ignore_errors=True)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: selftest.py <image>")
    if not run(sys.argv[1]):
        sys.exit(1)
