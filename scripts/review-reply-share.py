#!/usr/bin/env python3
"""How much of the follow-up typing went through 逐个验收's reply box, against the line in
docs/decisions/2026-12-22-review-reply.md: under 15% over two weeks, the box goes.

  python3 scripts/review-reply-share.py [--days 14] [--db FILE] [--tally FILE]

Counts only this machine: replies to another machine's sessions have no follow-ups here to
stand against. A follow-up is a user message with something before it, in a session that ran
in a Fibo terminal; a reply from the box is one too. Reads only, prints no message.
"""
import argparse, json, pathlib, sqlite3, time

LINE = 0.15
home = pathlib.Path.home()
args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
args.add_argument('--days', type=int, default=14)
args.add_argument('--db', type=pathlib.Path)
args.add_argument('--tally', type=pathlib.Path, default=home / '.config/fibo/review-replies.jsonl')
args = args.parse_args()
runtimes = [home / '.local/share' / name / 'workbench.sqlite' for name in ('keepline-workbench', 'mooring-workbench', 'fibo-workbench')]
db = args.db or next((p for p in runtimes if p.exists()), None)
if db is None:
    raise SystemExit('no workbench.sqlite found; pass --db')

replies = [json.loads(line) for line in args.tally.read_text().splitlines()] if args.tally.exists() else []
if not replies:
    raise SystemExit(f'nothing counted yet in {args.tally}')
# Before the first reply the box may not have been installed: those days are not its fault.
since = max(int(time.time()) - args.days * 86400, min(r['at'] for r in replies))
replies = [r for r in replies if r['at'] >= since]
here = [r for r in replies if not r['remote']]
follow_ups = sqlite3.connect(f'file:{db}?mode=ro', uri=True).execute('''
    select count(*) from session_records u where u.kind = 'user' and u.at >= ?
      and u.path in (select transcript from agent_sessions where terminal_id is not null)
      and exists (select 1 from session_records p where p.path = u.path and p.at > 0
                  and p.kind in ('user', 'assistant') and p.at < u.at)''', (since,)).fetchone()[0]
print(f'since {time.strftime("%Y-%m-%d %H:%M", time.localtime(since))}, {(time.time() - since) / 86400:.1f} days')
print(f'replies from the box: {len(here)} here ({sum(r["asked"] for r in here)} to a question), {len(replies) - len(here)} to other machines')
print(f'follow-ups here: {follow_ups}')
if follow_ups:
    share = len(here) / follow_ups
    print(f'share: {share:.0%}, {"at or over" if share >= LINE else "under"} the {LINE:.0%} line')
