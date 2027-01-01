#!/usr/bin/env python3
"""A made-up body for gen: minutes of heart rate and sleep.

Stands in for a watch or a chest strap until gen has one. It makes the
minutes of a day that could be real (heart rate falls in deep sleep, rises
on waking and on the stairs) and hands them to gen over the debug bridge,
as `adb shell signal body` (docs/anticipation.md). The same seed makes the
same body. No data of a real person is in it.

  tools/body_sim.py short-night --port 5555
  tools/body_sim.py --print racing-heart
"""

import argparse
import json
import math
import os
import random
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

CHUNK = 120  # minutes in one signal


def awake(rng, minutes, bpm=72, still=False):
    return [[round(rng.gauss(bpm + (0 if still else 12), 4)), int(still or rng.random() < 0.3), 0] for _ in range(minutes)]


def asleep(rng, minutes, bpm=56):
    """About 90 minutes from deep sleep to light and back."""
    return [[round(bpm + 5 * math.sin(2 * math.pi * i / 90) + rng.gauss(0, 2)), 1, 1] for i in range(minutes)]


def night(rng, minutes, wake_ups=2):
    """An evening, a night with short wake-ups, and the next 40 minutes."""
    day = awake(rng, 90)
    part = minutes // (wake_ups + 1)
    for i in range(wake_ups):
        day += asleep(rng, part) + awake(rng, rng.randrange(3, 12), still=True)
    return day + asleep(rng, minutes - part * wake_ups) + awake(rng, 40)


def racing(rng, minutes, still):
    return [[rng.randrange(124, 142), int(still), 0] for _ in range(minutes)]


SCENES = {
    "short-night": lambda rng: night(rng, 265),
    "full-night": lambda rng: night(rng, 440),
    "racing-heart": lambda rng: awake(rng, 30) + racing(rng, 14, True) + awake(rng, 5),
    "exercise": lambda rng: awake(rng, 30) + racing(rng, 40, False) + awake(rng, 10),
}


def signals(scene, last=None, seed=1):
    """The signals of `scene`, whose last minute is `last` (now)."""
    samples = SCENES[scene](random.Random(seed))
    first = (int(time.time()) // 60 if last is None else last) - len(samples) + 1
    return [("body", {"minute": first + i, "samples": samples[i:i + CHUNK]}) for i in range(0, len(samples), CHUNK)]


def main():
    import bridge_check
    import signals_feed
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("scene", choices=sorted(SCENES))
    ap.add_argument("--port", type=int, default=5555, help="the bridge's TCP port (tools/qemu.py --bridge)")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--print", action="store_true", help="print the signals instead of sending them")
    args = ap.parse_args()
    found = signals(args.scene, seed=args.seed)
    if args.print:
        for package, signal in found:
            print(package, json.dumps(signal))
        return
    signals_feed.send(bridge_check.connect(args.port), found)
    print(f"sent {sum(len(s['samples']) for _, s in found)} minutes")


if __name__ == "__main__":
    main()
