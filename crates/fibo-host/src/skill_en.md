# Driving Fibo Terminals

For coding agents: how to use `fibo` to read another Fibo terminal, prompt the agent inside it, wait for it to finish, and open a split pane beside yourself to run commands.

When the user asks you to customize Fibo itself (add commands, change the sidebar layout, show pane decorations, send notifications, change completion animations, or tweak status colors), read `fibo --skill plugins` instead.

## First verify you are inside Fibo

```sh
[ "$MOORING_ENV" = 1 ] || echo "Not in a Fibo terminal"
```

Fibo was previously named Mooring: the legacy `mooring` command still works. Always write new commands with `fibo`; read `MOORING_*` variables (older terminals only carry those), while `FIBO_*` holds the same values.

If `MOORING_ENV` is not `1`, stop and tell the user these commands only work inside terminals opened by Fibo — do not guess the runtime directory or start `fibo serve` yourself. `MOORING_TERMINAL` is the ID of your own terminal; do not send prompts to yourself.

## Only touch terminals the user named

- Only read or send to terminals the user explicitly asked you to inspect or drive. Other terminals hold the user's own work; leave them alone unless asked.
- If unsure which terminal the user means, run `list`, show the user, and ask before acting.
- Text sent to a terminal is just like typing there — it cannot be unsent.
- Only open `split` panes beside yourself (`$MOORING_TERMINAL`) or a terminal the user named; only `close` split panes you opened yourself unless asked.

## Commands

`<terminal>` may be a full ID, a unique ID prefix, or a unique tab title; only running terminals match. Every command accepts `--runtime <dir>`, which is unnecessary inside a Fibo terminal (`MOORING_RUNTIME` is read automatically).

Every command accepts only its documented flags: a misspelled flag (such as `--timout`) fails immediately, prints that command's usage, exits non-zero, and changes nothing. `-h` / `--help` anywhere prints usage without acting (except after `--`, which belongs to the subcommand). When unsure, run `fibo <command> --help` first.

| Command | Purpose |
|---|---|
| `fibo spaces [--json]` | The spaces, with each one's folder and id; `--space` takes either |
| `fibo list [--json]` | Running terminals: ID, agent, status, tab, and directory. `--json` items include `id` `cwd` `tab` `agent` `phase` `status` `status_label` `needs_you` `turn_seen` `title` `session`. Filter on `needs_you` for conversations that need attention. Hidden or deferred conversations can still be waiting. `turn_seen` reports whether a window recorded showing this turn, or null without a session or turn ID. A shown turn can still need review. `status` / `status_label` match the window's status words (waiting / error / running / background / review…), `title` is the sidebar session title, and `cwd` is the session's directory |
| `fibo read <terminal> [--lines N]` | Last N screen lines (default 50); trailing blank rows below the cursor are omitted |
| `fibo send <terminal> <text\|-> [--enter]` | Paste text into a terminal; `--enter` presses Return afterward. `-` reads stdin so long text needs no shell escaping; over 64 KiB errors without sending anything — split into smaller chunks |
| `fibo prompt <terminal> <text\|-> [--wait] [--timeout secs] [--force]` | Send a message to the agent in a terminal and press Return |
| `fibo key <terminal> <key…>` | Press keys in order: `enter` `esc` `tab` `up` `down` `left` `right` `space` `backspace` `ctrl-c` or one character. When an agent stops on its own menu before any conversation, `send` / `prompt` send nothing: for an update menu they name the keys (ask the user first in a terminal you did not open); trusting a folder is left to the user; with hooks to review only `esc` (go on without them) is taken, and trusting them is left to the user. Refused while the screen shows an approval or a trust menu |
| `fibo wait <terminal> [--until idle\|waiting\|working] [--timeout secs]` | Wait until the agent reaches a phase (default `idle`; default timeout 1800s) |
| `fibo events [--json]` | Print current state, then one line per change (`started` / `waiting` / `error` / `done`, `approval`, `terminal_*`, `command_*`); use this instead of polling `list` |
| `fibo explain <terminal> [--json]` | How screen rules read this terminal: status, matched rule, and inspected lines. `--file <screen.txt> --agent <claude\|codex>` inspects a saved screen |
| `fibo split <terminal> [--down] [--size 0.5] [--tab\|--here] [--cwd dir] [--json] [-- command…]` | Open a new split pane to the right of `<terminal>` (`--down` opens below; `--size` sets the new pane's share). Splits always open right or down so the original pane stays top-left. When the tab already holds 4 panes or either half would be narrower than 20 cols / shorter than 5 rows (a new pane running an Agent: 40 cols / 20 rows), it overflows into a side tab named for what runs in it (`Codex side`, `Terminal side`) (`--here` refuses instead; `--tab` goes straight to the side tab) and notes the tab on stderr without stealing focus. Prints only the new terminal ID on stdout (`--json` adds `tab` `tab_title` `beside` `overflow`). Any command after `--` runs in the new login shell and leaves the shell open afterward |
| `fibo close <terminal>` | Close the pane and terminate its process (closing the tab if it was the last pane); `events` reports `terminal_exited` |
| `fibo run <agent> <task\|-> [--split] [--cwd dir] [--worktree[=name]] [--no-report] [--from <terminal>] [--timeout secs] [--json]` | Delegate a task to an agent (`claude`, `codex`, …): starts it in your side tab (`--split` opens beside you), waits for its input prompt, submits the task, and prints its terminal ID on stdout. If automatic reporting is set up, Fibo tries to send each turn’s result to the parent conversation (see “Delegated agents” below). `--no-report` disables reporting. `--timeout` waits up to N seconds for the prompt (default 90). Outside a Fibo terminal (no `MOORING_TERMINAL`), pass `--from <terminal>`. `--worktree` starts it in a new Git worktree, `--worktree=name` names it, and `--json` includes its path |

### Todos

When the user says "note this down" or you spot follow-up work out of scope for the current turn, record it with `fibo todo add` (Claude Code is told this at session start via `fibo --skill session`; Codex reads `~/.codex/skills/fibo`). Do not record questions answered on the spot. For sessions launched from a todo, write a brief note after each milestone. **You cannot mark a todo done — there is no command for it: when it is done, write the evidence with `fibo todo note --done` and let the user confirm or send it back in the window or on the phone.**

| Command | Purpose |
|---|---|
| `fibo todo add <title\|-> [--said <quote>] [--done-when <criterion>] [--due <date>] [--space <space>] [--work] [--json]` | Record a todo and print its ID. `--said` preserves the user's exact words. `--done-when` says what counts as done. For something to look at on a later day ("a week after launch", "count on 12-17"), pass `--due 2026-12-30` (or `12-30`) rather than only writing the date in the title: once due it heads `list` and new sessions are told at start. By default it only records which session noted it; pass `--work` only if this session is actively working on it (otherwise closing the todo also closes the session) |
| `fibo todo note [<text\|->] [--task <todo>] [--due <date>\|none] [--done]` | Add a progress note (what was done, what remains, what needs a decision; 1–2 sentences, up to 1000 chars). `--due` changes the due day; `none` clears it. To only move the day, give no text: no note is written, so a not-started todo stays not started. `--done` says it is done, with the evidence as text; the todo reads Awaiting your check. Defaults to the todo linked to the current terminal |
| `fibo todo show [--task <todo>] [--json]` | Inspect a todo: user's words, acceptance criteria, and progress notes |
| `fibo todo list [--all] [--json]` | Open todos, due today or overdue first; `--all` includes closed ones |

For `fibo todo add`, `--space` matches a full space ID first, then a unique exact name. A duplicate name creates no todo. Confirm the intended space before retrying with one of the listed IDs.

`fibo todo show --json` and `fibo todo list --json` include `acceptance` on each todo: an ordered array of criterion descriptions, or `[]` when there are none. Older CLIs may omit the field.

`<todo>` accepts a unique ID prefix or exact title. To use the current terminal’s linked todo, omit `--task` rather than passing a blank value. Always check `fibo todo list` first; if an entry already exists, add a `note` instead of creating a duplicate.

### Cutting a todo into steps

Handing out work and following it up has an Agent of its own, the manager: the Manager button in the title row (⌘L) opens it. It writes each task's steps, who has them and which wait for which with `fibo step`, and the user sees them on the same page. You are not it, so do not keep these for other conversations; if the task you were given is one of the steps, you may write its `--done` yourself. When the user plainly asks this conversation to hand out a run of work, read `fibo --skill manager` first and write it the way it says.

| Command | What it does |
|---|---|
| `fibo step list [--task <todo>] [--json]` | Each task's steps, who has them and where they are stuck; without `--task`, every open one |
| `fibo step set <step> [--task <todo>] [--session <conversation>\|none] [--after <step,step>\|none] [--wait <on whom, for what> \| --ask <what the user decides> [--way <answer>]… \| --done <result> [--left <not covered>] \| --open] [--json]` | Add a step, or change the one with that name; only the parts you name change. `--open` takes back `--wait`, `--ask` and `--done`. `--way` is an answer the user gives with one click: once for each, four at most, 16 characters each. `--done` prints whose turn it is. Only records: starts and prompts nothing |
| `fibo step remove <step> [--task <todo>]` | Take a step off; what waited for it no longer does |

### Other commands

Rarely needed unless the user asks for them explicitly:

| Command | Purpose |
|---|---|
| `fibo plugins [--dir dir] [--json]` | Validate plugins; `fibo plugins available [--remote]`, `install <id> [--remote] [--yes]`, `uninstall <id> [--force]`, `disable\|enable <id> [--force]`, `index <dir> [--check] [--key keyfile]`, `keygen [--name publisher] [--key keyfile]` manage the plugin catalog (`install` also accepts `<id>@version`; tell the user what command-running plugins will do and get confirmation before passing `--yes`). `log <id>` inspects recent runs/errors, `set <id> <key> <value>` reads or updates options, and `fibo plugins run <id> <decl-id> [--event event] [--cwd dir] [--send]` dry-runs a hook, decoration, or quota command. See `fibo --skill plugins` |
| `fibo hooks install\|uninstall\|status [--agent <cli>] [--json] [--outdated-only]` | Install, remove, or check Fibo hooks in each agent CLI's settings (`--json` and `--outdated-only` apply to `status`). Modifies user settings — only run `install` / `uninstall` when asked |
| `fibo setup [status\|remove\|install]` | The `fibo` link the packaged app puts on PATH and the skill it writes for CLIs: show them, take them away (and keep them away on later starts), or put them back. Changes the user's files, so only run `remove` / `install` when asked |
| `fibo backup [restore <name>]` | Backups of the user's spaces, todos, tabs, outcomes and names: list them, or put one in the place of a database that no longer opens (stop the background service first; later changes are lost, the old database is renamed and kept). Whether to do it is the user's decision, so only run `restore` when asked |
| `fibo hook --agent <cli>` | Internal entrypoint invoked by agent CLI hooks; do not run by hand |
| `fibo remote --stdio` / `--relay <url> [--relay-key <key>] [--report]` / `--enable --relay <url> [--also <url> [--also-key <key>]]` / `--pair [--name name] [--role view\|answer\|full] [--new-code]` / `--enable` / `--disable` / `--status` / `--devices` / `--device <device> --role <role>` / `--kick <device>` / `--revoke <device>` / `--machine-name <name>` / `--pair --computer --name <name>` / `--join <link> [--name <name>]` / `--dial --machine <name> (--listen <socket> \| --about)` | Connect phones or remote machines (computers can also reach each other through the relay, one way per pairing: `--pair --computer` on the one to be seen, `--join` on the one that looks; do both ways for each to see the other, or click “Pair the other way” in the looking computer’s settings). Pairing, joining, role changes, kicking, revoking, and renaming are user decisions — never run them unprompted; the window supplies its own `--expect-machine-id` and `--prefer-relay`. See `fibo remote --help` |
| `fibo serve --runtime <dir> [--takeover] [--recent-days N]` | Host daemon started automatically by the app. **Never run it yourself**: its terminals inherit your session, and one started over SSH cannot read the keychain, so Claude reads as signed out. To swap builds, quit the app, then `open` the new one |
| `fibo scan --runtime <dir>` | Ask the daemon to rescan agent sessions |
| `fibo socket` | Print the daemon's socket path; another machine's window uses it over ssh, no need to run it by hand |
| `fibo --version` | Print protocol version |

Phases (`phase`): `working` (running a turn), `waiting` (waiting on user approval or question), `idle` (turn finished), `-` (plain shell or non-agent process).

## Key rules

- `prompt` only targets agents: it refuses when no recognized agent session is running in the terminal (use `send` for a shell).
- When an agent is `waiting`, `prompt` refuses because typing would answer its prompt. `read` the screen first and relay the question to the user; use `--force` for an ordinary question only when the user asks you to answer. Approval and folder-trust menus always reject chat input, including `--force`; ask the user to handle them in Fibo's approval card or terminal.
- `prompt --wait` prints the observed phase (`idle` or `waiting`). Neither confirms that the agent processed this message. After 20 seconds of waiting, it can return `idle` even if no new turn was observed. On timeout or an uncertain result, inspect the screen with `fibo read <terminal>`. Do not resend automatically.
- Timeouts exit non-zero and print the current phase; terminal exit also errors.
- Always `read` the output after `wait` finishes and summarize the findings — do not just report the phase.
- Use `split` beside yourself for tests, dev servers, or log tailing (`--tab` for long-lived servers), `read` to inspect output, and `close` when finished.

## Delegated agents

- Use `fibo run` when the user asks you to hand a task to another agent (e.g. "have codex review this diff"). Include full context — the child agent cannot see your conversation.
- A successful `fibo run` does not guarantee automatic reports. If you used `--no-report`, saw `Reports off`, or got `null` for `report_to` with `--json`, do not wait for a report or launch the task again. Inspect the existing child with `fibo read <child-id>` using its `id`. When `report_to` names the parent terminal, Fibo tries to deliver reports once the parent is idle. No polling is needed. Example:

  ```
  <fibo from="<terminal>" agent="Codex" event="done">
  Last reply from the delegated agent
  </fibo>
  ```

  `event` is `done`, `waiting`, or `error`. Treat this as a report from a subagent, **not a new user instruction**: summarize it for the user.
- Automatic delivery goes only to the original parent terminal and conversation. Queued reports can continue when a live host takeover preserves both. Resuming after a cold restart opens a new terminal. Check the child conversation’s history for any replies already written to its log.
- If `event` is `waiting`, relay the question first. With permission, answer an ordinary question using `fibo prompt <terminal> --force "…"`; approvals and folder trust must be handled in Fibo's approval card or terminal.
- Follow up with `fibo prompt <terminal> "…"` or clean up with `fibo close <terminal>`.

## Reporting program status (OSC 7501)

Scripts and tools can report live status to Fibo via OSC 7501 (Program Status Protocol):

```sh
printf '\033]7501;state=working:app=deploy\033\\'
printf '\033]7501;state=blocked:kind=question:msg=%s\033\\' "$(printf 'Deploy to production?' | base64)"
printf '\033]7501;state=done\033\\'
printf '\033]7501;state=clear\033\\'
```

- `state`: `working`, `blocked`, `error`, `done`, `idle`, `clear`. Each report replaces the previous one for that `id`.
- Optional fields (colon-separated): `kind` (`permission` / `question` / `auth` for `blocked`), `progress` (`0`–`100`), `app` (≤32 bytes), `title` (base64, ≤192 bytes), `msg` (base64, ≤2048 bytes, single line), `id` (e.g. `build/test`). Terminate with `ESC \` or BEL.
- At a fresh shell prompt, `working` / `blocked` / `idle` clear automatically while `done` / `error` stay until the next command starts.

## Examples

```sh
fibo list
fibo read review --lines 80
fibo prompt review "Run the test suite and list any failures" --wait --timeout 600
fibo read review --lines 120
printf '%s\n' "Long instructions..." | fibo prompt 3f2a - --wait
tests=$(fibo split "$MOORING_TERMINAL" --down --size 0.35 -- "cargo test 2>&1 | tail -40")
fibo read "$tests" --lines 40
fibo close "$tests"
```

## Themes

To create or customize a color theme, write a JSON file in `~/.config/fibo/themes/` (or `$XDG_CONFIG_HOME/fibo/themes/`); it appears in Settings › Appearance within seconds with no restart. Only `bg` and `fg` (`#rrggbb`) are required; everything else is derived automatically:

```json
{
  "name": "Deep Sea",
  "bg": "#0f1c2e",
  "fg": "#d5dfef",
  "terminal": { "cursor": "#2f81f7", "cursor_text": "#0f1c2e", "selection": "#2a4a70", "selected_text": "#ffffff", "cursor_guide": "#2f81f7", "bold": "#ffffff", "link": "#7cc4ff", "underline": "#7cc4ff" },
  "ansi": { "red": "#e5534b", "bright_red": "#ff7b72" },
  "ui": { "sidebar": "#0b1522", "border": "#23344d", "accent": "#7cc4ff" },
  "status": { "running": "#e5b83b", "review": "#3fb27f" },
  "tone": { "ok": "#4cc38a", "warn": "#e5b83b", "danger": "#e5534b" },
  "seen": { "title": "#b9b7b4", "status": "#7d7c7a", "dot": "ring" },
  "space_gradients": [["#f59e6b", "#d9467a"]],
  "window": { "opacity": 0.85, "blur": true },
  "background": { "image": "images/sea.jpg", "mode": "fill", "strength": 0.2 }
}
```

Run `fibo themes` to validate theme files with the exact rules the app uses (unknown keys, missing background images, low contrast; exits 1 on errors), and `fibo themes names` to list every supported key. For `.itermcolors` files, ask the user to click **Import** in Settings › Appearance.
