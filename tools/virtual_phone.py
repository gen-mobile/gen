#!/usr/bin/env python3
"""A gen device in a window on this Mac, to touch and to talk to.

  tools/virtual_phone.py --install-model ~/models/talk.gguf   # the first time
  tools/virtual_phone.py                                      # from then on

Starts gen on the Mac's own cores (tools/qemu.py --accel hvf) with its own
model, a disk that keeps what it made, the network, the debug bridge, and
this Mac's microphone and camera. What is missing is left out, and it says so.

Click to tap. Type requests in this terminal and press Enter. Closing the
window, or Ctrl-C here, stops everything. Other options go to tools/qemu.py.

The model (docs/llm.md; with its ears for speech, docs/voice.md) is copied
into tmp/phone/ once, next to the disk. The microphone and the camera come
from checkouts of gen-mic and gen-camera beside this one or in
~/gen-pixel8/, or from --gen-mic and --gen-camera.

--android also boots an Android guest (docs/hypervisor.md), whose apps'
AppFunctions gen can then call. Its disk is unpacked into tmp/phone/ once, and
what its apps save stays there. Ctrl-C shuts Android down first; closing the
window is to Android like losing power. --android-reset starts it over.
"""

import argparse
import glob
import json
import os
import re
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time

import adb_client
import qemu

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def microphone(sound, source):
    """Say which of the Mac's inputs gen listens to. An older gen-mic's `mac`
    is the first one, which may be an app's virtual device, and not the one
    the user chose: then name that one."""
    if sound.partition(":")[0] != "mac":
        return sound
    newer = subprocess.run([sys.executable, source, "--inputs"], capture_output=True, text=True)
    if newer.returncode == 0:
        inputs = dict(re.findall(r"mac:(\d+) (.+)", newer.stdout))
        return chosen_input(inputs, sound[4:] or "0")
    try:
        listed = subprocess.run(["ffmpeg", "-hide_banner", "-f", "avfoundation", "-list_devices", "true", "-i", ""],
                                capture_output=True, text=True).stderr.partition("audio devices:")[2]
        report = subprocess.run(["system_profiler", "SPAudioDataType", "-json"], capture_output=True, text=True).stdout
        chosen = [item["_name"] for group in json.loads(report)["SPAudioDataType"] for item in group["_items"]
                  if "coreaudio_default_audio_input_device" in item]
    except (OSError, ValueError, KeyError):
        return sound
    inputs = dict(re.findall(r"\] \[(\d+)\] (.+)", listed))
    number = sound[4:] or next((n for n, name in inputs.items() if name in chosen), "0")
    return chosen_input(inputs, number)


def chosen_input(inputs, number):
    """`number` may also be part of a name, which stays right when the
    numbers change: gen-mic lists the input chosen in System Settings first."""
    if not number.isdigit():
        found = [n for n, name in inputs.items() if number.lower() in name.lower()]
        if len(found) != 1:
            sys.exit(f"phone: --sound mac:{number} fits {len(found)} inputs: " + ", ".join(inputs.values()))
        number = found[0]
    others = ", ".join(f"mac:{n} is {name}" for n, name in inputs.items() if n != number)
    print(f"phone: microphone: {inputs.get(number, 'input ' + number)}" + (f" (--sound: {others})" if others else ""))
    print("phone: if no sound arrives, allow this terminal in System Settings > Privacy & Security > Microphone "
          "and open it again", flush=True)
    return f"mac:{number}"


def checkout(name):
    """Where the repository `name` is checked out, or where it is missed first."""
    places = [os.path.join(place, name) for place in (os.path.dirname(ROOT), os.path.expanduser("~/gen-pixel8"))]
    return next(filter(os.path.isdir, places), places[0])


def unpack(image, out):
    """Write the Android sparse image `image` (what fastboot takes) out as the
    disk it stands for; what it leaves out stays a hole."""
    with open(image, "rb") as f, open(out, "wb") as disk:
        magic, _, _, header, chunk_header, block, blocks, chunks, _ = struct.unpack("<IHHHHIIII", f.read(28))
        if magic != 0xed26ff3a:
            sys.exit(f"phone: {image} is not an Android sparse image")
        f.seek(header)
        for _ in range(chunks):
            kind, _, count, total = struct.unpack("<HHII", f.read(12))
            f.seek(chunk_header - 12, 1)
            left = total - chunk_header
            if kind == 0xcac1:
                while left:
                    data = f.read(min(left, 16 << 20))
                    if not data:
                        sys.exit(f"phone: {image} ends too early")
                    disk.write(data)
                    left -= len(data)
            elif kind == 0xcac2 and (fill := f.read(4)) != bytes(4):
                for _ in range(count):
                    disk.write(fill * (block // 4))
            elif kind in (0xcac2, 0xcac3):
                disk.seek(count * block, 1)
            else:
                f.seek(left, 1)  # a checksum
        disk.truncate(blocks * block)


def android(directory, state, reset):
    """qemu.py's options for the Android guest whose bundle and disk image are
    in `directory`. In `state` are its disk as new, made the first time, and
    the one it runs on, a clone of that which takes only what is written."""
    bundle = os.path.join(directory, "cf.bundle")
    base, disk, running = (os.path.join(state, "android." + n) for n in ("base", "disk", "running"))
    images = sorted(glob.glob(os.path.join(directory, "*.simg")), key=os.path.getmtime)
    if not os.path.exists(bundle) or not (images or os.path.exists(base)):
        sys.exit(f"phone: no Android guest in {directory}: it needs cf.bundle and a .simg (docs/hypervisor.md)")
    if not os.path.exists(base):
        print(f"phone: unpacking Android's disk from {images[-1]}", flush=True)
        unpack(images[-1], base + ".new")
        os.replace(base + ".new", base)
    if reset or not os.path.exists(disk):
        subprocess.run(["cp", "-c", base, disk + ".new"], check=True)
        os.replace(disk + ".new", disk)
    elif os.path.exists(running):
        print("phone: Android was cut off last time and mends its disk as it starts "
              "(if it does not come up: --android-reset)", flush=True)
    open(running, "w").close()
    return ["--guest", bundle, "--guest-disk", disk]


def android_off(port, state, limit=15):
    """Shut Android down, through its console and gen's debug bridge."""
    def guest(*words):
        device = adb_client.Device(f"127.0.0.1:{port}", timeout=5)
        try:
            return device.exec_out("guest", *words).decode(errors="replace")
        finally:
            device.sock.close()

    start = time.time()
    print("\nphone: shutting Android down, a few seconds (Ctrl-C again: at once)", flush=True)
    try:
        guest("type", "su 0 reboot -p")
        heard = False
        while "reboot: Power down" not in (said := guest("console", "2000")):
            heard = heard or "Received sys.powerctl" in said
            if time.time() - start > (limit if heard else 5):
                raise TimeoutError
            time.sleep(0.2)
        os.remove(os.path.join(state, "android.running"))
        print(f"phone: Android is off, after {time.time() - start:.1f} s", flush=True)
    except (OSError, KeyboardInterrupt):
        print("phone: Android did not shut down; it mends its disk at the next start", flush=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter,
                                 allow_abbrev=False)
    ap.add_argument("--install-model", metavar="GGUF", help="the model to install (docs/llm.md)")
    ap.add_argument("--state", default=os.path.join(ROOT, "tmp", "phone"), help="where its disks are kept")
    ap.add_argument("--gen-mic", default=checkout("gen-mic"), metavar="DIR")
    ap.add_argument("--gen-camera", default=checkout("gen-camera"), metavar="DIR")
    ap.add_argument("--sound", default="mac", help="what gen hears: mac (the input chosen in System Settings), mac:N, mac:NAME (part of its name), or wav:PATH")
    ap.add_argument("--picture", default="mac", help="what gen sees: mac, mac:N, image:PATH or testcard")
    ap.add_argument("--android", nargs="?", const=os.path.expanduser("~/gen-pixel8/cf"), metavar="DIR",
                    help="boot an Android guest too, from cf.bundle and the newest .simg in DIR (default ~/gen-pixel8/cf)")
    ap.add_argument("--android-reset", action="store_true", help="start Android as new: forget what its apps saved")
    args, more = ap.parse_known_args()

    # However this ends, `finally` below runs.
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, lambda *_: sys.exit(1))
    os.makedirs(args.state, exist_ok=True)
    os.chdir(ROOT)
    subprocess.run(["cargo", "build", "--quiet"], cwd="kernel", check=True)

    command = ["--interactive", "--window", "--accel", "hvf", "--el2", "--smp", "5", "--network", "user",
               "--disk", os.path.join(args.state, "store.img"),
               "--args", f"gen.utc_offset={time.localtime().tm_gmtoff // 60}"]
    model = os.path.join(args.state, "model.disk")
    if args.install_model:
        print("phone: installing the model", flush=True)
        subprocess.run([sys.executable, "tools/model_image.py", args.install_model, "--out", model + ".new"], check=True)
        os.replace(model + ".new", model)
    if os.path.exists(model):
        command += ["--model-disk", model]
    else:
        print("phone: no model: give --install-model once (docs/llm.md)", flush=True)

    if args.android:
        command += android(args.android, args.state, args.android_reset)

    helpers = []
    sockets = tempfile.mkdtemp()
    try:
        for name, directory, script, source in [
            ("mic", args.gen_mic, "gen_mic_source.py", args.sound),
            ("camera", args.gen_camera, "gen_camera_source.py", args.picture),
        ]:
            path = os.path.join(directory, "source", script)
            if not os.path.exists(path):
                print(f"phone: no {name}: {path} is not there", flush=True)
                continue
            if name == "mic":
                source = microphone(source, path)
            sock = os.path.join(sockets, name)
            options = ["--real-time"] if name == "mic" and source.startswith("wav:") else []
            helper = subprocess.Popen([sys.executable, path, "--listen", sock, *options, source],
                                      stdin=subprocess.DEVNULL)
            helpers.append(helper)
            while not os.path.exists(sock) and helper.poll() is None:
                time.sleep(0.05)
            if helper.poll() is None:
                command += [f"--{name}", sock]
            else:
                print(f"phone: no {name}: its source stopped", flush=True)
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        command += ["--bridge", str(port)]
        print(f"phone: debug bridge: adb connect 127.0.0.1:{port}", flush=True)
        qemu.main(command + more, (lambda: android_off(port, args.state)) if args.android else None)
        if args.android:
            print("phone: the window closed with Android running; it mends its disk at the next start. "
                  "Ctrl-C here shuts it down first", flush=True)
    except KeyboardInterrupt:
        pass
    finally:
        for helper in helpers:
            helper.terminate()
        for helper in helpers:
            helper.wait()
        shutil.rmtree(sockets, ignore_errors=True)


if __name__ == "__main__":
    main()
