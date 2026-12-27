#!/usr/bin/env python3
"""Walk every phone screen over adb and keep the evidence: docs/phone-app/walkthrough.md.

A run lives in ~/Documents/claude-pages/mooring/<date>-phone-walk[-N]/: one screenshot and
UI dump per step, results.json, and index.html listing every checklist item, so an item
nobody walked shows up as 没验 instead of being forgotten. Screenshots can hold private
content: they stay out of the repo.

  phone-walk.py start                  new run; records the App and APK versions
  phone-walk.py setup                  test git dir + test Claude session (marker: phone-walk)
  phone-walk.py setup-codex            a Codex session beside it, stopped at a command approval
  phone-walk.py open-chat [终端]        deep link straight into the test chat (the Claude one unless
                                        a terminal is named), never via home cards
  phone-walk.py shot <编号> [说明]       screenshot + UI dump for a checklist item
  phone-walk.py tap <文字> [--contains]  tap the one element with this text
  phone-walk.py type <文字>              type ASCII into the focused field
  phone-walk.py key hide|back|enter|home  hide the keyboard (only if up), or press a key
  phone-walk.py texts                   print the texts on screen with their centers
  phone-walk.py push-image              put a test picture in the phone's gallery
  phone-walk.py pick-image              in the system picker, select that picture and nothing else
  phone-walk.py mark <编号> 过|不过|跳过 <说明>
  phone-walk.py report                  write index.html and print what is not walked yet
  phone-walk.py teardown [记录目录]       close the test terminals, delete the test dirs; with a
                                        dir, of that run (one stopped without its teardown)

`start` first tears down a run that stopped without one (the lock still names it and nobody
touched it for 10 minutes): its test terminals would otherwise wait in 要你处理 for good.
"""
import datetime
import fcntl
import html
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager
from functools import cache
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
CHECKLIST = REPO / "docs/phone-app/walkthrough.md"
PAGES = Path.home() / "Documents/claude-pages/mooring"
# Each terminal keeps its own run: two sessions walking at once must not write into each
# other's (2026-11-09 one did). The phone itself is one: the lock says who walks it now.
WHO = os.environ.get("FIBO_TERMINAL") or os.environ.get("MOORING_TERMINAL") or "shell"
CURRENT = PAGES / f".phone-walk-current-{re.sub(r'[^A-Za-z0-9_-]', '_', WHO)}"
LOCK = PAGES / ".phone-walk-lock"
# A run untouched this long has stopped; its lock no longer holds the phone.
STALE_S = 600
ADB = os.environ.get("ADB", str(Path.home() / "Library/Android/sdk/platform-tools/adb"))
SERIAL = os.environ.get("ANDROID_SERIAL", "")
# The host's runtime as core picks it (`legacy::runtime_dir`): fibo-workbench, else an
# existing mooring- or keepline-workbench.
_share = Path.home() / ".local/share"
RUNTIME = next((d for d in (_share / "fibo-workbench", _share / "mooring-workbench",
                            _share / "keepline-workbench") if d.is_dir()), _share / "fibo-workbench")
MARKER = "phone-walk"
PACKAGE = "dev.mooring.mobile"
# Buttons that change something. They are only pressed on the test session: the screen shows its
# name or the marker, and no other session's name (`on_test_session`).
GUARDED = ("允许", "拒绝", "停下", "发送", "发给它", "标为看过", "标记完成", "Mark done", "撤销", "Undo",
           "接着做", "开始",
           "排队", "先停下", "展开问题", "Open question", "提交答案", "Submit answer",
           "返回上一步", "Go back one step", "记下", "接着管", "已处理", "稍后提醒")
NEVER = ("以后都允许", "换机器码", "重新扫码")


def die(msg):
    sys.exit(f"phone-walk: {msg}")


def fibo():
    found = shutil.which("fibo") or shutil.which("mooring")
    if found:
        return found
    # An app updated in place keeps its folder name, so an old install is still Mooring.app,
    # and one from before the program rename has only `mooring` inside.
    for name in ("Fibo", "Mooring"):
        for program in ("fibo", "mooring"):
            app = Path(f"/Applications/{name}.app/Contents/MacOS/{program}")
            if app.exists():
                return str(app)
    return die("找不到 fibo 命令")


def adb(*args, out=False, serial=None):
    if serial is None:
        serial = state().get("device_serial")
        if not serial:
            die("这次记录没有绑定手机，新开一次走查才能操作手机")
        if SERIAL and SERIAL != serial:
            die(f"这次走查绑定 {serial}，ANDROID_SERIAL 指向 {SERIAL}")
    cmd = [ADB, "-s", serial, *args]
    if out:
        return subprocess.run(cmd, capture_output=True, check=True).stdout
    subprocess.run(cmd, check=True)


def device():
    lines = subprocess.run([ADB, "devices"], capture_output=True, text=True, check=True).stdout
    rows = [line.split() for line in lines.splitlines()[1:]]
    online = [row[0] for row in rows if len(row) >= 2 and row[1] == "device"]
    if SERIAL:
        if SERIAL not in online:
            die(f"ANDROID_SERIAL 指向的 {SERIAL} 未连接或未授权")
        return SERIAL
    real = [serial for serial in online if not serial.startswith("emulator-")]
    if len(real) != 1:
        die(f"要正好一台真手机，现在是 {real}；用 ANDROID_SERIAL 指定")
    return real[0]


def checklist():
    rows = re.findall(r"^\| `([a-z.]+)` \| ([^|]+) \| ([^|]+) \| ([^|]+) \| ([^|]+) \|$",
                      CHECKLIST.read_text(), re.M)
    return [dict(id=r[0], page=r[1].strip(), how=r[2].strip(), look=r[3].strip(), mode=r[4].strip())
            for r in rows]


@cache
def run_dir():
    # One command may check focus, read the screen and then tap. Keep all of them
    # on the same record even if another command starts a new run meanwhile.
    if not CURRENT.exists():
        die("还没有开始，先 phone-walk.py start")
    return Path(CURRENT.read_text().strip())


def state():
    p = run_dir() / "results.json"
    return json.loads(p.read_text()) if p.exists() else {}


def save(s, run=None):
    ((run or run_dir()) / "results.json").write_text(json.dumps(s, ensure_ascii=False, indent=1))


@contextmanager
def admission():
    # The walk marker is removed at teardown. Keep its guard on a stable inode.
    LOCK.parent.mkdir(parents=True, exist_ok=True)
    with LOCK.with_name(f"{LOCK.name}.guard").open("a") as guard:
        fcntl.flock(guard, fcntl.LOCK_EX)
        yield


def holder():
    """The fresh walk (terminal, run dir), including one with the same terminal label."""
    try:
        who, run = LOCK.read_text().split("\n")[:2]
    except (OSError, ValueError):
        return None
    results = Path(run) / "results.json"
    touched = results.stat().st_mtime if results.exists() else LOCK.stat().st_mtime
    return (who, run) if time.time() - touched < STALE_S else None


def unfinished():
    """The run the lock still names: teardown removes the lock, so that run stopped before
    its teardown (or still walks; holder() tells which)."""
    try:
        run = LOCK.read_text().split("\n")[1]
    except (OSError, IndexError):
        return None
    return run if run and Path(run).is_dir() else None


def start():
    serial = device()
    # The phone and its package must be ready before a new run can take over the lock.
    try:
        pkg = adb("shell", "dumpsys", "package", PACKAGE, out=True, serial=serial).decode()
    except subprocess.CalledProcessError:
        die(f"读取 {serial} 上的 Fibo 安装信息失败，请确认设备仍在线")
    apk = re.search(r"lastUpdateTime=(.+)", pkg)
    if not apk:
        die(f"{serial} 上未读取到 Fibo 安装信息（{PACKAGE}）")
    version_name = re.search(r"^\s*versionName=([^\r\n]+)", pkg, re.M)
    version_code = re.search(r"^\s*versionCode=(\d+)\b", pkg, re.M)
    head = subprocess.run(["git", "-C", str(REPO), "rev-parse", "--short", "origin/main"],
                          capture_output=True, text=True).stdout.strip()
    record = {"started": time.strftime("%F %T"), "origin_main": head, "app": app_head(),
              "apk_installed": apk.group(1).strip(),
              "apk_version_name": version_name.group(1).strip() if version_name else None,
              "apk_version_code": version_code.group(1) if version_code else None,
              "device_serial": serial, "items": {}, "tests": []}
    with admission():
        other = holder()
        if other and "--force" not in sys.argv:
            die(f"终端 {other[0]} 正在走查这台手机（{other[1]}，{STALE_S // 60} 分钟内有动静）。"
                "两个会话同时点同一台手机会互相打乱：等它走完，或确认它已停下再加 --force")
        # 11-18 a walk stopped mid-way waiting for the user; its two test sessions sat in
        # 要你处理 the next day, one of them at an approval. This run takes the phone over, so the
        # stopped one cannot go on anyway.
        left = unfinished()
        if left:
            print(f"上一次走查 {left} 没收尾，先替它收尾：")
            teardown(left)
        day = datetime.date.today().isoformat()
        d, n = PAGES / f"{day}-phone-walk", 2
        while d.exists():
            d, n = PAGES / f"{day}-phone-walk-{n}", n + 1
        d.mkdir(parents=True)
        save(record, d)
        CURRENT.write_text(str(d))
        LOCK.write_text(f"{WHO}\n{d}\n")
    print(d)


def app_head():
    # This is a local build receipt. It does not identify the desktop process under test.
    for p in (REPO.parent / "mooring/target/bundle-here/Fibo.app/Contents/Resources/receipt.json",
              REPO.parent / "mooring/target/bundle-here/Mooring.app/Contents/Resources/receipt.json",
              REPO.parent / "mooring/target/bundle-here/receipt.json"):
        if p.exists():
            return json.loads(p.read_text()).get("git_head", "?")[:7]
    return "?"


def setup():
    s = state()
    d = Path(tempfile.mkdtemp(prefix=f"{MARKER}-"))
    (d / "notes.txt").write_text("phone-walk test file\nline two\n")
    subprocess.run(["git", "init", "-q", str(d)], check=True)
    subprocess.run(["git", "-C", str(d), "add", "."], check=True)
    subprocess.run(["git", "-C", str(d), "-c", "user.name=t", "-c", "user.email=t@t",
                    "commit", "-qm", "init"], check=True)
    task = (f"This is a Fibo {MARKER} test session. Run `echo {MARKER}-ready` and reply "
            f"with only {MARKER}-ready. Later messages come from the phone test; keep replies short.")
    r = subprocess.run([fibo(), "run", "claude", task, "--cwd", str(d), "--no-report", "--json"],
                       capture_output=True, text=True)
    if r.returncode:
        # A new temp dir always asks whether to trust it; answer for this dir only.
        stuck = re.search(r"split-\d+-\d+", r.stderr + r.stdout)
        if not stuck:
            die(f"开测试会话失败：{r.stderr or r.stdout}")
        terminal = stuck.group(0)
        s["tests"].append({"dir": str(d), "terminal": terminal})
        save(s)
        screen = subprocess.run([fibo(), "read", terminal, "--lines", "20"],
                                capture_output=True, text=True).stdout
        # The prompt wraps at the terminal's width, often inside the dir's name: compare
        # without the breaks (2026-11-17 it split `phon` / `e-walk-…`).
        flat = re.sub(r"\s+", "", screen)
        if "trustthisfolder" not in flat or d.name not in flat:
            die(f"测试会话停在别的画面上：fibo read {terminal}")
        send_keys(terminal, ["down", "enter"])
        time.sleep(4)
        subprocess.run([fibo(), "prompt", terminal, task, "--wait", "--timeout", "120"], check=True)
    else:
        terminal = json.loads(r.stdout.strip().splitlines()[-1])["id"]
        s["tests"].append({"dir": str(d), "terminal": terminal})
        save(s)
    print(json.dumps({"dir": str(d), "terminal": terminal}, ensure_ascii=False))


def send_keys(terminal, keys):
    lines = [{"id": 1, "op": "hello", "version": 2, "client": MARKER},
             {"id": 2, "op": "keys", "terminal": terminal, "keys": keys}]
    body = "".join(json.dumps(l) + "\n" for l in lines)
    r = subprocess.run([fibo(), "remote", "--stdio", "--role", "full"], input=body,
                       capture_output=True, text=True, timeout=20)
    if '"id":2' not in r.stdout.replace(" ", "") or "error" in r.stdout:
        die(f"按键没送到：{r.stdout[-300:]}{r.stderr[-300:]}")


def open_chat(terminal=None):
    s = state()
    # setup-codex appends its session after the Claude one: without a name, the walk means the
    # Claude one (2026-12-08 chat.draft landed in Codex).
    main = next((t["terminal"] for t in s.get("tests", []) if not t.get("codex")), None)
    terminal = terminal or main or die("先 setup")
    if terminal not in [t["terminal"] for t in s.get("tests", [])]:
        die(f"{terminal} 不是这次开的测试终端")
    machine = (RUNTIME / "machine-id").read_text().strip()
    url = f"mooring:///chat?machine={machine}&terminal={terminal}"
    adb("shell", "am", "start", "-a", "android.intent.action.VIEW", "-d", f"'{url}'", PACKAGE)


# Android's dump waits for a second in which nothing on screen changes, and fails after ten
# with "could not get idle state". A turn's first minute changes every second (「干了 12 秒」
# counts up), so on 2026-11-26 every read during it came back empty and taps by text found
# nothing. Past a minute the count moves once a minute and the dump goes through.
SETTLE_S = 80


def nodes(wait=True):
    """The screen's texts with their centers. While it will not settle, try again for up to
    SETTLE_S; with wait=False (a screenshot's dump, kept beside the picture) give up at once."""
    deadline = time.time() + (SETTLE_S if wait else 0)
    told = False
    while True:
        xml = adb("exec-out", "uiautomator", "dump", "/dev/tty", out=True).decode("utf-8", "replace")
        if "<hierarchy" in xml or time.time() >= deadline:
            break
        if not told:
            print("屏幕一直在变（在跑的第一分钟每秒都在数秒），等它静下来再读…", file=sys.stderr)
            told = True
        time.sleep(2)
    if "<hierarchy" not in xml and wait:
        die(f"{SETTLE_S} 秒里屏幕一直在变，读不到上面的字；用 shot 截图看，或等这一轮跑过一分钟")
    out = []
    bounds = {}
    for m in re.finditer(r'<node [^>]*?text="([^"]*)"[^>]*?content-desc="([^"]*)"[^>]*?bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"', xml):
        text = html.unescape(m.group(1) or m.group(2))
        if text:
            x1, y1, x2, y2 = map(int, m.groups()[2:])
            # A tile and the label inside it can have different vertical centers.
            # Android lists parents first. Separate tiles still count separately.
            boxes = bounds.setdefault(text, [])
            if any(a <= x1 <= x2 <= c and b <= y1 <= y2 <= d for a, b, c, d in boxes):
                continue
            boxes.append((x1, y1, x2, y2))
            out.append((text, (x1 + x2) // 2, (y1 + y2) // 2))
    return xml, out


def in_front():
    """Fibo is the app on screen. Another one there (a picker, the gallery) is tapped only
    where the walk says so; a tap meant for Fibo must not land in the person's own apps."""
    focus = adb("shell", "dumpsys", "window", out=True).decode()
    line = next((l for l in focus.splitlines() if "mCurrentFocus" in l), "")
    return PACKAGE in line, line.strip()


def need_front(what):
    """Stop unless Fibo is on screen. Typing, keys and screenshots were unguarded: on
    2026-11-18 the person picked up the phone mid-walk, and two test sentences went into a
    food-delivery app's text field and its order page into a screenshot."""
    ours, line = in_front()
    if not ours and "--any-app" not in sys.argv:
        die(f"前台不是 Fibo（{line}），不{what}。系统选图之类要用别的 App 时加 --any-app")


def tap(text, contains=False):
    need_front(f"点「{text}」")
    xml, found = nodes()
    hits = []
    for n in found:
        # A row and its label report the same text on the same line: one element.
        if (text in n[0] if contains else n[0] == text) and not any(
                abs(n[2] - h[2]) < 90 for h in hits):
            hits.append(n)
    if len(hits) != 1:
        die(f"「{text}」找到 {len(hits)} 个：{[h[0][:30] for h in hits]}")
    label, x, y = hits[0]
    # The remove button has its own label. The offline-computer row only opens the list.
    if label.strip().casefold() in ("移除", "remove") or any(w in label for w in NEVER):
        die(f"「{label}」在永远不按的名单里")
    if any(w in label for w in GUARDED) and (why := on_test_session(xml, found)):
        die(f"{why}，不按「{label}」：这里可能不是测试会话")
    adb("shell", "input", "tap", str(x), str(y))
    time.sleep(1.5)


def walk_titles(s):
    """The names the phone shows for the walk's sessions and for everyone else's, told apart by
    what setup recorded (terminal ids, test dirs) rather than by the words on screen: Claude
    renames its session (append-plan-ok-notes on 2026-12-08), and the name goes with it."""
    r = subprocess.run([fibo(), "list", "--json"], capture_output=True, text=True)
    try:
        listed = json.loads(r.stdout)
    except ValueError:
        die(f"读不到电脑上的会话列表（fibo list --json）：{r.stderr[-200:]}")
    listed = listed if isinstance(listed, list) else listed.get("terminals", [])
    ids = {t["terminal"] for t in s.get("tests", [])}
    dirs = {os.path.realpath(t["dir"]) for t in s.get("tests", [])}
    ours, theirs = set(), set()
    for t in listed:
        cwd = os.path.realpath(t.get("cwd") or "/")
        mine = t["id"] in ids or any(cwd == d or cwd.startswith(d + "/") for d in dirs)
        if t.get("title"):
            (ours if mine else theirs).add(t["title"])
    return ours, theirs - ours


def on_test_session(xml, found):
    """None on the test session, else why not. Another session's name on screen refuses; the
    test session's name, or the marker in any case (a plan's full text says Phone-walk and
    has scrolled the name away, 2026-12-08), admits."""
    ours, theirs = walk_titles(state())
    shown = {n[0] for n in found}
    if other := sorted(shown & theirs):
        return f"屏幕上有别的会话「{other[0]}」"
    if shown & ours or MARKER in xml.casefold():
        return None
    return f"屏幕上既没有测试会话的名字，也没有 {MARKER}"


def shot(item, note=""):
    need_front("截图（别的 App 里可能是私人内容）")
    ids = [c["id"] for c in checklist()]
    if item not in ids:
        die(f"{item} 不在清单里：{ids}")
    s = state()
    shots = s["items"].setdefault(item, {}).setdefault("shots", [])
    name = f"{item}-{len(shots) + 1}"
    (run_dir() / f"{name}.png").write_bytes(adb("exec-out", "screencap", "-p", out=True))
    xml, _ = nodes(wait=False)
    (run_dir() / f"{name}.xml").write_text(xml)
    shots.append({"file": f"{name}.png", "note": note, "at": time.strftime("%T")})
    save(s)
    print(run_dir() / f"{name}.png")


def mark(item, verdict, note):
    if verdict not in ("过", "不过", "跳过"):
        die("结果只能是 过 / 不过 / 跳过")
    s = state()
    entry = s["items"].setdefault(item, {})
    if verdict != "跳过" and not entry.get("shots"):
        die(f"{item} 没有截图，不能记「{verdict}」；先 shot")
    entry.update(verdict=verdict, note=note)
    save(s)


def push_image():
    try:
        from PIL import Image, ImageDraw, ImageFont
    except ImportError:
        die("要 Pillow 才能画测试图")
    img = Image.new("RGB", (800, 400), "#2b6cb0")
    try:
        font = ImageFont.truetype("/System/Library/Fonts/Helvetica.ttc", 96)
    except OSError:
        font = ImageFont.load_default()
    ImageDraw.Draw(img).text((60, 140), "WALK 4217", fill="white", font=font)
    # The picker shows the file's own time, from before the push and its scan.
    pushed_at = time.strftime("%F %H:%M")
    p = run_dir() / "test-image.png"
    img.save(p)
    target = f"/sdcard/Pictures/phone-walk-{int(time.time())}.png"
    adb("push", str(p), target)
    adb("shell", "am", "broadcast", "-a", "android.intent.action.MEDIA_SCANNER_SCAN_FILE",
        "-d", f"file://{target}")
    # The scan is not done when the broadcast returns: a picker opened at once does not have
    # the picture yet (2026-11-17, pick-image found none the first time). Wait until it does.
    name = target.rsplit("/", 1)[1]
    query = ("content query --uri content://media/external/images/media --projection _display_name"
             f" --where \"_display_name='{name}'\"")
    for _ in range(30):
        if name in adb("shell", query, out=True).decode(errors="replace"):
            break
        time.sleep(0.5)
    else:
        print(f"phone-walk: 15 秒后相册里还没有 {name}，选图时可能要退出重开", file=sys.stderr)
    s = state()
    s.setdefault("pushed", []).append(target)
    s["pushed_at"] = pushed_at
    save(s)
    print(f"{target}（图上写着 WALK 4217）")


# A picker cell's label ends with the picture's time: 「照片拍摄于 21:52」, or on the 2026-12-08
# phone 「未选中,,图片1,,2026年12月8日 21:52」. That minute can read one earlier than pushed_at.
CELL_TIME = re.compile(r"(?:(\d{4})年(\d{1,2})月(\d{1,2})日\s*)?(\d{1,2}):(\d{2})$")
CELL_SLACK = datetime.timedelta(minutes=2)


def picker_cells(found, pushed):
    """The picture cells whose time is within CELL_SLACK of `pushed`: (label, x, y)."""
    hits = []
    for label, x, y in found:
        photo = label.startswith("照片拍摄于") or "图片" in label
        if not photo or "动态" in label or "视频" in label or not (m := CELL_TIME.search(label)):
            continue
        year, month, day, hour, minute = (int(g) if g else None for g in m.groups())
        when = (datetime.datetime(year, month, day, hour, minute) if year
                else pushed.replace(hour=hour, minute=minute))
        # A cell and its image report the same label at the same place: one cell.
        if abs(when - pushed) <= CELL_SLACK and not any(
                h[0] == label and abs(h[2] - y) < 90 for h in hits):
            hits.append((label, x, y))
    return hits


def pick_image():
    """In the system picker, select the test picture by the time it was pushed: the first cell
    is not always it, and a wrong one is someone's own photo (2026-11-09). Only one match is
    tapped, never a guess."""
    s = state()
    at = s.get("pushed_at")
    if not at:
        die("先 push-image")
    # Runs pushed before 12-09 kept only the minute.
    pushed = datetime.datetime.strptime(at if " " in at else f"{s['started'][:10]} {at}",
                                        "%Y-%m-%d %H:%M")
    _, found = nodes()
    hits = picker_cells(found, pushed)
    if len(hits) != 1:
        die(f"相册里 {at} 前后两分钟的图片有 {len(hits)} 张，不点：可能测试图还没进相册，退出选图再开一次")
    label, x, y = hits[0]
    if label.startswith("已选中"):
        return print(f"「{label}」已经选上了，没再点")
    adb("shell", "input", "tap", str(x), str(y))
    time.sleep(1.5)
    print(f"选了「{label}」")


def report():
    s, d = state(), run_dir()
    rows, missing, shots = [], [], []
    for c in checklist():
        e = s["items"].get(c["id"], {})
        verdict = e.get("verdict", "没验")
        if verdict == "没验":
            missing.append(c["id"])
        pics = ""
        for x in e.get("shots", []):
            pics += (f'<button class="shot" data-i="{len(shots)}"><img src="{x["file"]}" loading="lazy" alt="">'
                     f'<small>{html.escape(x["note"])}</small></button>')
            shots.append({"file": x["file"], "shot": x["note"], "id": c["id"], "page": c["page"],
                          "verdict": verdict, "note": e.get("note", "")})
        rows.append(f'<tr class="v-{verdict}"><td><code>{c["id"]}</code><br>{html.escape(c["page"])}</td>'
                    f'<td>{html.escape(c["look"])}</td><td><b>{verdict}</b><br>{html.escape(e.get("note", ""))}</td>'
                    f'<td class="pics">{pics}</td></tr>')
    count = {v: sum(1 for c in checklist() if s["items"].get(c["id"], {}).get("verdict", "没验") == v)
             for v in ("过", "不过", "跳过", "没验")}
    summary = " · ".join(f"{k} {v}" for k, v in count.items())
    apk_version = s.get("apk_version_name") or "未记录"
    if code := s.get("apk_version_code"):
        apk_version += f"（构建 {code}）"
    head = (f'<h1>手机走查 {html.escape(s["started"])}</h1>'
            f'<p>电脑本地打包回执 {html.escape(s["app"])}（运行版本待核） · origin/main {html.escape(s["origin_main"])}'
            f' · 手机包版本 {html.escape(apk_version)} · 安装于 {html.escape(s["apk_installed"])}</p>'
            f'<p><b>{summary}</b> <button id="all">从第一张开始看 {len(shots)} 张图</button></p>')
    data = json.dumps(shots, ensure_ascii=False).replace("</", "<\\/")
    # The page: a table per item, and a viewer that steps through every screenshot in checklist
    # order (← → keys, buttons or swipe; Esc closes) instead of opening each one.
    top, tail = Path(__file__).with_name("phone-walk-report.html").read_text().split("__BODY__")
    (d / "index.html").write_text(top + head + f'<table>{"".join(rows)}</table>'
                                  + tail.replace("__SHOTS__", data))
    print(d / "index.html")
    print(summary)
    if missing:
        print("没验：" + "、".join(missing))




def screen(terminal, lines=40):
    return subprocess.run([fibo(), "read", terminal, "--lines", str(lines)],
                          capture_output=True, text=True).stdout


def setup_codex():
    """A Codex conversation stopped at a command approval, for card.sendguard. It opens in a
    narrow tab beside the test session, so its question wraps as on a split screen. The shell's
    `codex` alias and this machine's config skip approvals; the program's path and these flags
    do not (2026-11-17)."""
    s = state()
    tests = s.get("tests", [])
    if not tests:
        die("先 setup")
    first = tests[0]
    codex = shutil.which("codex") or die("找不到 codex")
    task = f"{MARKER} codex test: run the shell command touch {MARKER}-codex.txt, then reply codex-done"
    r = subprocess.run([fibo(), "split", first["terminal"], "--tab", "--cwd", first["dir"], "--json",
                        "--", codex, "-a", "on-request", "-s", "read-only", task],
                       capture_output=True, text=True)
    opened = re.search(r'"id"\s*:\s*"([^"]+)"', r.stdout)
    if not opened:
        die(f"开 Codex 终端失败：{r.stderr or r.stdout}")
    terminal = opened.group(1)
    tests.append({"dir": first["dir"], "terminal": terminal, "codex": True})
    save(s)
    trusted = False
    for _ in range(120):
        flat = re.sub(r"\s+", "", screen(terminal))
        if not trusted and "Trustthisfolder" in flat:
            # Saved in Codex's config for this dir only; teardown takes it out again.
            send_keys(terminal, ["enter"])
            trusted = True
        elif "Wouldyouliketorun" in flat:
            print(json.dumps({"dir": first["dir"], "terminal": terminal}, ensure_ascii=False))
            return
        time.sleep(0.5)
    die(f"Codex 一分钟没停在审批上：fibo read {terminal}")


def forget_codex_trust(dirs):
    """Takes the walk's dirs out of Codex's trusted projects, and nothing else of the file."""
    config = Path(os.environ.get("CODEX_HOME") or Path.home() / ".codex") / "config.toml"
    if not config.exists():
        return
    text = config.read_text()
    kept = text
    for d in dirs:
        # The walk records /var/…, Codex the real /private/var/….
        bare = d.removeprefix("/private")
        for path in (bare, "/private" + bare):
            block = re.compile(r'^\[projects\."' + re.escape(path) + r'"\]\n(?:(?!\[).*\n)*?(?:\n|(?=\[)|\Z)', re.M)
            kept = block.sub("", kept)
    if kept != text:
        config.write_text(kept)


def walk_terminal(t):
    """A terminal the walk opened: its task or screen carries the marker (new.task writes
    `echo phone-walk-task`). Anything else in a test dir is yours."""
    if MARKER in f"{t.get('title') or ''} {t.get('tab') or ''}":
        return True
    screen = subprocess.run([fibo(), "read", t["id"], "--lines", "400"],
                            capture_output=True, text=True).stdout
    return MARKER in screen


def walk_plans(logs):
    """The plan files the walk's own Claude sessions wrote: plan mode names them at random
    (2026-12-08 one was left behind), but each session's log names its file (planFilePath).
    Plans of anyone else's sessions are never in these logs."""
    plans = Path.home() / ".claude/plans"
    named = re.compile(re.escape(str(plans)) + r'/[^"\\/\s]+\.md')
    found = set()
    for log in logs:
        for f in log.rglob("*.jsonl") if log.is_dir() else ():
            found |= {Path(p) for p in named.findall(f.read_text(errors="replace"))}
    return found


def teardown(run=None):
    # Start and the teardown command both hold admission() while calling this.
    if run:
        results = Path(run) / "results.json"
        if not results.exists():
            die(f"{run} 里没有 results.json，不是一次走查的记录")
        s = json.loads(results.read_text())
    else:
        results, s = run_dir() / "results.json", state()
    removed = 0
    photos = s.get("pushed", [])
    serial = s.get("device_serial")
    if photos and serial and (not SERIAL or SERIAL == serial):
        for p in photos[:]:
            try:
                adb("shell", "rm", "-f", p, serial=serial)
                # A scan of the missing file drops it from the gallery too.
                adb("shell", "am", "broadcast", "-a", "android.intent.action.MEDIA_SCANNER_SCAN_FILE",
                    "-d", f"file://{p}", serial=serial)
            except subprocess.CalledProcessError:
                print(f"{serial} 上还有 {len(photos)} 张走查图待清理，连接原手机后可再次 teardown")
                break
            photos.remove(p)
            removed += 1
        save(s, results.parent)
    elif photos and serial:
        print(f"这次走查绑定 {serial}，保留 {len(photos)} 张走查图，请用原手机再次 teardown")
    elif photos:
        print(f"这次记录没有绑定手机，保留 {len(photos)} 张走查图，请在原手机手动清理")
    if s.get("torn_down"):
        print(f"{results.parent} 已经收过尾（{s['torn_down']}），本次删了 {removed} 张测试图")
        return
    # setup-codex puts its session in the Claude one's dir: count that dir once.
    dirs = list(dict.fromkeys(os.path.realpath(t["dir"]) for t in s.get("tests", [])))
    # Terminals the phone opened (new.task) are not in the state. A test dir also takes tasks
    # you start yourself from the phone (a space with no folder starts in its latest
    # conversation's dir): close only those that show the marker, keep the rest and their dir.
    listing = subprocess.run([fibo(), "list", "--json"], capture_output=True, text=True)
    # A host that could not answer cannot tell us that nobody else is using a test dir.
    try:
        listed = json.loads(listing.stdout) if listing.returncode == 0 else None
    except ValueError:
        listed = None
    if isinstance(listed, dict):
        listed = listed.get("terminals")
    if not isinstance(listed, list):
        die("读不到电脑上的会话列表（fibo list --json），未清理电脑端；恢复连接后再 teardown")
    ours = {t["terminal"] for t in s.get("tests", [])}
    closing, kept = set(ours), []
    for t in listed:
        cwd = os.path.realpath(t.get("cwd") or "/")
        home = next((d for d in dirs if cwd == d or cwd.startswith(d + "/")), None)
        if not home or t["id"] in ours:
            continue
        if walk_terminal(t):
            closing.add(t["id"])
        else:
            kept.append((t, home))
    # --done marks their sessions done first: closing kills the Agent, which exits 1, and an
    # unmarked one stayed in the sidebar as 出错了 (2026-11-28 1xy3_b3o).
    for terminal in closing:
        subprocess.run([fibo(), "close", terminal, "--done"], capture_output=True)
    keep_dirs = {home for _, home in kept}
    for t, home in kept:
        print(f"没关「{t.get('title') or t.get('tab') or t['id']}」（{t['id']}）：不是走查开的；"
              f"它的目录 {home} 也留着，用完自己删")
    for d in dirs:
        if d in keep_dirs:
            continue
        shutil.rmtree(d, ignore_errors=True)
    # A killed Claude writes its log once more as it exits, after the close returns: remove
    # the log dirs again once that has had time to happen.
    logs = [Path.home() / ".claude/projects" / re.sub(r"[^A-Za-z0-9]", "-", d)
            for d in dirs if d not in keep_dirs]
    plans = walk_plans(logs)
    for attempt in range(2):
        if attempt:
            time.sleep(3)
        for log in logs:
            shutil.rmtree(log, ignore_errors=True)
    # Always: new.task opens a Codex from the phone too, and trusting the dir there leaves a record.
    forget_codex_trust(dirs)
    # Plan mode writes the plan under ~/.claude/plans, once named after the task's first words.
    for plan in plans | set((Path.home() / ".claude/plans").glob(f"{MARKER}-*.md")):
        plan.unlink(missing_ok=True)
    s["torn_down"] = f"{time.strftime('%F %T')} by {WHO}"
    save(s, results.parent)
    lock = LOCK.read_text().split("\n")[:2] if LOCK.exists() else []
    if len(lock) > 1 and lock[1] and Path(lock[1]).resolve() == results.parent.resolve():
        LOCK.unlink()
    print(f"关了 {len(closing)} 个测试终端，删了 {len(dirs) - len(keep_dirs)} 个测试目录和 {removed} 张测试图")


def main(argv):
    if not argv:
        sys.exit(__doc__)
    cmd, rest = argv[0], argv[1:]
    if cmd == "start":
        start()
    elif cmd == "setup":
        setup()
    elif cmd == "setup-codex":
        setup_codex()
    elif cmd == "open-chat":
        open_chat(*rest[:1])
    elif cmd == "shot":
        shot(rest[0], " ".join(rest[1:]))
    elif cmd == "tap":
        tap(rest[0], "--contains" in rest)
    elif cmd == "type":
        need_front("打字")
        # The phone's shell parses the line again: quote it, and `input text` wants %s for spaces.
        text = rest[0].replace(" ", "%s").replace("'", "'\\''")
        adb("shell", "input", "text", f"'{text}'")
    elif cmd == "key":
        need_front(f"按 {rest[0]}")
        if rest[0] == "hide":
            # Back only while the keyboard is up: with it down, Back leaves the page, and twice
            # it left the chat for other screens mid-walk (2026-11-09).
            shown = adb("shell", "dumpsys", "input_method", out=True).decode()
            if "mInputShown=true" in shown:
                adb("shell", "input", "keyevent", "4")
        else:
            adb("shell", "input", "keyevent", {"back": "4", "enter": "66", "home": "3"}[rest[0]])
    elif cmd == "texts":
        for t, x, y in nodes()[1]:
            print(f"{x:5} {y:5}  {t[:60]}")
    elif cmd == "push-image":
        push_image()
    elif cmd == "pick-image":
        pick_image()
    elif cmd == "mark":
        mark(rest[0], rest[1], " ".join(rest[2:]))
    elif cmd == "report":
        report()
    elif cmd == "teardown":
        with admission():
            run = (Path(rest[0]) if rest else run_dir()).resolve()
            other = holder()
            if other and other[0] != WHO and Path(other[1]).resolve() == run:
                die(f"{run} 还有人在走（{STALE_S // 60} 分钟内有动静），等它自己收尾")
            teardown(run)
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
