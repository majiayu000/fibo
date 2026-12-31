# A stand-in for an Agent's screen, drawn as measured on Claude Code 2.1.357 and Codex.
# argv: `claude` | `codex` | `codex-plain` | `menu`, then the words already typed. All input goes to `got`.
import os, re, select, sys, time, tty

kind, text = sys.argv[1], sys.argv[2] if len(sys.argv) > 2 else ''
tty.setraw(0)
got = open('got-' + kind, 'wb', buffering=0)
rule = '─' * 100
row, sent = 1, []


def draw():
    if kind == 'menu':
        own = text or 'Type something else'
        if os.path.exists('garble') and text:
            own = text + '?'
        rows = [('Red', 'Loud and easy to spot'), ('Blue', 'Calm'), (own, None)]
        page = [rule, '  Ask · Color', '', '  Which color should the button be?', '']
        for n, (label, note) in enumerate(rows, 1):
            lines = label.split('\n')
            page.append(f"  {'❯' if n == row else ' '} {n}. {lines[0]}")
            page += ['       ' + l for l in lines[1:]] + (['       ' + note] if note else [])
        verb = 'submit' if row == 3 else 'select'
        page += ['', f'  ↑/↓ to navigate · enter to {verb} · esc to cancel']
        if sent:
            page = ['ANSWERED']
    else:
        mark = '❯' if kind == 'claude' else '›'
        box = mark + ' ' + text.replace('\n', '\n  ')
        page = [f'{mark} {s}' for s in sent] + ['', '⏺ READY', '']
        if kind == 'claude':
            page += [rule, box, rule]
        elif kind == 'codex-plain':
            # NO_COLOR with the editing cursor back on the first line.
            page += [box[:2] + '\x1b7' + box[2:], '', '  GPT-6 · /tmp', '  ← for agents · ? for shortcuts\x1b8']
        else:
            # Codex keeps its cursor in the shaded box, above the unshaded footer.
            page += ['\x1b[48;5;235m' + box + '\x1b7\x1b[0m', '', '  GPT-6 · /tmp\x1b8']
    print('\x1b[2J\x1b[H\x1b[?2004h' + '\n'.join(page).replace('\n', '\r\n'), end='', flush=True)


draw()
data = b''
while True:
    if not select.select([0], [], [], .05)[0]:
        continue
    chunk = os.read(0, 65536)
    got.write(chunk)
    data += chunk
    while data:
        paste = re.match(rb'\x1b\[200~(.*?)\x1b\[201~', data, re.S)
        if paste:
            text += re.sub(r'(\S*\.png)', '[Image #1]', paste[1].decode())
            data = data[paste.end():]
        elif data.startswith(b'\x1b[200~'):
            break
        elif data.startswith(b'\x1b[B'):
            row, data = min(row + 1, 3), data[3:]
            if os.path.exists('stuck'):
                row = 1
        elif data[:1] == b'\r':
            # The box is cleared a moment after Enter, as a busy CLI does.
            time.sleep(.4)
            sent.append(text)
            text, data = '', data[1:]
        else:
            text, data = text + data[:1].decode('latin1'), data[1:]
    draw()
