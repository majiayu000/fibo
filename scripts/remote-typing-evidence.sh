#!/bin/bash
# Typing into another machine's terminal from its peek, end to end without a second Mac:
# a second host here, reached through a fake ssh. Needs a debug build with visual tests:
#   cargo build -p fibo-host -p fibo-app --features fibo-app/visual-test
# Prints PASS and saves the peek to $R/shots/remote-typing.png.
set -eu
REPO=$(cd "$(dirname "$0")/.." && pwd)
R=${MOORING_EVIDENCE_TMP:-$(mktemp -d /private/tmp/mooring-rt.XXXXXX)}
echo "evidence: $R"
mkdir -p "$R"
mkdir -m 700 "$R/far" "$R/rt" "$R/home" "$R/claude" "$R/shots" "$R/bin" "$R/farhome"
mkdir -p "$R/home/.config/fibo"
cat > "$R/bin/ssh" <<'SH'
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
  echo $$ > "$(dirname "$0")/forward.pid"
  exec sleep 86400
fi
exec /bin/sh -c "$*"
SH
chmod +x "$R/bin/ssh"
printf '#!/bin/sh\nexec "%s/target/debug/fibo" "$@" --runtime "%s/far"\n' "$REPO" "$R" > "$R/far-fibo"
chmod +x "$R/far-fibo"
printf '[{"host":"far","path":"%s/far-fibo"}]' "$R" > "$R/home/.config/fibo/machines.json"
# These look at the other machine in the peek: since 11-14 a click opens that machine itself
# unless peek is turned on in settings.
echo on > "$R/home/.config/fibo/peek"
env -i PATH=/usr/bin:/bin HOME="$R/farhome" LANG=en_US.UTF-8 \
  "$REPO/target/debug/fibo" serve --runtime "$R/far" > "$R/far.log" 2>&1 &
FAR=$!
cleanup() {
  kill "$FAR" 2>/dev/null || true
  # The window may have already closed its forward. Cleanup must not decide the result.
  if [ -s "$R/bin/forward.pid" ]; then
    kill "$(cat "$R/bin/forward.pid")" 2>/dev/null || true
  fi
}
trap cleanup EXIT
python3 -I - "$R" <<'PY'
import json, socket, struct, sys, time
R = sys.argv[1]; SOCK = R + '/far/workbench.sock'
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
print(list(rpc({'Edit': {'edit': {'AddSpace': {'id': 's', 'name': 'far', 'cwd': '/tmp'}}}})))
print(list(rpc({'Launch': {'id': 'far', 'space': 's', 'argv': ['/bin/sh', '-c', "stty -echo -icanon; exec cat >> '%s/typed.txt'" % R], 'cwd': '/tmp', 'cols': 100, 'rows': 30}})))
print(list(rpc({'Edit': {'edit': {'CreateTab': {'tab': {'id': 't', 'space': 's', 'title': '', 'default_task': None, 'layout': {'Leaf': 'far'}}}}}})))
PY
app_exit=0
PATH=$R/bin:$PATH HOME=$R/home CODEX_HOME=$R/home/.codex CLAUDE_CONFIG_DIR=$R/claude MOORING_REMOTE_TYPING_EVIDENCE=1 MOORING_FAR_TYPED=$R/typed.txt \
  perl -e 'alarm 90; exec @ARGV' "$REPO/target/debug/fibo-app" --runtime "$R/rt" --visual-evidence "$R/shots" > "$R/app.log" 2>&1 || app_exit=$?
echo "app exit $app_exit"
grep -E "PASS|panicked|assert" -A2 "$R/app.log" | head
echo "typed: $(cat "$R/typed.txt" 2>/dev/null | tr '\n' '|')"
if [ "$app_exit" != 0 ]; then exit "$app_exit"; fi
test -s "$R/shots/remote-typing.png"
python3 -I - "$R" <<'PY'
import json, socket, struct, sys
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
    send(s, {'Attach': {'id': 'far', 'takeover': False, 'watch': True}})
    a = recv(s)['Attached']
    print('far size: %sx%s (launched 100x30; a taken peek sizes it to itself)' % (a['cols'], a['rows']))
    assert (a['cols'], a['rows']) != (100, 30), 'the first layout never resized the terminal'
import pathlib, shlex
root = pathlib.Path(R)
line, path = (root / 'typed.txt').read_text().split('\n')
assert line == 'hello-far', 'the first line must arrive exactly once, including after paint'
saved, = map(pathlib.Path, shlex.split(path))
assert saved.parent.samefile(root / 'far/dropped-files')
assert saved.name.endswith('-sample ($1).pdf')
assert saved.read_bytes() == (root / 'sample ($1).pdf').read_bytes()
print('remote drop PASS: exact bytes and one escaped remote path without Enter')
PY
ls "$R/shots"
