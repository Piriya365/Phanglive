#!/usr/bin/env python3
"""Build the golden-test fixture for the ผังไลฟ์ Go engine (module M11).

Everything in fixtures/golden/data/ is produced here: the media files are generated with ffmpeg,
vault.key is 32 fresh random bytes (fake — never a real user's key), and the database is created
by the Go binary itself and filled ONLY through its HTTP API. Nothing is read from the user's real
data folder.

Usage (from the repository root):
    python3 -I fixtures/golden/build_fixture.py [path/to/phanglive-backend-go]

Writes:
    fixtures/golden/data/          the folder `app record --fresh` copies before every server start
    fixtures/golden/ids.json       the ids the API handed out while seeding
    fixtures/golden/inputs.jsonl   inputs.template.jsonl with {{NAME}} replaced by those ids
"""

import http.client
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
GOLDEN = os.path.join(REPO, "fixtures", "golden")
# The server runs INSIDE the data folder (`-data .`): `app record --fresh fixtures/golden/data/`
# copies the folder's contents to the root of the working folder, and rust-anything rewrites any
# server argument that names an existing repository path into an absolute one (which would point
# the server at the repository's own copy), so the fixture paths must not name repository paths.
REL_DATA = "."
FFMPEG = shutil.which("ffmpeg") or "/opt/homebrew/bin/ffmpeg"

FAKE_COOKIE_MAIN = ("sessionid=fakesess0001; multi_sids=7000000000000000001%3Afakesess0001; "
                    "tt_csrf_token=fakecsrf0001; ttwid=fake-ttwid-0001")
FAKE_COOKIE_HUB = "sessionid=fakehub0002; multi_sids=7000000000000000002%3Afakehub0002"

REPLY_SCRIPT = ("# สคริปทดสอบ\n"
                "ราคา, กี่บาท = ราคาอยู่ในตะกร้าสีส้มค่ะ {name}\n"
                "ส่งฟรี = มีโค้ดส่งฟรีในตะกร้าค่ะ")
PROMO_LINES = "🔥 โปรพิเศษเฉพาะในไลฟ์นี้ กดตะกร้าสีส้มได้เลยค่ะ\nมีโค้ดส่งฟรีในตะกร้านะคะ"


def ff(*args):
    subprocess.run([FFMPEG, "-v", "error", "-y", *args], check=True)


def make_media(data):
    lib = os.path.join(data, "library")
    assets = os.path.join(data, "assets")
    tools = os.path.join(data, "fake-tools")
    for d in (lib, assets, tools):
        os.makedirs(d, exist_ok=True)
    common = ["-c:v", "libx264", "-preset", "veryfast", "-crf", "38", "-pix_fmt", "yuv420p",
              "-c:a", "aac", "-b:a", "24k", "-shortest", "-movflags", "+faststart",
              "-fflags", "+bitexact", "-flags:v", "+bitexact", "-flags:a", "+bitexact"]
    ff("-f", "lavfi", "-i", "testsrc=duration=2:size=320x240:rate=15",
       "-f", "lavfi", "-i", "sine=frequency=440:duration=2", *common, os.path.join(lib, "clip-a.mp4"))
    ff("-f", "lavfi", "-i", "testsrc2=duration=2:size=320x240:rate=15",
       "-f", "lavfi", "-i", "sine=frequency=660:duration=2", *common, os.path.join(lib, "clip-b.mp4"))
    ff("-f", "lavfi", "-i", "color=c=red:size=16x16", "-frames:v", "1", os.path.join(assets, "overlay.png"))
    with open(os.path.join(assets, "not-video.mp4"), "w") as f:
        f.write("this is text, not a video\n")
    # A file named ffmpeg that is not executable: the golden cases point the ffmpeg_path setting at
    # it so that starting a live fails at once and the same way every time (FFMPEG_START_FAILED).
    with open(os.path.join(tools, "ffmpeg"), "w") as f:
        f.write("not a program: the golden test points ffmpeg_path here so ffmpeg fails to start\n")
    os.chmod(os.path.join(tools, "ffmpeg"), 0o644)
    with open(os.path.join(data, "vault.key"), "wb") as f:
        f.write(os.urandom(32))  # fake key for fake cookies; never the user's
    os.chmod(os.path.join(data, "vault.key"), 0o600)


class API:
    def __init__(self, port):
        self.port = port

    def call(self, method, path, body=None, want=(200, 201, 204)):
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=60)
        data = None if body is None else json.dumps(body, ensure_ascii=False).encode()
        headers = {"Content-Type": "application/json"} if data is not None else {}
        c.request(method, path, body=data, headers=headers)
        r = c.getresponse()
        raw = r.read()
        c.close()
        if r.status not in want:
            raise SystemExit(f"{method} {path} -> {r.status} {raw[:400]!r}")
        return json.loads(raw) if raw else None


def main():
    binary = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else os.path.join(REPO, "rust", "bin", "phanglive-backend-go"))
    work = tempfile.mkdtemp(prefix="phanglive-golden-")
    data = work
    make_media(data)
    # A clip imported from outside the data folder and then deleted: its row stays, its file is
    # gone (the "missing" video, CLIP_MISSING on live start).
    shutil.copy(os.path.join(data, "library", "clip-a.mp4"), os.path.join(work, "missing-clip.mp4"))

    proc = subprocess.Popen([binary, "-data", REL_DATA, "-web", "golden-no-ui", "-port", "0"],
                            cwd=work, stdout=subprocess.PIPE, text=True,
                            env={k: v for k, v in os.environ.items() if "proxy" not in k.lower()})
    line = proc.stdout.readline().strip()
    if not line.startswith("LISTEN "):
        raise SystemExit("server did not start: " + line)
    api = API(int(line.split()[1]))
    ids = {}
    try:
        # accounts
        for key, name in (("A1", "ร้านหลัก ทดสอบ"), ("A2", "บัญชีตอบกลาง"), ("A3", "ร้านยังไม่ตั้งปลายทาง"), ("A4", "บัญชีจะลบ")):
            ids[key] = api.call("POST", "/api/accounts", {"name": name})["id"]

        # videos (V3's file is removed afterwards)
        res = api.call("POST", "/api/videos/import", {"paths": [
            "library/clip-a.mp4", "library/clip-b.mp4", "missing-clip.mp4"], "copy": False})["results"]
        for key, r in zip(("V1", "V2", "V3"), res):
            if not r.get("id"):
                raise SystemExit("import failed: " + json.dumps(r, ensure_ascii=False))
            ids[key] = r["id"]
        os.remove(os.path.join(work, "missing-clip.mp4"))

        # playlists
        for key, name in (("P1", "เพลย์ลิสต์หลัก"), ("P2", "เพลย์ลิสต์ว่าง"), ("P3", "เพลย์ลิสต์คลิปหาย"), ("P4", "เพลย์ลิสต์จะลบ")):
            ids[key] = api.call("POST", "/api/playlists", {"name": name})["id"]
        api.call("POST", f"/api/playlists/{ids['P1']}/items", {"videoIds": [ids["V1"], ids["V2"]]})
        api.call("POST", f"/api/playlists/{ids['P3']}/items", {"videoIds": [ids["V3"]]})
        api.call("POST", f"/api/playlists/{ids['P4']}/items", {"videoIds": [ids["V2"]]})
        pls = {p["id"]: p for p in api.call("GET", "/api/playlists")["items"]}
        ids["I1"], ids["I2"] = (it["id"] for it in pls[ids["P1"]]["items"])
        ids["I3"] = pls[ids["P3"]]["items"][0]["id"]
        ids["I4"] = pls[ids["P4"]]["items"][0]["id"]
        api.call("PUT", f"/api/playlist-items/{ids['I1']}/pin-cues", {"cues": [
            {"product": "ลิปสติกสีแดง", "offsetSeconds": 0, "durationSeconds": 1, "productId": "1729000000000000001"},
            {"product": "แป้งพัฟ", "offsetSeconds": 1, "durationSeconds": 0, "productId": "1729000000000000002"}]})

        # account settings
        api.call("PUT", f"/api/accounts/{ids['A1']}", {
            "title": "ไลฟ์ทดสอบ", "rtmpUrl": "rtmp://127.0.0.1:1935/live", "streamKey": "fake-stream-key-0001",
            "playlistId": ids["P1"], "encodeMode": "copy", "targetMode": "test", "autoStopSeconds": 3600})
        api.call("PUT", f"/api/accounts/{ids['A4']}", {"targetMode": "test"})
        api.call("POST", f"/api/accounts/{ids['A1']}/cookie", {"cookie": FAKE_COOKIE_MAIN, "handle": "@shop_main_test"})
        api.call("POST", f"/api/accounts/{ids['A2']}/cookie", {"cookie": FAKE_COOKIE_HUB, "handle": "hub_helper_test"})
        api.call("PUT", f"/api/accounts/{ids['A1']}/options", {
            "keywordReply": True, "aiReply": False, "aiNotes": "ร้านขายเครื่องสำอาง", "overlay": {"pos": "br", "scale": 15, "opacity": 80}})

        # chat rules
        ids["R1"] = api.call("POST", f"/api/accounts/{ids['A1']}/keyword-rules", {"keyword": "ราคา", "response": "ราคาอยู่ในตะกร้าค่ะ"})["id"]
        ids["R2"] = api.call("POST", f"/api/accounts/{ids['A1']}/keyword-rules", {"keyword": "cod", "response": "เก็บเงินปลายทางได้ค่ะ", "matchType": "exact"})["id"]
        ids["PR1"] = api.call("POST", f"/api/playlists/{ids['P1']}/keyword-rules", {"keyword": "ส่งฟรี", "response": "มีโค้ดส่งฟรีค่ะ"})["id"]

        # product basket
        api.call("POST", f"/api/accounts/{ids['A1']}/products/import", {"products": [
            {"productId": "1729000000000000001", "title": "ลิปสติกสีแดง", "price": "฿199", "image": "https://example.invalid/p1.jpg"},
            {"productId": "1729000000000000002", "title": "แป้งพัฟ", "price": "฿299", "image": "http://example.invalid/p2.jpg"}]})

        # shared reply account: X1 stays a channel (it gets a room), X2 is added then left out
        hub = api.call("POST", "/api/reply-hub/channels", {"kind": "external", "name": "ช่องนอกแอป", "handle": "@outside_shop_test", "owned": True})
        ids["X1"] = hub["extra"][-1]["id"]
        hub = api.call("POST", "/api/reply-hub/channels", {"kind": "external", "name": "ช่องจะลบ", "handle": "remove_me_test", "owned": True})
        ids["X2"] = hub["extra"][-1]["id"]
        api.call("PUT", "/api/reply-hub", {
            "enabled": True, "accountId": ids["A2"], "channels": [ids["A1"], ids["X1"]], "gapSeconds": 120, "mention": True,
            "script": REPLY_SCRIPT, "promo": {"enabled": False, "lines": PROMO_LINES, "everyMin": 60}})

        # Telegram chat only (a bot token needs api.telegram.org); AI model only (no key)
        api.call("PUT", "/api/telegram", {"chatId": "-1001234567890", "chatTitle": "กลุ่มทดสอบ"})
        api.call("PUT", "/api/ai", {"model": "gpt-4.1-mini"})
    finally:
        proc.send_signal(signal.SIGTERM)
        proc.wait(timeout=20)

    db = os.path.join(data, "phanglive.db")
    subprocess.run(["sqlite3", db, "PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE;"], check=True, capture_output=True)
    for suffix in ("-wal", "-shm"):
        if os.path.exists(db + suffix):
            os.remove(db + suffix)

    dest = os.path.join(GOLDEN, "data")
    shutil.rmtree(dest, ignore_errors=True)
    shutil.copytree(data, dest)
    shutil.rmtree(work)
    with open(os.path.join(GOLDEN, "ids.json"), "w") as f:
        json.dump(ids, f, indent=2, sort_keys=True)
        f.write("\n")
    render_inputs(ids)
    print("fixture written:", dest)


REPEAT = re.compile(r"\{\{REPEAT:([^:}]+):(\d+)\}\}")


def render_inputs(ids):
    """inputs.template.jsonl → inputs.jsonl.

    Template lines may hold `{{ID}}` (an id from ids.json) and `{{REPEAT:text:n}}` (text n times,
    for length limits). `"body"` may be a JSON object/array (sent compact, UTF-8) or a string
    (sent as written: use it for broken JSON). Blank lines and lines starting with // are notes.
    """
    src = os.path.join(GOLDEN, "inputs.template.jsonl")
    out, names = [], set()
    with open(src, encoding="utf-8") as f:
        for line in f:
            line = line.rstrip("\n")
            if not line.strip() or line.lstrip().startswith("//"):
                continue
            for k, v in ids.items():
                line = line.replace("{{" + k + "}}", v)
            line = REPEAT.sub(lambda m: m.group(1) * int(m.group(2)), line)
            if "{{" in line:
                raise SystemExit("unknown placeholder in: " + line)
            case = json.loads(line)
            if case["name"] in names:
                raise SystemExit("duplicate case name: " + case["name"])
            names.add(case["name"])
            if isinstance(case.get("body"), (dict, list)):
                case["body"] = json.dumps(case["body"], ensure_ascii=False, separators=(",", ":"))
            out.append(json.dumps(case, ensure_ascii=False))
    with open(os.path.join(GOLDEN, "inputs.jsonl"), "w", encoding="utf-8") as f:
        f.write("\n".join(out) + "\n")


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--render-only":
        with open(os.path.join(GOLDEN, "ids.json")) as f:
            render_inputs(json.load(f))
    else:
        main()
