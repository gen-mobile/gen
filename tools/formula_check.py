#!/usr/bin/env python3
"""Check how gen turns a small model's formulas into Cells by itself.

With a small model on the device, gen compiles formulas (a few lines of
Python, kernel/src/formula.rs) to machine code without a host. Nothing on the
device checks that compiler, so this does, against three others:

1. tools/pcc.py and clang, the compiler tools/pcc_selftest.py tests against
   Lean: the same bytes for random programs, and the same runtime.
2. Python: the Cell, run in an emulator, gives what Python gives for the same
   source and arguments.
3. Lean (without --no-lean): the program does what gen read in the formula,
   and its Cell returns what the program means.

Usage: tools/formula_check.py [--programs N] [--seed S] [--no-lean]
       tools/formula_check.py --runtime   # write kernel/src/cell_runtime.bin
Needs clang and `pip install unicorn`; for 3, Lean (proofs/README.md).
"""

import argparse
import datetime
import json
import math
import os
import random
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pcc  # noqa: E402
import pcc_selftest  # noqa: E402
from model_bridge import assemble  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RUNTIME = os.path.join(ROOT, "kernel", "src", "cell_runtime.bin")
TODAY = 20818  # 2026-12-31

# Name, source, arguments for the first call, arguments for later ones.
FORMULAS = [
    ("tip", 'def tip(bill, percent):\n    return {"tip": bill * percent / 100}',
     {"bill": 48, "percent": 15}, [{"bill": 48.5, "percent": 12.5}, {"bill": -3, "percent": 7}]),
    ("bmi", 'def bmi(height_cm, weight_kg):\n    m = height_cm / 100\n    bmi = weight_kg / m ** 2\n'
            '    if bmi < 18.5:\n        kind = "thin"\n    elif bmi < 25:\n        kind = "usual"\n    else:\n'
            '        kind = "heavy"\n    return {"bmi": round(bmi, 1), "kind": kind}',
     {"height_cm": 172, "weight_kg": 65}, [{"height_cm": 150, "weight_kg": 90}, {"height_cm": 181.5, "weight_kg": 55.2}]),
    ("celsius", "def celsius(f):\n    return {\"c\": (f - 32) * 5 / 9}", {"f": 100}, [{"f": -40}, {"f": 98.6}]),
    ("share", 'def share(total, people):\n    return {"shares": [total // people + (1 if i < total % people else 0) for i in range(people)]}',
     {"total": 1000, "people": 3}, [{"total": 7, "people": 5}]),
    ("average", 'def average(scores):\n    return {"mean": sum(scores) / len(scores), "best": max(scores), "worst": min(scores)}',
     {"scores": [72, 85, 90]}, [{"scores": [5]}, {"scores": [-1, 2.5, 7, 7, 3]}]),
    ("leap", 'def leap(year):\n    return {"leap": year % 4 == 0 and (year % 100 != 0 or year % 400 == 0)}',
     {"year": 2028}, [{"year": 1900}, {"year": 2000}, {"year": 2027}]),
    ("weekday", 'def weekday(year, month, day):\n    names = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"]\n'
                '    return {"weekday": names[days(year, month, day) % 7]}',
     {"year": 2026, "month": 12, "day": 24}, [{"year": 2000, "month": 2, "day": 29}, {"year": 1969, "month": 7, "day": 20}]),
    ("until", 'def until(date):\n    return {"days": date - today()}', {"date": "2027-08-01"}, [{"date": "2026-02-28"}]),
    ("fare", 'def fare(km, kind):\n    rate = {"bus": 20, "train": 35.5}[kind]\n    return {"yen": max(210, km * rate)}',
     {"km": 12, "kind": "train"}, [{"km": 3, "kind": "bus"}]),
    ("dice", 'def dice(count):\n    return {"rolls": [min(1, random(1, 6)) + i for i in range(count)]}', {"count": 2}, [{"count": 16}]),
    ("time", 'def time(distance, speed):\n    h = distance / speed\n    hours = int(h)\n    return {"hours": hours, "minutes": int((h - hours) * 60)}',
     {"distance": 250, "speed": 80}, [{"distance": 99, "speed": 7}]),
]


def check(ok, what):
    if not ok:
        raise SystemExit(f"formula check: {what}")


def build():
    run = subprocess.run(["cargo", "build", "--quiet", "--example", "formula", "--message-format", "json"],
                         cwd=os.path.join(ROOT, "verify"), stdout=subprocess.PIPE, text=True, check=True)
    for line in run.stdout.splitlines():
        found = json.loads(line)
        if found.get("executable") and found["target"]["name"] == "formula":
            return found["executable"]
    raise SystemExit("cargo did not say where the example is")


def ask(binary, requests):
    text = "".join(json.dumps(r) + "\n" for r in requests)
    run = subprocess.run([binary], input=text, capture_output=True, text=True, check=True)
    return [json.loads(line) for line in run.stdout.splitlines()]


def runtime():
    return assemble(pcc.RUNTIME)


def in_python(source, args):
    """What Python itself returns for the formula."""
    def days(y, m, d):
        return (datetime.date(int(y), int(m), int(d)) - datetime.date(1970, 1, 1)).days
    scope = {"days": days, "today": lambda: TODAY, "pi": math.pi, "random": random.randint}
    exec(source, scope)  # one of FORMULAS above, never a model's
    given = {k: days(*v.split("-")) if isinstance(v, str) and re.fullmatch(r"\d+-\d+-\d+", v) else v for k, v in args.items()}
    return scope[re.match(r"def (\w+)", source)[1]](**given)


def same(a, b):
    """gen shows at most four decimals more than it is asked for."""
    if isinstance(a, dict):
        return isinstance(b, dict) and a.keys() == b.keys() and all(same(a[k], b[k]) for k in a)
    if isinstance(a, list):
        return isinstance(b, list) and len(a) == len(b) and all(map(same, a, b))
    if isinstance(a, (str, bool)) or isinstance(b, (str, bool)):
        return a == b
    return abs(a - b) <= 0.00005 + 1e-9


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--programs", type=int, default=150)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--no-lean", action="store_true")
    ap.add_argument("--runtime", action="store_true", help="write the runtime instead of checking it")
    opts = ap.parse_args()
    if opts.runtime:
        with open(RUNTIME, "wb") as f:
            f.write(runtime())
        return 0
    with open(RUNTIME, "rb") as f:
        check(f.read() == runtime(), "kernel/src/cell_runtime.bin is not pcc.RUNTIME; run with --runtime")
    binary = build()

    rng = random.Random(opts.seed)
    programs = [pcc_selftest.rand_program(rng) for _ in range(opts.programs)]
    with ThreadPoolExecutor(os.cpu_count()) as pool:
        wanted = list(pool.map(lambda p: assemble(pcc.compile_program(p)).hex(), programs))
    for p, want, got in zip(programs, wanted, ask(binary, [{"program": p} for p in programs])):
        check(got.get("code") == want, f"other bytes than pcc.py's for {json.dumps(p)}: {got}")
    print(f"formula check: {len(programs)} random programs compile to the same bytes as with pcc.py and clang")

    calls = 0
    first = []
    for name, source, args, more in FORMULAS:
        for i, a in enumerate([args] + more):
            got = ask(binary, [{"source": source, "args": a, "today": TODAY}])[0]
            check("code" in got, f"{name} {a}: {got}")
            raw = pcc_selftest.run_cell(bytes.fromhex(got["code"]), got["rawArgs"])
            check(raw == got["raw"], f"{name} {a}: the Cell gives {raw}, the program means {got['raw']}")
            want = in_python(source, a)
            check(same(want, got["result"]), f"{name} {a}: {got['result']}, in Python {want}")
            calls += 1
            if i == 0:
                first.append((name, got))
    print(f"formula check: {calls} calls of {len(FORMULAS)} formulas give what Python gives")

    if opts.no_lean:
        return 0

    def prove(item):
        name, got = item
        test_args = dict(zip(got["spec"]["params"], got["rawArgs"]))
        proved = pcc.prove(f"check#{name}", got["program"], got["proof"], test_args, got["spec"])
        check(proved["expected"] == got["raw"], f"{name}: Lean says {proved['expected']}, gen {got['raw']}")
        check(assemble(proved["asm"]).hex() == got["code"], f"{name}: the proved program has other code")
    with ThreadPoolExecutor(os.cpu_count()) as pool:
        list(pool.map(prove, first))
    print(f"formula check: Lean proves {len(first)} formulas, and gives the same results and code")
    return 0


if __name__ == "__main__":
    sys.exit(main())
