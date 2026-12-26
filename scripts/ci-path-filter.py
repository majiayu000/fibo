#!/usr/bin/env python3
"""Whether a check runs: writes run=false to GITHUB_OUTPUT only for a pull request that touches
none of PATHS, and run=true for every other event and for a pull request with no changed paths.

PATHS is what `on.pull_request.paths` held, moved into the job: a required check must report on
every pull request, and a workflow-level filter leaves it pending forever on the rest (#507).
One GitHub filter pattern per line, in order: `**` crosses folders (`**/` also matches none), `*`
stays inside one, and a later `!pattern` takes back what the lines before it matched.
"""
import os
import pathlib
import re
import subprocess


def compile_pattern(glob):
    # GitHub's ? + and [] mean something else than in a shell; refuse them rather than match nothing.
    if re.search(r"[?+\[\]]", glob):
        raise SystemExit(f"{glob!r}: only ** and * are understood here")
    regex = re.escape(glob).replace(r"\*\*/", "(?:.*/)?").replace(r"\*\*", ".*").replace(r"\*", "[^/]*")
    # Git paths are NUL-delimited. A directory name can contain a newline.
    return re.compile(regex, re.DOTALL)


def touches(path, rules):
    hit = False
    for negated, regex in rules:
        if regex.fullmatch(path):
            hit = not negated
    return hit


rules = [(line.startswith("!"), compile_pattern(line.removeprefix("!"))) for line in os.environ["PATHS"].split()]
run = True
if os.environ["EVENT_NAME"] == "pull_request":
    # Checkout is GitHub's PR merge commit; its first parent is the base. A file moved out of a
    # covered folder changes that folder too, so a rename lists both names.
    diff = subprocess.check_output(["git", "diff", "--no-renames", "--name-only", "-z", "HEAD^", "HEAD"])
    paths = [os.fsdecode(path) for path in diff.split(b"\0") if path]
    run = not paths or any(touches(path, rules) for path in paths)
with pathlib.Path(os.environ["GITHUB_OUTPUT"]).open("a") as output:
    output.write(f"run={str(run).lower()}\n")
