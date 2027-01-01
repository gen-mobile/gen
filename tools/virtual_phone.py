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
from checkouts of gen-mic and gen-camera beside this one, or from
--gen-mic and --gen-camera.
"""

import argparse
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time

import qemu

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def main():
    beside = os.path.dirname(ROOT)
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter,
                                 allow_abbrev=False)
    ap.add_argument("--install-model", metavar="GGUF", help="the model to install (docs/llm.md)")
    ap.add_argument("--state", default=os.path.join(ROOT, "tmp", "phone"), help="where its disks are kept")
    ap.add_argument("--gen-mic", default=os.path.join(beside, "gen-mic"), metavar="DIR")
    ap.add_argument("--gen-camera", default=os.path.join(beside, "gen-camera"), metavar="DIR")
    ap.add_argument("--sound", default="mac", help="gen-mic's input: mac[:N], or wav:PATH to play a recording")
    ap.add_argument("--picture", default="mac", help="gen-camera's input")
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
