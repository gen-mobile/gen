#!/usr/bin/env python3
"""Check anticipation (docs/anticipation.md) end to end on QEMU.

Boots gen with the fake model and the debug bridge, then plays the parts
of an app and the user: a notification comes in (`adb shell notify`), gen
asks once whether it may read notifications, proposes an Intent, and runs
it only when the user taps the proposal. Also: a notification that calls
for nothing proposes nothing, "Not now" runs nothing, and after "Don't
allow" gen never reads or asks again. Last, notifications of an app
behind the stub provider (`--provider stub`), as an Android guest's apps
would send them: what was there before gen asked is never proposed from.
Mail and the calendar (from a mail file and an .ics file, through
tools/signals_feed.py) are asked about each by itself.

Last, a made-up body (tools/body_sim.py), which needs Lean on the PATH.

  cargo build --manifest-path kernel/Cargo.toml
  tools/anticipation_check.py [--shots DIR]
"""

import argparse
import json
import os
import signal
import subprocess
import sys
import tempfile
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "tools"))
import body_sim as body  # noqa: E402
import bridge_check as b  # noqa: E402
import signals_feed as feed  # noqa: E402

# Where gen's own screens put their buttons (360 x 720 surface).
ALLOW, DENY = (180, 178), (180, 278)
MAIL_ALLOW, CALENDAR_ALLOW, BODY_ALLOW = ALLOW, ALLOW, (180, 200)
FIRST_PROPOSAL, NOT_NOW = (180, 78), (180, 186)


def boot(*extra, env=None):
    port = b.free_port()
    proc = subprocess.Popen([sys.executable, "tools/qemu.py", "--model", "fake", "--bridge", str(port),
                             "--seconds", "300", *extra], cwd=ROOT, env=env, start_new_session=True,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    d = b.connect(port)
    b.wait_for(d, "gen: nothing is installed", 60)
    return proc, d


def stop(proc):
    """qemu.py and the QEMU it started."""
    os.killpg(proc.pid, signal.SIGKILL)
    proc.wait()


def log(d):
    return d.shell("dmesg").decode(errors="replace")


def tap(d, xy):
    d.shell("input", "tap", str(xy[0]), str(xy[1]))


def check_mail_and_calendar(shot):
    """Each source has its own prompt; an event about to start is a signal."""
    proc, d = boot()
    try:
        with tempfile.TemporaryDirectory() as tmp:
            mail, ics = os.path.join(tmp, "dinner.eml"), os.path.join(tmp, "week.ics")
            with open(mail, "w") as f:
                f.write("From: =?utf-8?B?5L2Q6Jek?= <sato@example.com>\nSubject: Saturday\n"
                        "Content-Type: text/plain; charset=utf-8\n\n土曜の19時に夕食はどう?\n")
            feed.send(d, feed.mails(mail))
            b.check("asks before reading mail", b.wait_for(d, "asking the user whether gen may read mail"))
            shot(d, "6-mail-ask")
            tap(d, MAIL_ALLOW)
            b.check("proposes from mail", b.wait_for(d, "anticipation: 1 signal(s), 1 proposal(s)"))
            shot(d, "7-mail-proposals")
            tap(d, FIRST_PROPOSAL)
            b.check("a tap runs the mail's proposal", b.wait_for(d, 'accepted the proposal "夕食の予定をカレンダーに入れて"'))
            now = time.time()
            utc = lambda t: time.strftime("%Y%m%dT%H%M%SZ", time.gmtime(t))  # noqa: E731
            event = "BEGIN:VEVENT\r\nSUMMARY:{}\r\nDTSTART:{}\r\nDTEND:{}\r\nEND:VEVENT\r\n"
            with open(ics, "w", newline="") as f:
                f.write("BEGIN:VCALENDAR\r\n"
                        + event.format("昨日の会議", utc(now - 90000), utc(now - 86400))
                        + event.format("引っ越しの\r\n 下見", utc(now + 1808), utc(now + 5400)) + "END:VCALENDAR\r\n")
            feed.send(d, feed.events(ics, now))
            b.check("the calendar has its own prompt",
                    b.wait_for(d, "asking the user whether gen may read calendar"))
            tap(d, CALENDAR_ALLOW)
            b.check("a far event proposes nothing", b.wait_for(d, "anticipation: 1 signal(s), 0 proposal(s)"))
            b.check("30 minutes before, it is a signal again", b.wait_for(d, "an event is about to start", 30))
            time.sleep(2)
            b.check("proposes before the event", log(d).count("anticipation: 1 signal(s), 1 proposal(s)") == 2)
            shot(d, "8-event-proposals")
            feed.send(d, feed.events(ics, time.time()))
            time.sleep(1)
            b.check("an event sent twice is one signal", log(d).count("from calendar") == 2)
    finally:
        stop(proc)


def check_body(shot):
    """Made-up minutes of a body become a state only through a proved Cell,
    and neither they nor the state reach the model outside gen."""
    minute = int(time.time()) // 60
    with tempfile.TemporaryDirectory() as tmp:
        seen = os.path.join(tmp, "requests.jsonl")
        proc, d = boot(env=dict(os.environ, GEN_FAKE_LOG=seen))
        try:
            ahead = {"title": "定例会議", "start": int(time.time()) + 7200, "end": int(time.time()) + 9000}
            feed.send(d, [("calendar", ahead)])
            b.wait_for(d, "asking the user whether gen may read calendar")
            tap(d, CALENDAR_ALLOW)
            b.wait_for(d, "anticipation: 1 signal(s), 0 proposal(s)")
            feed.send(d, body.signals("full-night", minute - 800))
            b.check("asks before reading the body", b.wait_for(d, "asking the user whether gen may read body"))
            b.check("no Cell for it before the answer", "body#reduce" not in log(d))
            shot(d, "9-body-ask")
            tap(d, BODY_ALLOW)
            b.check("reduced by a proved Cell only", b.wait_for(d, "Lean accepted the proof for body#reduce", 60))
            time.sleep(4)
            b.check("a full night says nothing", "from body" not in log(d))
            feed.send(d, body.signals("short-night", minute - 300))
            b.check("a short night is one signal", b.wait_for(d, "from body", 30))
            b.check("proposes for a short night", b.wait_for(d, "anticipation: 1 signal(s), 1 proposal(s)"))
            shot(d, "10-short-night")
            tap(d, NOT_NOW)
            feed.send(d, body.signals("exercise", minute - 100))
            time.sleep(4)
            b.check("exercise says nothing", log(d).count("from body") == 1)
            feed.send(d, body.signals("racing-heart", minute))
            time.sleep(4)
            b.check("a racing heart while still is one signal", log(d).count("from body") == 2)
            shot(d, "11-racing-heart")
            with open(seen) as f:
                requests = [json.loads(line) for line in f]
            # Everything but the request to write the Cell, which holds the
            # spec and a made-up minute.
            cell = [r for r in requests if r["system"].startswith("You write proof-carrying Cells")]
            rest = json.dumps([r for r in requests if r not in cell], ensure_ascii=False)
            b.check("the model outside saw the calendar", "定例会議" in rest)
            leaks = [w for w in ("body", "shortNight", "racingHeart", "睡眠", "心拍", "less than 5", "bpm") if w in rest]
            b.check("and nothing of the body", not leaks, ", ".join(leaks))
            b.check("the Cell was written from made-up minutes",
                    len(cell) == 1 and '"awake":29,"bpm":121,"racing":9,"slept":250' in cell[0]["messages"][0]["content"])
            lines = [line for line in log(d).splitlines() if "passed its test run" not in line]
            b.check("nor is it in the log", not any(w in line for line in lines
                                                    for w in ("shortNight", "睡眠", "心拍", "samples")))
        finally:
            stop(proc)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--shots", help="save the screens here")
    args = ap.parse_args()

    def shot(d, name):
        if args.shots:
            time.sleep(1)
            os.makedirs(args.shots, exist_ok=True)
            b.png(d.exec_out("screencap", "-p")).save(os.path.join(args.shots, name + ".png"))

    proc, d = boot()
    try:
        d.shell("notify", "冷蔵庫", "牛乳が残りわずかです")
        b.check("asks before reading", b.wait_for(d, "asking the user whether gen may read notifications"))
        b.check("nothing read before the answer", "anticipation:" not in log(d))
        shot(d, "1-ask")
        tap(d, ALLOW)
        b.check("proposes after allow", b.wait_for(d, "anticipation: 1 signal(s), 1 proposal(s)"))
        b.check("nothing runs on its own", "accepted the proposal" not in log(d) and "model calls" not in log(d))
        shot(d, "2-proposals")
        tap(d, FIRST_PROPOSAL)
        b.check("a tap runs the proposal", b.wait_for(d, 'accepted the proposal "買い物リストを作って"'))
        shot(d, "3-result")

        d.shell("notify", "天気", "明日は晴れです")
        b.check("no proposal for a plain notification", b.wait_for(d, "anticipation: 1 signal(s), 0 proposal(s)"))
        b.check("asked only once", log(d).count("asking the user whether gen may read") == 1)

        d.shell("notify", "家族", "牛乳も買ってきて")
        b.wait_for(d, "anticipation: 1 signal(s), 1 proposal(s)")
        before = log(d).count("accepted the proposal")
        tap(d, NOT_NOW)
        time.sleep(2)
        b.check("not now runs nothing", log(d).count("accepted the proposal") == before)
    finally:
        stop(proc)

    proc, d = boot()
    try:
        d.shell("notify", "冷蔵庫", "牛乳が残りわずかです")
        b.wait_for(d, "asking the user whether gen may read notifications")
        tap(d, DENY)
        b.check("deny is recorded", b.wait_for(d, "answered Deny for notifications"))
        d.shell("notify", "冷蔵庫", "卵もありません")
        time.sleep(3)
        text = log(d)
        b.check("after deny: no read, no second prompt",
                "anticipation:" not in text and text.count("asking the user whether gen may read") == 1)
    finally:
        stop(proc)

    with tempfile.TemporaryDirectory() as tmp:
        feed = os.path.join(tmp, "notifications.jsonl")

        def app_posts(title, text):
            with open(feed, "a") as f:
                f.write(json.dumps({"app": "com.example.notes", "title": title, "text": text},
                                   ensure_ascii=False) + "\n")

        app_posts("買い物", "牛乳を買う (posted before gen asked)")
        proc, d = boot("--provider", "stub", env=dict(os.environ, GEN_STUB_NOTIFICATIONS=feed))
        try:
            b.check("provider forwards notifications", b.wait_for(d, "forwards its apps' notifications"))
            time.sleep(8)
            b.check("old notifications are not proposed from", "gen: notification" not in log(d))
            app_posts("買い物", "牛乳が切れました")
            b.check("an app's notification reaches the inbox",
                    b.wait_for(d, "gen: notification 1 from com.example.notes"))
            b.check("asks before reading it", b.wait_for(d, "asking the user whether gen may read notifications"))
            shot(d, "4-app-ask")
            tap(d, ALLOW)
            b.check("proposes from the app's notification", b.wait_for(d, "anticipation: 1 signal(s), 1 proposal(s)"))
            shot(d, "5-app-proposals")
        finally:
            stop(proc)

    check_mail_and_calendar(shot)
    check_body(shot)

    if b.FAILED:
        print("FAILED:", ", ".join(b.FAILED))
        sys.exit(1)
    print("anticipation: all checks passed")


if __name__ == "__main__":
    main()
