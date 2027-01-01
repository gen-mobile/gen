#!/usr/bin/env python3
"""A stub body for gen to move (docs/motion.md), for tests.

Speaks `gen-motion/1` for a body of a few joints that go straight where
they are told, and draws one arm. Needs nothing beyond
Python. The body that moves like one is gen-motion's
(github.com/gen-mobile/gen-motion).

    tools/motion_stub.py SOCKET [--hold JOINT]   listen on a Unix socket (QEMU connects)

--hold keeps a joint where it is, as a hand on the user's arm would.
"""

import argparse
import json
import math
import os
import socket
import sys
import threading

PROTOCOL = "gen-motion/1"


class Stub:
    """A body: `drive(ms, joints)` returns its angles (tenths of a degree)
    and its parts as drawn; `name` is what it is called."""

    name = "motion_stub"

    def __init__(self, hold=None):
        self.angles = dict.fromkeys(("neckRotation", "leftShoulderAbduction", "rightShoulderAbduction",
                                     "rightShoulderRotation", "rightElbowFlexion"), 0)
        self.hold = hold

    def drive(self, ms, joints):
        for name, (angle, force) in joints.items():
            if name not in self.angles:
                raise ValueError(f"no joint {name}")
            if ms and force > 0 and name != self.hold:
                self.angles[name] = angle
        return self.angles, self.parts()

    def points(self):
        """Millimetres forward, left and up from the floor between the feet."""
        return {"nose": [120, 0, 1590]}

    def parts(self):
        x, y, parts = 700, 700, [[800, 700, 800, 1200, 120, 60], [800, 480, 800, 500, 90, 80]]
        turn = math.radians(self.angles["rightShoulderAbduction"] / 10)
        for bend in (0, math.radians(self.angles["rightElbowFlexion"] / 10)):
            turn += bend
            nx, ny = x - round(280 * math.sin(turn)), y + round(280 * math.cos(turn))
            parts.append([x, y, nx, ny, 40, 90])
            x, y = nx, ny
        return parts


def reply_to(request, body):
    kind, base = request.get("type"), {"id": request.get("id")}
    if kind == "hello":
        if request.get("protocol") != PROTOCOL:
            return {**base, "type": "error", "error": f"speaks {PROTOCOL} only"}
        return {**base, "type": "hello", "protocol": PROTOCOL, "source": body.name}
    if kind == "drive":
        try:
            angles, parts = body.drive(int(request["ms"]), request["joints"])
        except (KeyError, TypeError, ValueError) as e:
            return {**base, "type": "error", "error": str(e)}
        return {**base, "type": "body", "angles": angles, "parts": parts, "points": body.points()}
    return {**base, "type": "error", "error": f"unknown request type {kind!r}"}


def serve(conn, body, record=None):
    buf = b""
    with conn:
        while chunk := conn.recv(65536):
            buf += chunk
            while b"\n" in buf:
                line, buf = buf.split(b"\n", 1)
                try:
                    request = json.loads(line)
                except ValueError:
                    continue  # a terminal's noise
                reply = reply_to(request, body)
                if record:
                    record.write(json.dumps({"request": request, "angles": reply.get("angles")}) + "\n")
                    record.flush()
                conn.sendall(json.dumps(reply, separators=(",", ":")).encode() + b"\n")


def listen(path, body, record=None):
    """Listen on `path` in a thread; serve whoever connects."""
    srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    srv.bind(path)
    srv.listen(1)

    def accept():
        while True:
            conn, _ = srv.accept()
            serve(conn, body, record)

    threading.Thread(target=accept, daemon=True).start()


def main(doc, make):
    ap = argparse.ArgumentParser(description=doc, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("socket")
    ap.add_argument("--hold", metavar="JOINT", help="hold this joint where it is")
    ap.add_argument("--record", type=argparse.FileType("w"), metavar="FILE",
                    help="write every command and the angles it led to, a line of JSON each")
    args = ap.parse_args()
    if os.path.exists(args.socket):
        os.unlink(args.socket)
    listen(args.socket, make(args.hold), args.record)
    print(f"{make.__name__}: a body is on {args.socket}", file=sys.stderr, flush=True)
    threading.Event().wait()


if __name__ == "__main__":
    main(__doc__, Stub)
