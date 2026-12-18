#!/bin/bash
# ⌘P on this machine finds a saved message only another machine in the window has. As in
# hosts-evidence.sh, a second host with its own HOME plays machine `far`, reached through a
# fake ssh whose `-L` links to its socket; far's HOME holds one Codex log with the words.
# Needs a debug build with visual tests:
#   cargo build -p fibo-host -p fibo-app --features fibo-app/visual-test
# Prints PASS; saves shots to $R/shots.
set -euo pipefail
REPO=$(cd "$(dirname "$0")/.." && pwd)
R=${MOORING_EVIDENCE_TMP:-/private/tmp/mooring-rs}
WORDS=${MOORING_REMOTE_SEARCH_WORDS:-feat/mcp-canvas-far}
FAR=
cleanup() {
  pkill -9 -f "fake-forward-$R" 2>/dev/null || true
  if [ -n "$FAR" ]; then kill "$FAR" 2>/dev/null || true; fi
  pkill -f "serve --runtime $R/" 2>/dev/null || true
}
trap cleanup EXIT
rm -rf "$R"; mkdir -p "$R/home/.config/fibo" "$R/bin" "$R/shots" "$R/farhome/code"
mkdir -p "$R/farhome/.codex/sessions" "$R/home/.codex/sessions"
mkdir -m 700 "$R/far" "$R/rt"
python3 -I - "$R/farhome" "$WORDS" <<'PY'
import json, pathlib, sys, time
home, words = pathlib.Path(sys.argv[1]), sys.argv[2]
now = int(time.time())
records = [
    # A folder under /tmp would make it a 临时目录会话, which no palette lists.
    (now - 600, 'session_meta', {'id': 'far-search', 'cwd': '/Users/far/code/api', 'source': 'cli',
                                 'originator': 'codex-tui', 'thread_source': 'user'}),
    (now - 600, 'event_msg', {'type': 'user_message', 'message': '画布活动接口合进去了吗'}),
    (now - 590, 'event_msg', {'type': 'task_started', 'turn_id': 't1'}),
    (now - 500, 'event_msg', {'type': 'agent_message',
                              'message': f'#2193 已经合进 {words}，CI 全绿。上 dev 后麻烦说一声。'}),
    (now - 490, 'event_msg', {'type': 'task_complete', 'last_agent_message': '已合并。'}),
]
(home / '.codex/sessions/far-search.jsonl').write_text(''.join(
    json.dumps({'timestamp': at, 'type': t, 'payload': p}, ensure_ascii=False) + '\n'
    for at, t, p in records))
PY
cat > "$R/bin/ssh" <<SH
#!/bin/bash
forward=""
while [ \$# -gt 0 ]; do
  case "\$1" in
    -L) forward="\$2"; shift 2 ;;
    -o) shift 2 ;;
    -*) shift ;;
    *) shift; break ;;
  esac
done
if [ -n "\$forward" ]; then
  ln -sf "\${forward#*:}" "\${forward%%:*}"
  exec -a "fake-forward-$R" sleep 86400
fi
HOME=$R/farhome SHELL=/bin/bash exec /bin/sh -c "\$*"
SH
chmod +x "$R/bin/ssh"
printf '#!/bin/sh\nMOORING_RUNTIME=%s/far exec %s/target/debug/fibo "$@"\n' "$R" "$REPO" > "$R/far-fibo"
chmod +x "$R/far-fibo"
printf '[{"host":"far","path":"%s/far-fibo"}]' "$R" > "$R/home/.config/fibo/machines.json"
env -i PATH=/usr/bin:/bin HOME="$R/farhome" SHELL=/bin/bash LANG=en_US.UTF-8 \
  "$REPO/target/debug/fibo" serve --runtime "$R/far" > "$R/far.log" 2>&1 &
FAR=$!
set +e
PATH="$R/bin:$PATH" HOME="$R/home" SHELL=/bin/bash MOORING_REMOTE_SEARCH_EVIDENCE="$WORDS" \
  perl -e 'alarm 180; exec @ARGV' "$REPO/target/debug/fibo-app" --runtime "$R/rt" --visual-evidence "$R/shots" > "$R/app.log" 2>&1
APP_STATUS=$?
set -e
echo "app exit $APP_STATUS"
grep -E '^remote search PASS:|panicked|assert' "$R/app.log" || tail -20 "$R/app.log"
ls "$R/shots"
exit "$APP_STATUS"
