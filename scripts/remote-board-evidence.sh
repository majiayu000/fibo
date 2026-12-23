#!/bin/bash
# Another machine's sessions on the board, end to end without a second Mac: a second
# host here, reached through a fake ssh, with one Codex session that finished a turn.
# Needs a debug build with visual tests:
#   cargo build -p fibo-host -p fibo-app --features fibo-app/visual-test
# Prints PASS, what the other machine recorded, and saves the board to $R/shots.
# MOORING_FIXTURE_PR=1 also checks that only the other machine's fake gh runs.
# MOORING_FIXTURE_LIMIT=1 instead stops that turn on its usage limit, and checks 额度恢复后接着做
# and 交给另一家 from its card. MOORING_EVIDENCE_BIN runs another build's programs (a before picture).
set -u
REPO=$(cd "$(dirname "$0")/.." && pwd)
BIN=${MOORING_EVIDENCE_BIN:-$REPO/target/debug}
R=${MOORING_EVIDENCE_TMP:-/private/tmp/mooring-rb}
rm -rf $R; mkdir -p $R/home/.config/fibo $R/claude $R/shots $R/bin $R/farhome/.codex/sessions $R/farhome/.claude/projects
mkdir -m 700 $R/far $R/rt
cat > $R/bin/ssh <<'SH'
#!/bin/sh
# Fake ssh: drops options and the host, runs the command here. `-N -L here:there` links
# here to there and stays up like the window's forward to that machine's own host.
forward=""
while [ $# -gt 0 ]; do
  case "$1" in
    -L) forward="$2"; shift 2 ;;
    -o) shift 2 ;;
    -*) shift ;;
    *) shift; break ;;
  esac
done
if [ -n "$forward" ]; then
  ln -sf "${forward#*:}" "${forward%%:*}"
  # Named after this run's folder so the end of the script finds it (bin/ssh is in it).
  exec -a "fake-forward-$(dirname "$(dirname "$0")")" sleep 86400
fi
exec /bin/sh -c "$*"
SH
chmod +x $R/bin/ssh
printf '#!/bin/sh\nexec %s/fibo "$@" --runtime %s/far\n' "$BIN" "$R" > $R/far-fibo; chmod +x $R/far-fibo
# The PR fixture checks one connection. Otherwise reach that same workspace twice.
if [ "${MOORING_FIXTURE_PR:-}" = 1 ]; then
  printf '[{"host":"far","path":"%s/far-fibo"}]' "$R" > "$R/home/.config/fibo/machines.json"
else
  printf '[{"host":"far","path":"%s/far-fibo"},{"host":"far2","path":"%s/far-fibo"}]' "$R" "$R" > "$R/home/.config/fibo/machines.json"
fi
# These look at the other machine in the peek: since 11-14 a click opens that machine itself
# unless peek is turned on in settings.
echo on > $R/home/.config/fibo/peek
ln -s /bin/sh $R/codex
project=/tmp
far_path=/usr/bin:/bin
if [ "${MOORING_FIXTURE_PR:-}" = 1 ]; then
  project="$R/project"
  mkdir -p "$project/.git" "$R/far-bin"
  echo 'ref: refs/heads/from-far' > "$project/.git/HEAD"
  echo 'Build Mac' > "$R/far/machine-name"
  echo 'Desk Mac' > "$R/rt/machine-name"
  echo on > "$R/home/.config/fibo/pr-status"
  cat > "$R/far-bin/gh" <<'SH'
#!/bin/sh
printf '%s\n' "$PWD" "$@" >> "$0.calls"
echo '{"number":807,"url":"https://github.com/example/fixture/pull/807","state":"OPEN","statusCheckRollup":[{"__typename":"CheckRun","name":"Build","workflowName":"CI","detailsUrl":"https://github.com/example/fixture/actions/runs/7/job/8","status":"COMPLETED","conclusion":"FAILURE"}]}'
SH
  cp "$R/far-bin/gh" "$R/bin/gh"
  chmod +x "$R/far-bin/gh" "$R/bin/gh"
  : > "$R/far-bin/gh.calls"
  : > "$R/bin/gh.calls"
  far_path="$R/far-bin:$far_path"
fi
env -i PATH="$far_path" HOME=$R/farhome CODEX_HOME=$R/farhome/.codex CLAUDE_CONFIG_DIR=$R/farhome/.claude LANG=en_US.UTF-8 \
  $BIN/fibo serve --runtime $R/far > $R/far.log 2>&1 &
FAR=$!
python3 -I - "$R" "$project" <<'PY'
import json, os, socket, struct, sys, time
R = sys.argv[1]; SOCK = R + '/far/workbench.sock'
project = sys.argv[2]
def read(s, n):
    b = b''
    while len(b) < n:
        c = s.recv(n - len(b)); assert c; b += c
    return b
def send(s, o):
    b = b'\1' + json.dumps(o).encode(); s.sendall(struct.pack('>I', len(b)) + b)
def recv(s): return json.loads(read(s, struct.unpack('>I', read(s, 4))[0])[1:])
def rpc(o):
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(10); s.connect(SOCK); send(s, {'Hello': {'major': 3}}); recv(s); send(s, o); return recv(s)
for _ in range(100):
    try: rpc('Workspace'); break
    except Exception: time.sleep(0.1)
now = int(time.time()); log = R + '/farhome/.codex/sessions/far-codex.jsonl'
records = [(now - 600, 'session_meta', {'id': 'far-codex', 'cwd': project, 'source': 'cli', 'originator': 'codex-tui', 'thread_source': 'user'}),
           (now - 600, 'event_msg', {'type': 'user_message', 'message': '整理远程看板的验收清单'}),
           (now - 600, 'event_msg', {'type': 'task_started', 'turn_id': 'far-turn'}),
           (now - 60, 'event_msg', {'type': 'task_complete', 'last_agent_message': '清单已整理好，请核对。'})]
if os.environ.get('MOORING_FIXTURE_LIMIT') == '1':
    # Codex names the moment in the machine's own zone, to the minute.
    renews = time.strftime('%b %dth, %Y %I:%M %p', time.localtime(now + 7200))
    records[-1] = (now - 60, 'event_msg', {'type': 'task_complete', 'turn_id': 'far-turn', 'last_agent_message': None, 'error': {
        'message': 'You\u2019ve hit your usage limit. Visit https://chatgpt.com/settings/usage to purchase more credits or try again at ' + renews + '.',
        'codex_error_info': 'usage_limit_exceeded'}})
open(log, 'w').write(''.join(json.dumps({'timestamp': at, 'type': t, 'payload': p}, ensure_ascii=False) + '\n' for at, t, p in records))
print(list(rpc({'Edit': {'edit': {'AddSpace': {'id': 's', 'name': 'far', 'cwd': project}}}})))
print(list(rpc({'Edit': {'edit': {'AddSpace': {'id': 'empty', 'name': 'empty', 'cwd': ''}}}})))
# Bracketed paste on, as the real CLI has it: without it the host takes no message of several lines.
script = 'exec 3<' + log + '; printf "\\033[?2004h"; printf "%s\\n" "› 整理远程看板的验收清单" "清单已整理好，请核对。"; while IFS= read -r l; do :; done'
print(list(rpc({'Launch': {'id': 'far', 'space': 's', 'argv': [R + '/codex', '-c', script], 'cwd': project, 'cols': 100, 'rows': 30}})))
print(list(rpc({'Edit': {'edit': {'CreateTab': {'tab': {'id': 't', 'space': 's', 'title': '', 'default_task': None, 'layout': {'Leaf': 'far'}}}}}})))
deadline = time.time() + 30
while not rpc('Workspace')['Workspace']['agent_sessions']:
    assert time.time() < deadline, 'never indexed'; time.sleep(0.2)
pid = next(t for t in rpc('Workspace')['Workspace']['terminals'] if t['id'] == 'far')['pid']
print(list(rpc({'Hook': {'runtime': 'Codex', 'pid': pid, 'cli_session_id': 'far-codex', 'transcript': log, 'ended': False, 'event': None}})))
seen = rpc('Workspace')['Workspace']['settings']['notifications']
change = {'Notifications': {'seen': seen, 'value': True}}
assert 'Workspace' in rpc({'Edit': {'edit': {'SetSetting': change}}})
PY
PATH=$R/bin:$PATH HOME=$R/home CLAUDE_CONFIG_DIR=$R/claude CODEX_HOME=$R/home/.codex MOORING_REMOTE_BOARD_EVIDENCE=1 \
  perl -e 'alarm 120; exec @ARGV' $BIN/fibo-app --runtime $R/rt --visual-evidence $R/shots > $R/app.log 2>&1
app_exit=$?
echo "app exit $app_exit"
grep -E "PASS|panicked|assert" -A2 $R/app.log | head
python3 -I - "$R" <<'PY'
import json, os, socket, struct, sys
R = sys.argv[1]
def read(s, n):
    b = b''
    while len(b) < n:
        c = s.recv(n - len(b)); assert c; b += c
    return b
def send(s, o):
    b = b'\1' + json.dumps(o).encode(); s.sendall(struct.pack('>I', len(b)) + b)
def recv(s): return json.loads(read(s, struct.unpack('>I', read(s, 4))[0])[1:])
with socket.socket(socket.AF_UNIX) as s:
    s.settimeout(10); s.connect(R + '/far/workbench.sock'); send(s, {'Hello': {'major': 3}}); recv(s)
    send(s, 'Workspace'); w = recv(s)['Workspace']
if os.environ.get('MOORING_FIXTURE_LIMIT') == '1':
    # Ticked on the other machine's own host, for the turn the card showed.
    ticked = w['scheduled'][w['agent_sessions'][0]['id']]
    print('far scheduled:', ticked)
    assert ticked['work']['Continue']['terminal'] == 'far', ticked
    sys.exit()
print('far outcome:', [x['outcome'] for x in w['agent_sessions']])
print('far terminals:', [(t['id'], t['state']) for t in w['terminals']])
print('far tabs:', [t['id'] for t in w['tabs']])
assert [x['outcome'] for x in w['agent_sessions']] == ['Completed']
assert not w['tabs'] and not any(t['state'] == 'Running' for t in w['terminals'])
PY
readback=$?
kill $FAR 2>/dev/null; sleep 1; pkill -f "$R/far" 2>/dev/null
ls $R/shots
# The window's children shrug off TERM: the forward it left goes with KILL.
pkill -9 -f "fake-forward-$R" 2>/dev/null || true
if [ "$app_exit" != 0 ]; then exit "$app_exit"; fi
if [ "$readback" != 0 ]; then exit "$readback"; fi
if [ "${MOORING_FIXTURE_PR:-}" != 1 ]; then exit 0; fi
python3 -I - "$R" "$app_exit" <<'PY'
from pathlib import Path
import sys
root = Path(sys.argv[1]).resolve()
assert int(sys.argv[2]) == 0, 'the board walkthrough failed'
local = (root / 'bin/gh.calls').read_text()
far = (root / 'far-bin/gh.calls').read_text()
expected = f"{root}/project\npr\nview\n--json\nnumber,url,state,isDraft,reviewDecision,statusCheckRollup\n"
assert (local, far) == ('', expected), (local, far)
print('remote PR PASS: one lookup on the session owner, none locally')
PY
