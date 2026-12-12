#!/bin/bash
# The left column's layouts for other machines, end to end without a second Mac: a second
# host here, reached through a fake ssh, and a third machine that never connects. Each
# host has one Codex session that finished a turn.
# Needs a debug build with visual tests:
#   cargo build -p fibo-host -p fibo-app --features fibo-app/visual-test
# Prints PASS and saves every step to $R/shots.
set -u
REPO=$(cd "$(dirname "$0")/.." && pwd)
R=${MOORING_EVIDENCE_TMP:-/private/tmp/mooring-rs}
rm -rf $R; mkdir -p $R/home/.config/fibo $R/home/.codex/sessions $R/claude $R/shots $R/bin $R/farhome/.codex/sessions $R/farhome/.claude/projects
# A blinking cursor would read as something changing right of the column.
printf '{"cursor_blink": false}\n' > $R/home/.config/fibo/terminal-text.json
# MOORING_EVIDENCE_THEME=<mode>:<theme id> looks at everything in that theme, e.g. light:paper.
if [ -n "${MOORING_EVIDENCE_THEME:-}" ]; then
  printf '%s' "${MOORING_EVIDENCE_THEME%%:*}" > $R/home/.config/fibo/appearance
  printf '%s' "${MOORING_EVIDENCE_THEME#*:}" > $R/home/.config/fibo/theme-${MOORING_EVIDENCE_THEME%%:*}
fi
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
    *) alias="$1"; shift; break ;;
  esac
done
if [ -n "$forward" ]; then
  ln -sf "${forward#*:}" "${forward%%:*}"
  # Named after this run's folder so the end of the script finds it (bin/ssh is in it).
  exec -a "fake-forward-$(dirname "$(dirname "$0")")" sleep 86400
fi
if [ "${MOORING_DELAYED_NAV_EVIDENCE:-}" = 1 ] && [ "${alias:-}" = "me@far" ]; then
  sleep 3
fi
exec /bin/sh -c "$*"
SH
chmod +x $R/bin/ssh
printf '#!/bin/sh\nexec %s/target/debug/fibo "$@" --runtime %s/far\n' "$REPO" "$R" > $R/far-fibo; chmod +x $R/far-fibo
printf '[{"host":"me@far","path":"%s/far-fibo"},{"host":"gone","path":"/nonexistent/fibo"}]' "$R" > $R/home/.config/fibo/machines.json
# These look at the other machine in the peek: since 11-14 a click opens that machine itself
# unless peek is turned on in settings.
# MOORING_EVIDENCE_PEEK=off looks at the window's own default instead.
echo "${MOORING_EVIDENCE_PEEK:-on}" > $R/home/.config/fibo/peek
ln -s /bin/sh $R/codex
env -i PATH=/usr/bin:/bin HOME=$R/farhome CODEX_HOME=$R/farhome/.codex CLAUDE_CONFIG_DIR=$R/farhome/.claude LANG=en_US.UTF-8 \
  $REPO/target/debug/fibo serve --runtime $R/far > $R/far.log 2>&1 &
FAR=$!
env -i PATH=/usr/bin:/bin HOME=$R/home CODEX_HOME=$R/home/.codex CLAUDE_CONFIG_DIR=$R/claude LANG=en_US.UTF-8 \
  $REPO/target/debug/fibo serve --runtime $R/rt > $R/here.log 2>&1 &
HERE=$!
python3 -I - "$R" <<'PY'
import json, os, socket, struct, sys, time
R = sys.argv[1]
def read(s, n):
    b = b''
    while len(b) < n:
        c = s.recv(n - len(b)); assert c; b += c
    return b
def send(s, o):
    b = b'\1' + json.dumps(o).encode(); s.sendall(struct.pack('>I', len(b)) + b)
def recv(s): return json.loads(read(s, struct.unpack('>I', read(s, 4))[0])[1:])
def setup(sock, home, name, term, say):
    def rpc(o):
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(10); s.connect(sock); send(s, {'Hello': {'major': 3}}); recv(s); send(s, o); return recv(s)
    for _ in range(100):
        try: rpc('Workspace'); break
        except Exception: time.sleep(0.1)
    now = int(time.time()); log = home + '/.codex/sessions/' + name + '.jsonl'
    records = [(now - 600, 'session_meta', {'id': name, 'cwd': '/tmp', 'source': 'cli', 'originator': 'codex-tui', 'thread_source': 'user'}),
               (now - 600, 'event_msg', {'type': 'user_message', 'message': say}),
               (now - 600, 'event_msg', {'type': 'task_started', 'turn_id': name + '-turn'}),
               (now - 60, 'event_msg', {'type': 'task_complete', 'last_agent_message': '已整理好，请核对。'})]
    open(log, 'w').write(''.join(json.dumps({'timestamp': at, 'type': t, 'payload': p}, ensure_ascii=False) + '\n' for at, t, p in records))
    rpc({'Edit': {'edit': {'AddSpace': {'id': 's', 'name': name, 'cwd': '/tmp'}}}})
    rpc({'Edit': {'edit': {'AddSpace': {'id': 'empty', 'name': '空的', 'cwd': '/tmp'}}}})
    script = 'exec 3<' + log + '; printf "%s\\n" "› ' + say + '" "已整理好，请核对。"; while IFS= read -r l; do :; done'
    rpc({'Launch': {'id': term, 'space': 's', 'argv': [R + '/codex', '-c', script], 'cwd': '/tmp', 'cols': 100, 'rows': 30}})
    rpc({'Edit': {'edit': {'CreateTab': {'tab': {'id': 't', 'space': 's', 'title': '', 'default_task': None, 'layout': {'Leaf': term}}}}}})
    deadline = time.time() + 30
    while not rpc('Workspace')['Workspace']['agent_sessions']:
        assert time.time() < deadline, 'never indexed'; time.sleep(0.2)
    pid = next(t for t in rpc('Workspace')['Workspace']['terminals'] if t['id'] == term)['pid']
    rpc({'Hook': {'runtime': 'Codex', 'pid': pid, 'cli_session_id': name, 'transcript': log, 'ended': False, 'event': None}})
setup(R + '/far/workbench.sock', R + '/farhome', 'far-codex', 'far', '整理远程的验收清单')
setup(R + '/rt/workbench.sock', R + '/home', 'here-codex', 'here', '整理本机的验收清单')
if os.environ.get('MOORING_UNLINKED_CLICK_EVIDENCE') == '1':
    # A program on the other machine that reports itself and no conversation: 未关联的终端.
    def far(o):
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(10); s.connect(R + '/far/workbench.sock'); send(s, {'Hello': {'major': 3}}); recv(s); send(s, o); return recv(s)
    far({'Launch': {'id': 'loose', 'space': 's', 'argv': ['/bin/sh', '-c', 'printf "\\033]7501;state=idle\\033\\\\"; while :; do sleep 60; done'], 'cwd': '/tmp', 'cols': 100, 'rows': 30}})
    far({'Edit': {'edit': {'CreateTab': {'tab': {'id': 't2', 'space': 's', 'title': '', 'default_task': None, 'layout': {'Leaf': 'loose'}}}}}})
PY
# Keep the first failing window's exit code while still finishing cleanup.
cleanup_failure() {
  printf 'remote-sidebar-evidence: %s failed (exit %s)\n' "$1" "$2" >&2
  if [ "$status" -eq 0 ]; then status=$2; fi
}
stop_fixture_hosts() {
  local pid code
  for pid in "$FAR" "$HERE"; do
    # The disconnect test normally stops FAR before the script returns.
    kill "$pid" 2>/dev/null || {
      code=$?
      if kill -0 "$pid" 2>/dev/null; then cleanup_failure "kill $pid" "$code"; fi
    }
  done
}
stop_fixture_matches() {
  local code
  pkill "$@" || {
    code=$?
    # A clean shutdown leaves no matching process (pkill exit 1).
    if [ "$code" -ne 1 ]; then cleanup_failure pkill "$code"; fi
  }
}
if [ "${MOORING_QUIET_RESUME_EVIDENCE:-}" = 1 ]; then
  python3 -I - "$R/home/.config/fibo/machines.json" <<'PYTHON'
import json, sys
from pathlib import Path
path = Path(sys.argv[1])
machines = json.loads(path.read_text())
machines[0]['quiet'] = True
path.write_text(json.dumps(machines))
PYTHON
  PATH=$R/bin:$PATH HOME=$R/home CLAUDE_CONFIG_DIR=$R/claude CODEX_HOME=$R/home/.codex MOORING_REMOTE_SIDEBAR_EVIDENCE=1 \
    perl -e 'alarm 45; exec @ARGV' "$REPO/target/debug/fibo-app" --runtime "$R/rt" --visual-evidence "$R/shots" > "$R/resume.log" 2>&1
  status=$?
  cat "$R/resume.log"
  stop_fixture_hosts
  stop_fixture_matches -f "fake-forward-$R"
  exit "$status"
fi
if [ "${MOORING_SEEN_VISIBILITY_EVIDENCE:-}" = 1 ] || [ "${MOORING_DELAYED_NAV_EVIDENCE:-}" = 1 ] || [ "${MOORING_UNLINKED_CLICK_EVIDENCE:-}" = 1 ]; then
  PATH=$R/bin:$PATH HOME=$R/home CLAUDE_CONFIG_DIR=$R/claude CODEX_HOME=$R/home/.codex MOORING_REMOTE_SIDEBAR_EVIDENCE=1 \
    perl -e 'alarm 55; exec @ARGV' "$REPO/target/debug/fibo-app" --runtime "$R/rt" --visual-evidence "$R/shots" > "$R/seen.log" 2>&1
  status=$?
  cat "$R/seen.log"
  stop_fixture_hosts
  stop_fixture_matches -f "fake-forward-$R"
  exit "$status"
fi
# About forty screenshots, each read back from the GPU: minutes on a busy machine.
PATH=$R/bin:$PATH HOME=$R/home CLAUDE_CONFIG_DIR=$R/claude CODEX_HOME=$R/home/.codex MOORING_REMOTE_SIDEBAR_EVIDENCE=1 MOORING_FAR_PID=$FAR \
  perl -e 'alarm 600; exec @ARGV' $REPO/target/debug/fibo-app --runtime $R/rt --visual-evidence $R/shots > $R/app.log 2>&1
status=$?
echo "app exit $status"
grep -E "PASS|panicked|assert|left:|right:" -A1 $R/app.log | head -12
# A new launch reads 先不管 back from machines.json.
PATH=$R/bin:$PATH HOME=$R/home CLAUDE_CONFIG_DIR=$R/claude CODEX_HOME=$R/home/.codex MOORING_REMOTE_SIDEBAR_EVIDENCE=1 MOORING_QUIET_RESTART=1 MOORING_FAR_PID=$FAR \
  perl -e 'alarm 60; exec @ARGV' $REPO/target/debug/fibo-app --runtime $R/rt --visual-evidence $R/shots > $R/relaunch.log 2>&1
relaunch=$?
echo "relaunch exit $relaunch"
if [ "$status" -eq 0 ]; then status=$relaunch; fi
grep -E "PASS|panicked|assert|left:|right:" -A1 $R/relaunch.log | head -6
stop_fixture_hosts
sleep 1 || cleanup_failure sleep "$?"
stop_fixture_matches -f "$R/"
ls "$R/shots" || cleanup_failure ls "$?"
# The window's children shrug off TERM: the forward it left goes with KILL.
stop_fixture_matches -9 -f "fake-forward-$R"
exit "$status"
