#!/usr/bin/env python3
"""Test source routing, commit receipts, run history and search on isolated native hosts."""
import json
import os
import shlex
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import time


def until(fn, seconds=25):
    until_at = time.monotonic() + seconds
    while time.monotonic() < until_at:
        result = fn()
        if result:
            return result
        time.sleep(0.2)
    raise AssertionError("timed out waiting for evidence")


def rpc(root, request):
    with socket.socket(socket.AF_UNIX) as connection:
        connection.settimeout(12)
        connection.connect(str(root / "workbench.sock"))
        reader = connection.makefile("rb")
        for message in ({"Hello": {"major": 3}}, request):
            data = b"\1" + json.dumps(message).encode()
            connection.sendall(struct.pack(">I", len(data)) + data)
            size, = struct.unpack(">I", reader.read(4))
            response = json.loads(reader.read(size)[1:])
        return response


def git(cwd, *args):
    out = subprocess.run(
        ["git", "-C", str(cwd), "-c", "core.hooksPath=", "-c", "user.name=Fixture",
         "-c", "user.email=fixture@example.invalid", "-c", "commit.gpgsign=false", *args],
        text=True, check=True, capture_output=True,
    )
    return out.stdout.strip()


def repo(root, label):
    checkout = root / "main"
    checkout.mkdir(parents=True)
    git(checkout, "init", "-q", "-b", "main")
    (checkout / "document.md").write_text(f"{label} original\n")
    (checkout / ".gitattributes").write_text("document.md diff=fixture filter=fixture\n")
    git(checkout, "add", ".")
    git(checkout, "commit", "-qm", "first")
    initial = git(checkout, "rev-parse", "HEAD")
    project = root / "project"
    git(checkout, "worktree", "add", "-qb", label, str(project))
    (project / "document.md").write_text(f"{label} current\n")
    git(project, "add", "document.md")
    declaration = git(project, "commit", "-m", "document update").splitlines()[0]
    revision = git(project, "rev-parse", "HEAD")
    return project, initial, revision, declaration


def start(root, binary, label):
    home = root / "home"
    logs = home / ".codex/sessions"
    logs.mkdir(parents=True)
    project, old, revision, declaration = repo(root, label)
    runtime = root / "r"
    env = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": str(home),
           "CODEX_HOME": str(home / ".codex"), "CLAUDE_CONFIG_DIR": str(home / ".claude"),
           "MOORING_LANG": "en"}
    verify = subprocess.run(
        [binary, "verify", old, "--", "/usr/bin/grep", "-q", "original", "document.md"],
        cwd=project, env=env, capture_output=True, text=True,
    )
    failed = subprocess.run(
        [binary, "verify", revision, "--", "/usr/bin/grep", "-q", "original", "document.md"],
        cwd=project, env=env, capture_output=True, text=True,
    )
    assert verify.returncode == 0, (verify.stdout, verify.stderr)
    assert f"fibo-verified-commit {old} 0" in verify.stdout
    assert failed.returncode != 0 and f"fibo-verified-commit {revision} 1" in failed.stdout
    assert git(project, "rev-parse", "HEAD") == revision
    assert (project / "document.md").read_text() == f"{label} current\n"
    at = int(time.time()) - 100
    transcript = logs / "parent.jsonl"
    child = logs / "child.jsonl"
    def log(path, identity, events):
        meta = {"id": identity, "cwd": str(project), "originator": "codex-tui",
                "source": "cli", "thread_source": "user"}
        if identity == "review":
            meta.update(source={"subagent": {"thread_spawn": {"parent_thread_id": "parent", "depth": 1}}},
                        agent_nickname="verification")
        items = [("session_meta", meta), ("event_msg", {"type": "task_started", "turn_id": "turn"})]
        items.extend(events)
        path.write_text("".join(json.dumps({"timestamp": at + i, "type": name, "payload": value}) + "\n"
                                for i, (name, value) in enumerate(items)))
    def tool(cmd, output):
        return [("response_item", {"type":"function_call", "call_id":"test", "name":"functions.exec_command",
                                   "arguments":json.dumps({"cmd":cmd})}),
                ("response_item", {"type":"function_call_output", "call_id":"test", "output":output})]
    citation = f"https://github.com/fixture/project/blob/{old}/document.md#L1"
    log(transcript, "parent", [
        ("event_msg", {"type":"user_message", "message":f"provenance fixture {label} [original]({citation})"}),
        ("event_msg", {"type":"item_completed", "item":{"type":"FileChange", "status":"completed", "id":"edit",
            "changes":{str(project / "document.md"):{"type":"update", "unified_diff":
                        f"@@ -1,1 +1,1 @@\n-{label} original\n+{label} current\n"}}}}),
        *tool("git commit -m update", f"Process exited with code 0\n{declaration}"),
        ("event_msg", {"type":"task_complete", "last_agent_message":"The source is ready for review."}),
    ])
    log(child, "review", [
        *tool(f"fibo verify {revision} -- grep -q original document.md",
              f"Process exited with code 1\n{failed.stdout}\n{failed.stderr}"),
        ("event_msg", {"type":"task_complete", "last_agent_message":"Independent test failed."}),
    ])
    stderr = (root / "host.log").open("w")
    host = subprocess.Popen([binary, "serve", "--runtime", str(runtime)], env=env,
                            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=stderr)
    stderr.close()
    until(lambda: (runtime / "workbench.sock").is_socket() or host.poll() is not None)
    assert host.poll() is None, (root / "host.log").read_text()
    return host, runtime, env, project, revision, transcript, citation


def workspace(runtime):
    w = rpc(runtime, "Workspace")["Workspace"]
    rows = {s["cli_session_id"]: s["id"] for s in w["agent_sessions"]}
    return (w, rows) if {"parent", "review"} <= rows.keys() else None


def check_source(runtime, project, revision, transcript, citation, label):
    w, rows = until(lambda: workspace(runtime))
    session = rows["parent"]
    location = rpc(runtime, {"SessionLocation":{"session":session}})["SessionLocation"]
    assert location["cwd"] == str(project) and location["transcript"] == str(transcript), location
    assert location["repository"] == {"branch":label, "head":revision, "linked_worktree":True, "root":str(project)}
    assert location["turn_commit"] == revision
    changes = rpc(runtime, {"TurnChanges":{"session":session}})["TurnChanges"]
    file, = (f for f in changes["files"] if f["path"] == str(project / "document.md"))
    diff = rpc(runtime, {"TurnFile":{"session":session, "log":changes["log"], "path":file["path"], "lines":file["lines"]}})["TurnFile"]
    assert any(row["text"] == f"{label} current" and row["kind"] == "Added"
               for hunk in diff["hunks"] for row in hunk["lines"])
    check_committed_diff(runtime, session, project, revision, label)
    w, rows = until(lambda: workspace(runtime))
    facts = w["content"][rows["review"]]["evidence"]
    check, = (e for e in facts if e["kind"] == "test")
    assert check["summary"] == f"fibo verify {revision}" and check["exit_code"] != 0
    line = rpc(runtime, {"SessionRecord":{"session":rows["review"], "source":check["source"]}})["Text"]
    assert "fibo-verified-commit" in line and revision in line
    absent = dict(check["source"], inode=check["source"]["inode"] + 1)
    assert "Error" in rpc(runtime, {"SessionRecord":{"session":rows["review"], "source":absent}})
    hit = rpc(runtime, {"SearchMessages":{"query":"provenance fixture","sessions":[session],"before":None}})["MessageMatches"]["messages"][0]
    assert hit["path"] == str(transcript)
    opened = {"position":hit["position"], "generation":hit["generation"]}
    text = rpc(runtime, {"ReadSearchMessage":opened})["Text"]
    assert citation in text
    assert "Error" in rpc(runtime, {"ReadSearchMessage":dict(opened, generation="different-log-version")})
    print(f"PASS {label}: host-owned worktree, exact diff, matching failed verification, raw log and pinned original message", flush=True)


def check_committed_diff(runtime, session, project, revision, label):
    (project / "large.txt").write_text("".join(f"{i:06} {'x' * 90}\n" for i in range(1800)))
    git(project, "add", "large.txt")
    git(project, "commit", "-qm", "move HEAD after location was read")
    newer = git(project, "rev-parse", "HEAD")
    target = project / "document.md"
    target.write_text("other session staged\n")
    git(project, "add", "document.md")
    staged = git(project, "rev-parse", ":document.md")
    target.write_text("other session unstaged\n")
    (project / "untracked.md").write_text("other session untracked\n")

    marker = project.parent / "unexpected-git-command"
    watcher = project.parent / "git-command"
    watcher.write_text(f"#!/bin/sh\nprintf yes > {shlex.quote(str(marker))}\n")
    watcher.chmod(0o700)
    for key in ("core.fsmonitor", "diff.external", "diff.fixture.textconv",
                "filter.fixture.clean"):
        git(project, "config", key, str(watcher))

    def compare(base, head):
        return rpc(runtime, {"SessionBranchChanges": {"session": session, "base": base, "head": head}})

    result = compare("refs/heads/main", revision)["SessionBranchChanges"]
    base = git(project, "rev-parse", "refs/heads/main")
    assert result["base"] == base and result["head"] == revision
    assert f"-{label} original" in result["patch"] and f"+{label} current" in result["patch"]
    assert all(name not in result["patch"] for name in ("other session", "untracked.md", "large.txt"))
    assert not result["truncated"]
    large = compare(revision, newer)["SessionBranchChanges"]
    assert large["truncated"] and "large.txt" in large["patch"]
    assert len(large["patch"].encode()) <= 128 * 1024 and large["patch"].endswith("\n")
    assert not marker.exists()
    assert target.read_text() == "other session unstaged\n"
    assert git(project, "rev-parse", ":document.md") == staged
    assert compare(revision, revision)["SessionBranchChanges"]["patch"] == ""
    assert "Error" in compare("--help", revision)
    assert "Error" in compare(base, "HEAD")
    print(f"PASS {label}: pinned commits despite HEAD moving, staged/unstaged/untracked excluded, bounded patch and helpers disabled", flush=True)


def check_automation(binary, runtime, env, cwd):
    def cli(*args, check=True):
        return subprocess.run([binary, "automation", "--runtime", str(runtime), *args],
                              env=env, cwd=cwd, text=True, capture_output=True, check=check)
    bad = cli("run", "fixture", "--", "/bin/sh", "-c", "echo first-failed; exit 7", check=False)
    assert bad.returncode != 0
    cli("run", "fixture", "--", "/bin/sh", "-c", "echo second-succeeded")
    history = json.loads(cli("history", "fixture").stdout)
    results = {row["result"]:row for row in history["runs"]}
    assert results["failed"]["exit"] == 7 and results["success"]["exit"] == 0
    def read(row):
        return rpc(runtime, {"AutomationHistory":{"name":"fixture", "run":row["id"]}})["Text"]
    assert "first-failed" in read(results["failed"]) and "second-succeeded" in read(results["success"])
    cli("schedule", "fixture", "5", "--", "/bin/sh", "-c", "echo scheduled-start; sleep 18")
    def running():
        state = rpc(runtime, {"AutomationHistory":{"name":"fixture","run":None}})["AutomationHistory"]
        return next((row for row in state["runs"] if row["result"] == "running" and row["id"].startswith("run-scheduled-")), None)
    active = until(running)
    cli("stop", "fixture", active["id"])
    def stopped():
        state = json.loads(cli("history", "fixture").stdout)
        if any(row["id"] == active["id"] and row["result"] == "stopped" for row in state["runs"]):
            return state
    state = until(stopped)
    assert state["schedule"]["next"] is not None
    second = until(running)
    assert second["id"] != active["id"]
    cli("pause", "fixture")
    cli("stop", "fixture", second["id"])
    def finished():
        return any(row["id"] == second["id"] and row["result"] == "stopped"
                   for row in json.loads(cli("history", "fixture").stdout)["runs"])
    until(finished)
    assert json.loads(cli("history", "fixture").stdout)["schedule"]["next"] is None
    print("PASS automation: separate failed and successful logs, real scheduled execution, stop kept schedule, pause cleared next run", flush=True)


def main():
    binary = Path(sys.argv[1]).resolve()
    hosts = []
    with tempfile.TemporaryDirectory(prefix="fibo-all-", dir="/tmp") as base:
        try:
            first = start(Path(base).resolve() / "a", binary, "alpha")
            hosts.append(first[0])
            second = start(Path(base).resolve() / "b", binary, "beta")
            hosts.append(second[0])
            for label, (_, runtime, _, project, revision, transcript, citation) in zip(("alpha", "beta"), (first, second)):
                check_source(runtime, project, revision, transcript, citation, label)
            assert first[3].name == second[3].name and first[4] != second[4]
            check_automation(binary, first[1], first[2], first[3])
        finally:
            for host in hosts:
                host.terminate()
            for host in hosts:
                host.wait(timeout=10)


if __name__ == "__main__":
    main()
