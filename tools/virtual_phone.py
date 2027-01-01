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
"""

import argparse
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time

import qemu

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def microphone(sound, source):
    """Say which of the Mac's inputs gen listens to. An older gen-mic's `mac`
    is the first one, which may be an app's virtual device, and not the one
    the user chose: then name that one."""
    if not re.fullmatch(r"mac(:\d+)?", sound):
        return sound
    newer = subprocess.run([sys.executable, source, "--inputs"], capture_output=True, text=True)
    if newer.returncode == 0:
        return chosen_input(dict(re.findall(r"mac:(\d+) (.+)", newer.stdout)), sound[4:] or "0")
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
    others = ", ".join(f"mac:{n} is {name}" for n, name in inputs.items() if n != number)
    print(f"phone: microphone: {inputs.get(number, 'input ' + number)}" + (f" (--sound: {others})" if others else ""))
    print("phone: if no sound arrives, allow this terminal in System Settings > Privacy & Security > Microphone "
          "and open it again", flush=True)
    return f"mac:{number}"


def checkout(name):
    """Where the repository `name` is checked out, or where it is missed first."""
    places = [os.path.join(place, name) for place in (os.path.dirname(ROOT), os.path.expanduser("~/gen-pixel8"))]
    return next(filter(os.path.isdir, places), places[0])


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter,
                                 allow_abbrev=False)
    ap.add_argument("--install-model", metavar="GGUF", help="the model to install (docs/llm.md)")
    ap.add_argument("--state", default=os.path.join(ROOT, "tmp", "phone"), help="where its disks are kept")
    ap.add_argument("--gen-mic", default=checkout("gen-mic"), metavar="DIR")
    ap.add_argument("--gen-camera", default=checkout("gen-camera"), metavar="DIR")
    ap.add_argument("--sound", default="mac", help="what gen hears: mac (the input chosen in System Settings), mac:N, or wav:PATH")
    ap.add_argument("--picture", default="mac", help="what gen sees: mac, mac:N, image:PATH or testcard")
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
        qemu.main(command + more)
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
