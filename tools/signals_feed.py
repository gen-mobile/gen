#!/usr/bin/env python3
"""Send mail and calendar files to gen, as the apps that hold them would.

gen has no mail or calendar account of its own. This reads what other
programs export and hands it to gen's inbox over the debug bridge
(`adb shell signal`, docs/anticipation.md): an mbox or .eml
file, and an iCalendar .ics file. gen asks the user before anything reads
them. Recurring events are sent for their first date only.

  tools/signals_feed.py --port 5555 --mail inbox.mbox --calendar week.ics
"""

import argparse
import datetime
import email
import email.policy
import json
import mailbox
import os
import re
import sys
import time
import zoneinfo

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

MAX_TEXT = 400  # gen keeps 200 characters


def one_line(text):
    return re.sub(r"\s+", " ", text).strip()


def mail_signal(message):
    body = message.get_body(("plain",))
    try:
        text = body.get_content() if body else ""
    except (LookupError, ValueError):  # an unknown or broken charset
        text = ""
    sender = message["from"].addresses if message["from"] else ()
    return "mail", {
        "from": (sender[0].display_name or sender[0].addr_spec) if sender else "unknown",
        "subject": one_line(str(message["subject"] or "")),
        "text": one_line(text)[:MAX_TEXT],
    }


def mails(path):
    """The signals in a mailbox (mbox) or a single message (.eml)."""
    with open(path, "rb") as f:
        mbox = f.read(5) == b"From "
    if not mbox:
        with open(path, "rb") as f:
            return [mail_signal(email.message_from_binary_file(f, policy=email.policy.default))]
    box = mailbox.mbox(path, create=False)
    return [mail_signal(email.message_from_bytes(box.get_bytes(k), policy=email.policy.default)) for k in box.keys()]


def when(params, value):
    """Seconds since 1970 of a DTSTART or DTEND (RFC 5545, 3.3.4 and 3.3.5)."""
    zone = re.search(r'TZID="?([^";:]+)', params)
    if re.fullmatch(r"\d{8}", value):
        return int(time.mktime(time.strptime(value, "%Y%m%d")))
    parsed = datetime.datetime.strptime(value.rstrip("Z"), "%Y%m%dT%H%M%S")
    if value.endswith("Z"):
        parsed = parsed.replace(tzinfo=datetime.timezone.utc)
    elif zone:
        parsed = parsed.replace(tzinfo=zoneinfo.ZoneInfo(zone.group(1)))
    return int(parsed.timestamp())


def unescape(text):
    return re.sub(r"\\(.)", lambda m: " " if m.group(1) in "nN" else m.group(1), text)


def events(path, now):
    """The signals in an iCalendar file, without the events that are over."""
    with open(path, encoding="utf-8", newline="") as f:
        lines = re.sub(r"\r?\n[ \t]", "", f.read()).splitlines()
    found, inside, event = [], [], {}
    for line in lines:
        name, _, value = line.partition(":")
        name, _, params = name.partition(";")
        name = name.upper()
        if name == "BEGIN":
            inside.append(value.upper())
            if inside[-1] == "VEVENT":
                event = {}
        elif name == "END":
            if inside and inside.pop() == "VEVENT" and "start" in event:
                event.setdefault("end", event["start"] + 3600)
                event.setdefault("title", "(no title)")
                if event["end"] > now:
                    found.append(("calendar", event))
        elif inside and inside[-1] == "VEVENT":  # not in an alarm inside it
            if name == "SUMMARY":
                event["title"] = one_line(unescape(value))
            elif name == "LOCATION":
                event["place"] = one_line(unescape(value))
            elif name in ("DTSTART", "DTEND"):
                # A quoted parameter may hold the colon that ended `name`.
                event["start" if name == "DTSTART" else "end"] = when(params, value.rsplit(":", 1)[-1])
    return sorted(found, key=lambda s: s[1]["start"])


def send(device, signals):
    for package, signal in signals:
        out = device.shell("signal", package, json.dumps(signal, ensure_ascii=False)).decode().strip()
        if out:
            raise RuntimeError(out)


def main():
    import bridge_check
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--port", type=int, default=5555, help="the bridge's TCP port (tools/qemu.py --bridge)")
    ap.add_argument("--mail", action="append", default=[], metavar="FILE", help="an mbox or .eml file")
    ap.add_argument("--calendar", action="append", default=[], metavar="FILE", help="an .ics file")
    args = ap.parse_args()
    # gen keeps the newest 16 of each.
    found = [s for path in args.mail for s in mails(path)][-16:]
    found += sorted((s for path in args.calendar for s in events(path, time.time())), key=lambda s: s[1]["start"])[:16]
    send(bridge_check.connect(args.port), found)
    print(f"sent {len(found)} signal(s)")


if __name__ == "__main__":
    main()
