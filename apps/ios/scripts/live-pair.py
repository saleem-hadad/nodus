#!/usr/bin/env python3
"""Pairs the iOS app with the real Mac app and a dev server (27 S9's live
recipe), then leaves screenshots of both sides in target/nodus-mobile/live.

The Mac app runs only through the NODUS_AUTOMATION harness (e2e.py's App, on
its seeded world in a temporary folder), listening for phones on loopback
(NODUS_PHONES_BIND, debug builds only), and signed in to one dev
nodus-server, Box, as a member's device, which a pair code needs (MOB-021).
Then:

1. Settings → Phones → Pair a Phone… shows the QR, which is read off the
   harness's screenshot with Core Image and Vision, as a camera would.
2. `xcrun simctl openurl` gives that link to a fresh app on the simulator,
   which pairs with the Mac and Box (MOB-014).
3. The Mac lists the phone, Box lists it as a device, and the app, started
   again, lists both machines.

Build first: `cargo build -p nodus -p nodus-server` and the app for the
simulator (`xcodebuild build … -derivedDataPath target/nodus-mobile/DerivedData`,
then `xcrun simctl install`). The first link opened on a simulator asks
`Open in “Nodus”?`, which simctl can't answer: run the UI tests on it once,
or tap Open in Simulator.

    apps/ios/scripts/live-pair.py <simulator udid> [light|dark]
"""
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
E2E = os.path.join(REPO, "crates/nodus-ui/parity/e2e.py")
BIN = os.path.join(REPO, "target/debug/nodus")
SERVER = os.path.join(REPO, "target/debug/nodus-server")
WORK = os.path.join(tempfile.gettempdir(), "nodus-live-pair")
WORLD = os.path.join(WORK, "world")
SHOTS = os.path.join(REPO, "target/nodus-mobile/live")
APP_ID = "dev.saleem.nodus.ios"
# The member's device token the Mac signs in to Box with.
OCTO_TOKEN = "octo-device-token-for-live-pair"
# Settings → Phones, and its Pair a Phone… button, in the harness's
# 1440×900 window.
NAV_PHONES = (475, 442)
PAIR = (966, 293)

# Reads every QR in a picture, as a phone's camera would.
DECODE = """
import CoreImage
import Foundation
import Vision
let image = CIImage(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1]))!
let detector = CIDetector(ofType: CIDetectorTypeQRCode, context: nil, options: [CIDetectorAccuracy: CIDetectorAccuracyHigh])
for case let qr as CIQRCodeFeature in detector?.features(in: image) ?? [] { print(qr.messageString ?? "") }
let request = VNDetectBarcodesRequest()
request.symbologies = [.qr]
try? VNImageRequestHandler(ciImage: image, options: [:]).perform([request])
for result in request.results ?? [] { print(result.payloadStringValue ?? "") }
"""

failed = []


def expect(what, ok, seen=None):
    print(f"    {'ok  ' if ok else 'FAIL'} {what}" + ("" if ok else f"  (saw {str(seen)[:400]})"))
    if not ok:
        failed.append(what)
    return ok


def until(what, probe, timeout=20.0):
    end = time.time() + timeout
    seen = None
    while time.time() < end:
        seen = probe()
        if seen:
            return seen
        time.sleep(0.25)
    raise RuntimeError(f"{what}: never (saw {str(seen)[:300]})")


def e2e():
    """e2e.py's App and world seeding, without running its test."""
    src = open(E2E).read()
    src = src[: src.rindex("\nmain()")]
    g = {"__file__": E2E, "__name__": "e2e_lib"}
    exec(compile(src, E2E, "exec"), g)
    return g


def private(path, text):
    with open(path, "w") as f:
        f.write(text)
    os.chmod(path, 0o600)


def serve(name):
    """A dev server named `name` on loopback, set up, with one member, Octo,
    signed in on one device."""
    root = os.path.join(WORK, f"srv-{name.lower()}")
    data, home = os.path.join(root, "data"), os.path.join(root, "home")
    for d in (data, home):
        os.makedirs(d, exist_ok=True)
    private(os.path.join(data, "server.json"), json.dumps({"name": name, "setup": []}))
    private(os.path.join(data, "members.json"), json.dumps([
        {"githubId": 1, "login": "octo", "name": "Octo Cat", "avatarUrl": None, "addedBy": None, "addedAt": 1}]))
    private(os.path.join(data, "devices.json"), json.dumps([
        {"id": "d-octo", "tokenHash": hashlib.sha256(OCTO_TOKEN.encode()).hexdigest(), "githubId": 1,
         "name": "Mac", "createdAt": 1, "lastSeenAt": 1}]))
    env = {"PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "HOME": home, "NODUS_USER_DATA": data}
    log = open(os.path.join(root, "serve.log"), "w")
    child = subprocess.Popen([SERVER, "serve", "--bind", "127.0.0.1:0", "--run-home", home],
                             env=env, stdout=subprocess.PIPE, stderr=log, text=True)
    for line in child.stdout:
        log.write(line)
        log.flush()
        if "listening http://" in line:
            return child, line[line.index("listening ") + len("listening "):].strip(), data
    raise RuntimeError(f"{name} didn't listen; see {root}/serve.log")


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    udid = sys.argv[1]
    look = sys.argv[2] if len(sys.argv) > 2 else "light"

    def simctl(*args):
        return subprocess.run(["xcrun", "simctl", *args], capture_output=True, text=True)

    def phone_shot(name):
        simctl("io", udid, "screenshot", os.path.join(SHOTS, name))

    os.makedirs(SHOTS, exist_ok=True)
    shutil.rmtree(WORK, ignore_errors=True)
    os.makedirs(WORLD)
    decoder = os.path.join(WORK, "decode.swift")
    with open(decoder, "w") as f:
        f.write(DECODE)
    box, box_url, box_data = serve("Box")
    print("Box listens on", box_url)

    g = e2e()
    os.chdir(WORLD)
    subprocess.run([g["NODE"], os.path.join(g["HERE"], "seed.mjs"), os.path.join(g["HERE"], "harness"), WORLD, look],
                   check=True, capture_output=True)
    g["prepare"](WORLD)
    os.environ["NODUS_PHONES_BIND"] = "127.0.0.1:0"
    a = g["App"]({"world": WORLD, "bin": BIN})
    try:
        a.start()
        a.drive({"cmd": "connect", "url": box_url, "token": OCTO_TOKEN})

        def click(x, y):
            for kind in ("move", "down", "up"):
                a.drive({"cmd": "mouse", "kind": kind, "x": x, "y": y})
                a.drive({"cmd": "wait", "ms": 80})

        def pairing():
            # `phones` says what Settings → Phones last drew, and the
            # harness's window draws for sure for a screenshot.
            a.drive({"cmd": "wait", "ms": 100})
            a.drive({"cmd": "idle"})
            a.drive({"cmd": "screenshot", "path": os.path.join(WORK, "draw.png")})
            return (a.drive({"cmd": "phones"}) or {}).get("pairing") or {}

        def mac_shot(name):
            a.drive({"cmd": "mouse", "kind": "move", "x": 720, "y": 26})
            a.drive({"cmd": "idle"})
            path = os.path.join(SHOTS, name)
            a.drive({"cmd": "screenshot", "path": path})
            return path

        # The seeded world has more projects than a phone's screen: all but
        # two archived, which the phone leaves out (MOB-110), so Box shows
        # below them.
        for p in a.drive({"cmd": "core", "method": "projects.list"}) or []:
            if p.get("server") is None and p["name"] not in ("storefront", "docs-site"):
                a.drive({"cmd": "core", "method": "projects.update", "args": [p["id"], {"archived": True}]})
        # Box's code needs Box connected.
        time.sleep(2)

        a.drive({"cmd": "menu", "command": "settings"})
        a.drive({"cmd": "wait", "ms": 500})
        a.drive({"cmd": "idle"})
        click(*NAV_PHONES)
        until("Settings → Phones", lambda: pairing().get("state") == "none", 10)
        a.drive({"cmd": "idle"})

        def pair_shown():
            # Pair a Phone… again until the section has taken it.
            if pairing().get("state") == "none":
                click(*PAIR)
                a.drive({"cmd": "wait", "ms": 500})
            return pairing().get("state") == "code" and pairing()

        shown = until("the QR", pair_shown)
        expect("the QR pairs with this Mac and Box (MOB-051)",
               shown.get("caption") == "Scan it with your phone’s camera. It pairs with this Mac and your server.",
               shown.get("caption"))
        qr = mac_shot(f"mac-qr.{look}.png")
        read = subprocess.run(["swift", decoder, qr], capture_output=True, text=True).stdout.split()
        links = sorted(set(line for line in read if line))
        expect("the screenshot's QR is the link Settings made", links == [shown.get("link")], links)
        link = shown["link"]

        # A fresh app, then the link from outside it, as the Camera hands it.
        simctl("terminate", udid, APP_ID)
        simctl("launch", udid, APP_ID, "-NodusForgetMachines", "-NodusAppearance", look)
        time.sleep(3)
        opened = simctl("openurl", udid, link)
        expect("simctl openurl took the link", opened.returncode == 0, opened.stderr)
        phones = until("the Mac lists the phone", lambda: pairing() and (a.drive({"cmd": "phones"}) or {}).get("phones"), 30)
        expect("one phone paired with the Mac (MOB-054)", len(phones) == 1, phones)
        time.sleep(2)
        phone_shot(f"phone-pairing.{look}.png")
        mac_shot(f"mac-just-paired.{look}.png")
        devices = json.load(open(os.path.join(box_data, "devices.json")))
        expect("Box lists the phone with its platform (MOB-025)",
               len([d for d in devices if d.get("platform")]) == 1, devices)

        # Kept: started again, the app lists the Mac and Box.
        simctl("terminate", udid, APP_ID)
        simctl("launch", udid, APP_ID, "-NodusAppearance", look)
        time.sleep(6)
        phone_shot(f"phone-machines.{look}.png")
        print("screenshots in", SHOTS)
    finally:
        if a.app:
            a.quit()
        a.stop_host()
        box.terminate()
    print("PASS" if not failed else f"FAIL: {len(failed)}: " + "; ".join(failed))
    sys.exit(1 if failed else 0)


main()
