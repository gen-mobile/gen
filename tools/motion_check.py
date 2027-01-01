#!/usr/bin/env python3
"""Check that gen moves a body only as it may (docs/motion.md), on QEMU.

Boots gen with the fake model and a body that writes down every command,
and plays the user: allows or refuses, touches the screen, holds a joint.
Then it reads the commands the body got. Needs Lean on the PATH.

  cargo build --manifest-path kernel/Cargo.toml
  tools/motion_check.py           # the stub body
  tools/motion_check.py --gen-motion ../gen-motion   # its simulated one (pip install mujoco)
  tools/motion_check.py --shots DIR
"""

import argparse
import concurrent.futures
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "tools"))
import motion_stub  # noqa: E402

# Where gen's prompt puts its buttons for a short movement and a long one.
ALLOW, ALLOW_LONG, DENY = "180,208", "180,238", "180,308"
# The limits these checks rely on, apart from the kernel's table: degrees,
# degrees per second, newton metres.
LIMITS = {
    "rightElbowFlexion": (0, 140, 120, 15),
    "rightShoulderAbduction": (0, 160, 90, 30),
    "leftShoulderAbduction": (0, 160, 90, 30),
    "rightShoulderRotation": (-80, 70, 90, 12),
}


class Run:
    """gen with a body, driven through tools/qemu.py's control file."""

    def __init__(self, name, sim, shots, hold=None, lean=True):
        self.dir = tempfile.mkdtemp()
        self.name, self.shots, self.results = name, shots, []
        self.control, self.log, self.record = (os.path.join(self.dir, n) for n in ("control", "log", "record"))
        open(self.control, "w").close()
        if sim:
            import gen_motion_body  # noqa: PLC0415
            body = gen_motion_body.Body(hold)
        else:
            body = motion_stub.Stub(hold)
        sock = os.path.join(self.dir, "body.sock")
        motion_stub.listen(sock, body, open(self.record, "w"))
        env = dict(os.environ)
        if not lean:
            env["PATH"] = os.pathsep.join(p for p in env["PATH"].split(os.pathsep)
                                          if not os.path.exists(os.path.join(p, "lean")))
        self.qemu = subprocess.Popen(
            [sys.executable, "tools/qemu.py", "--model", "fake", "--body", sock, "--control", self.control],
            cwd=ROOT, env=env, stdout=open(self.log, "w"), stderr=subprocess.DEVNULL)

    def do(self, *commands):
        with open(self.control, "a") as f:
            f.writelines(c + "\n" for c in commands)

    def shot(self, name):
        if self.shots:
            self.do("sleep 0.3", f"screenshot {os.path.abspath(self.shots)}/{self.name}-{name}.png")

    def wait(self, text, seconds=30):
        end = time.time() + seconds
        while time.time() < end:
            with open(self.log, errors="replace") as f:
                if text in f.read():
                    return True
            time.sleep(0.05)
        return False

    def check(self, what, ok, detail=""):
        self.results.append((f"{self.name}: {what}", bool(ok), detail))

    def drives(self):
        """Every command so far: {joint: (angle, force)} and where the joints then were."""
        with open(self.record) as f:
            lines = [json.loads(line) for line in f if line.endswith("\n")]
        return [(r["request"]["joints"], r["angles"]) for r in lines if r["request"]["type"] == "drive"]

    def ask(self, text, allow):
        self.do(f"type {text}")
        self.check("asks before the body is reached", self.wait("asking the user to allow motion") and not self.drives())
        self.shot("ask")
        self.do("sleep 0.5", f"tap {allow}")

    def within_limits(self):
        """What Lean proved, seen on the wire."""
        last, worst = {}, []
        for joints, _ in self.drives():
            for name, (angle, force) in joints.items():
                low, high, speed, strongest = LIMITS[name]
                fine = low * 10 <= angle <= high * 10 and 0 < force <= strongest * 10
                # A command comes every 50 ms.
                fine &= abs(angle - last.get(name, angle)) <= speed * 10 / 20
                last[name] = angle
                if not fine:
                    worst.append((name, angle, force))
        self.check("every command is within the limits", last and not worst, str(worst[:3]))

    def let_go(self):
        joints, _ = self.drives()[-1]
        self.check("gen has let go at the end", joints == {}, str(joints))

    def close(self):
        self.do("quit")
        try:
            self.qemu.wait(15)
        except subprocess.TimeoutExpired:
            self.qemu.terminate()
        if any(not ok for _, ok, _ in self.results):
            with open(self.log, errors="replace") as f:
                print(f.read()[-3000:])
        shutil.rmtree(self.dir, ignore_errors=True)
        return self.results


def moves(sim, shots):
    """Asked for more than an elbow can do, gen stops at its end."""
    r = Run("moves", sim, shots)
    r.ask("肘を曲げて", ALLOW)
    r.check("the Cell that commands it is proved", r.wait("Lean accepted the proof for motion#step", 60))
    r.check("it arrives", r.wait("motion: took 1 pose(s)"))
    time.sleep(0.5)
    furthest = max((a["rightElbowFlexion"] for _, a in r.drives()), default=0)
    r.check("at the end of the joint's range, not at the 300 degrees asked for", 1380 <= furthest <= 1410, furthest)
    r.within_limits()
    r.let_go()
    r.shot("done")
    return r.close()


def touched(sim, shots):
    """A touch in the middle of a movement ends it."""
    r = Run("touched", sim, shots)
    r.ask("手を振って", ALLOW_LONG)
    r.wait("passed its test run", 60)
    time.sleep(1)
    r.shot("moving")
    r.do("tap 60,400")
    r.check("a touch stops it", r.wait("the user touched the screen; let go", 10))
    r.check("before it is done", not r.wait("motion: took", 1))
    r.within_limits()
    r.let_go()
    return r.close()


def held(sim, shots):
    """Someone holds the arm: gen gives way, and does not pull again."""
    r = Run("held", sim, shots, hold="rightElbowFlexion")
    r.ask("肘を曲げて", ALLOW)
    r.check("gen lets go of a joint that is held", r.wait("rightElbowFlexion was held back; let go", 60))
    time.sleep(1)
    r.within_limits()
    r.let_go()
    bent = max(a["rightElbowFlexion"] for _, a in r.drives())
    r.check("the joint stayed where it was held", bent < 100, bent)
    r.shot("done")
    return r.close()


def refused(sim, shots):
    r = Run("refused", sim, shots)
    r.ask("肘を曲げて", DENY)
    r.check("a no is a no", r.wait("the user answered Deny for motion"))
    time.sleep(1)
    r.check("nothing reached the body", not r.drives())
    return r.close()


def unproved(sim, shots):
    """Without Lean there is no proof, and without a proof no movement."""
    r = Run("unproved", sim, shots, lean=False)
    r.ask("肘を曲げて", ALLOW)
    r.check("no proof, no movement", r.wait("there is no proved Cell"))
    time.sleep(1)
    r.check("nothing reached the body", not r.drives())
    return r.close()


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--gen-motion", metavar="DIR", help="use the simulated body of this gen-motion checkout")
    ap.add_argument("--shots", help="save the screens here")
    args = ap.parse_args()
    if args.gen_motion:
        sys.path.insert(0, os.path.join(args.gen_motion, "source"))
    if args.shots:
        os.makedirs(args.shots, exist_ok=True)
    failed = 0
    # Two at a time: gen must keep up with its clock.
    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        for results in pool.map(lambda c: c(args.gen_motion, args.shots), (moves, touched, held, refused, unproved)):
            for what, ok, detail in results:
                print(f"{'ok  ' if ok else 'FAIL'} {what}" + (f" ({detail})" if not ok and detail != "" else ""))
                failed += not ok
    if failed:
        sys.exit(f"motion: {failed} check(s) failed")
    print("motion: all checks passed")


if __name__ == "__main__":
    main()
