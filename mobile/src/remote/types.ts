// Remote protocol and paired computers: `crates/fibo-remote/src/{protocol,cards}.rs`
// and `crates/fibo-core/types/src/{asks,cards,diff,subagent}.rs`.
import type { Link } from './link';
import type { Outcome } from './outcome';
import type { Space } from '../ui/spaces';

export type Phase = 'working' | 'waiting' | 'idle' | 'shell';

export type WaitKind = 'browser' | 'form' | 'free_input' | 'choices' | 'queued_question' | 'question' | 'menu' | 'plan' | 'plan_manual';

/** A terminal as `list` gives it. */
export type AgentControls = {
  steer: boolean;
  send_now: boolean;
  effort: boolean;
  suggestion?: boolean;
  busy_input?: 'queue' | 'steer' | null;
  /** Whether `toolcalls` can read its calls back; absent from hosts before 12-24. */
  tools?: boolean;
};

export type WorkflowStep = {
  key: string;
  phase: string;
  agent: Subagent;
};

export type Workflow = {
  run?: string;
  phase: string;
  phases: string[];
  steps: WorkflowStep[];
  detailed: boolean;
  journal: boolean;
  total: number;
};

/** A subagent a session started, carried on a card from hosts since 11-18. */
export type Subagent = {
  id?: string;
  name: string;
  started: number;
  ended?: number | null;
  foreground?: boolean;
  stopped?: boolean;
  workflow?: Workflow | null;
};

export type Card = {
  agent_name?: string;
  controls?: AgentControls | null;
  id: string;
  space: string;
  tab: string;
  cwd: string;
  phase: Phase;
  agent?: string | null;
  session?: string | null;
  title?: string | null;
  approval?: string | null;
  /** Execution of this conversation, replaced on each process start or rebind. */
  run?: string;
  /** Issued for a specific live prompt and CLI execution. */
  wait_instance?: string;
  waiting?: string | null;
  wait_kind?: WaitKind | null;
  /** The desktop's state (`Status::key`) and its word; absent from hosts before 11-03. */
  status?: string | null;
  status_label?: string | null;
  /** Waiting on you or failed, counted as the desktop counts 要你处理. */
  needs_you?: boolean;
  /** It asks to be trusted with this folder before anything else; `status` says it waits. */
  trust?: { question: string; folder: string } | null;
  /** It asks whether to update itself before anything else (Codex); answer with `update`. */
  update?: { question: string } | null;
  /** It asks to have changed hooks reviewed first (Codex); `hooks` with false goes on without. */
  hooks?: { question: string } | null;
  /** The board column its host put it in (needs, running, review, done, stale); absent
   *  for shells and conversations off the board. */
  column?: string | null;
  /** An Agent runs but no conversation is tied to it, in the user's words. */
  note?: string | null;
  /** Why, and what to do about it; absent from hosts before 12-24. */
  note_why?: string | null;
  /** The conversation's current turn, for `outcome`. */
  turn?: string | null;
  /** open, done, deferred or abandoned. */
  outcome?: string | null;
  outcome_seen?: Outcome;
  /** The host's version of that particular decision, echoed back on `outcome`. */
  outcome_version?: string | null;
  reminder_due?: boolean;
  /** When the conversation last changed, Unix seconds. */
  updated?: number | null;
  /** The branch checked out in its directory. */
  branch?: string | null;
  /** When the turn began, Unix seconds, while its state is running. */
  running_since?: number | null;
  /** While running, what its log says it does now: 「运行 cargo test」; on a failed turn, what it
   *  stopped on: 「额度用完 · 今天 22:20 恢复」; stopped or in the background, what it left
   *  running or what will wake it. Both absent from hosts before 12-24. */
  doing?: string | null;
  /** The whole error a failed turn ended on, only while its state is an error. */
  error?: string | null;
  workflows?: string[];
  /** The model that last answered, and its permission mode in words to show. */
  model?: string | null;
  permission?: string | null;
  permission_full?: boolean | null;
  /** The subagents this conversation started; absent from hosts before 11-18. */
  subagents?: Subagent[];
  /** How many run, stopped and ended, in the computer's words; absent from hosts before 12-24. */
  subagents_line?: string | null;
  /** 额度恢复后接着做, when there is something to tick or say; absent from hosts before 12-23. */
  continue_after?: ContinueAfter | null;
  /** The space whose 先不管 covers this terminal, when it is not `space`. */
  home?: string | null;
  /** Absent from hosts before 12-24. */
  launch?: Launch | null;
  /** The Agents it can be handed to (交给另一个 Agent 接着做), as `agent` spells them; absent
   *  when it is not offered, and from hosts before 12-24. */
  pass_on?: string[];
  /** What the Agent wrote under each numbered option of `waiting`, in order, '' for none;
   *  absent from hosts before 12-24. */
  choice_notes?: string[];
  /** Beside its options, the question takes your own words (`keys` with `answer`). */
  own_answer?: boolean;
};

/** Why a conversation has no running terminal: it ended, its CLI runs it in the background, or
 *  it runs in another terminal program on the computer. */
export type OtherKind = 'ended' | 'background' | 'external';

/** A conversation the computer lists without a running terminal (`List.others`); its words are
 *  the computer's. */
export type Other = {
  session: string;
  kind: OtherKind;
  title: string;
  agent: string;
  agent_name?: string;
  space: string;
  cwd: string;
  phase: Phase;
  status: string;
  status_label: string;
  needs_you?: boolean;
  reminder_due?: boolean;
  /** What it asks, what it does, or how it ended and what it stopped on. */
  detail?: string;
  updated: number;
  /** `open` with `resume` picks this very conversation up. */
  resumable?: boolean;
  turn?: string | null;
  outcome?: string | null;
  outcome_seen?: Outcome;
  outcome_version?: string | null;
};

/** The Agent a terminal was opened to start, while the computer knows no conversation there. */
export type Launch = {
  state: 'starting' | 'late' | 'failed' | 'exited';
  agent: string;
  agent_name: string;
  label: string;
  line: string;
  /** What it was asked to do. */
  prompt?: string | null;
  /** The conversation it was to pick back up. */
  session?: string | null;
};

/** What `send` answers: `draft`, the words that held the message back, only when it was. */
export type SendReply = {
  draft?: string;
  draft_instance?: string;
};

/** The computer decides whether it may be ticked and says every word of it. */
export type ContinueAfter = {
  /** null: nothing to tick any more. */
  ticked: boolean | null;
  line: string | null;
};

/** What `passon` answers: who can take the conversation, and all they would be told. */
export type Handover = { agents: HandoverAgent[]; text: string };

export type HandoverAgent = { id: string; name: string };

/** What `search` answers, newest first; `next` asks for older ones as `before`. */
export type Found = { matches: Match[]; next?: string | null };

/** A saved message holding the words, and the conversation it was said in. */
export type Match = {
  session: string;
  title: string;
  /** Still running in it when asked; absent once it does not. */
  terminal?: string | null;
  space: string;
  cwd: string;
  agent: string;
  agent_name: string;
  at: number;
  role: 'user' | 'agent';
  text: string;
  /** Ranges in the displayed text, in UTF-16 units as for String.slice. */
  highlights?: [number, number][];
};

/** What `agents` answers: every Agent the computer knows, and what starting it takes. */
export type AgentChoices = {
  agents: AgentChoice[];
  /** The id its own new tasks start with. */
  default: string;
};

export type AgentChoice = {
  id: string;
  name: string;
  /** null: the computer could not tell. */
  installed: boolean | null;
  message: boolean;
  images: boolean;
  last: boolean;
  last_message: boolean;
  /** What `open` can start it with (`openmodel`), in the CLI's order; none when the computer cannot tell. */
  models?: ModelChoice[];
  /** What it starts with when none is picked: a `key` in `models`, or as its settings write another. */
  default_model?: string | null;
};

export type ModelChoice = {
  key: string;
  label: string;
  detail: string;
  /** What `open` takes as `effort` with it. */
  efforts: string[];
  /** The CLI keeps it behind 「More models」. */
  older: boolean;
};

/** A todo you have not closed. Hosts before 11-08 send the first four fields only, and only
 *  todos nobody started. */
export type Todo = {
  agent_name?: string;
  id: string;
  space: string;
  title: string;
  agent: string;
  /** `TaskState::key` on the computer: not_started, working, settled, proven, deferred. */
  state?: string | null;
  /** Its words for that state, shown as they are. */
  state_label?: string | null;
  outcome_seen?: Outcome;
  /** The host's version of that particular decision, echoed back on `todooutcome`. */
  outcome_version?: string | null;
  /** What you wrote when you noted it. */
  said?: string;
  acceptance?: string[];
  /** Progress written back, oldest first. */
  notes?: { at: number; text: string }[];
  created?: number | null;
  /** The open terminal of a conversation working on it, one that needs you first. */
  terminal?: string | null;
  /** With none, one that runs in the background: opened by its own id. */
  session?: string | null;
  /** The day to look at it again and how the computer says it; absent from hosts before 12-24,
   *  as is everything below. Whether that day has passed or is today goes by its calendar. */
  due?: string | null;
  due_label?: string | null;
  overdue?: boolean;
  due_today?: boolean;
  /** How many of its conversations need you, and that count in the computer's words. */
  waiting?: number | null;
  waiting_label?: string | null;
};

/** A space entry as `list` / `cards` sends it over the wire. */
export type ListedSpace = {
  id: string;
  name?: string | null;
  cwd?: string | null;
  /** Conversations waiting for you in it, only on a space put aside; hosts since 12-24. */
  waiting?: number | null;
};

export type ListPayload = {
  spaces?: ListedSpace[];
  quiet?: ListedSpace[] | null;
  todos?: Todo[];
  others?: Other[];
  others_more?: number;
  /** What the computer's own warning strips say; [] once over, absent from hosts before 12-24. */
  warnings?: string[] | null;
  machine?: { id?: string; name?: string; agent_names?: Record<string, string> };
};

export type ListReply = ListPayload & {
  terminals: Card[];
};

export type QuotaLevel = 'low' | 'mid' | 'high';

export type QuotaWindow = {
  minutes: number;
  level?: QuotaLevel | string;
  used: number;
  resets_at: number;
};

export type AgentQuota = {
  agent: string;
  agent_name?: string;
  plan?: string;
  at: number;
  fresh_until?: number | null;
  windows: QuotaWindow[];
};

export type QuotaReport = {
  agents: AgentQuota[];
};

export type HelloReply = {
  version: number;
  role?: 'view' | 'answer' | 'full';
  ops?: string[];
  requests?: boolean;
  machine?: { id?: string; name?: string; agent_names?: Record<string, string> };
  os?: string | null;
  app_version?: string | null;
  relays?: string[];
  relay_migration?: string | null;
};

export type Machine = {
  agentNames?: Record<string, string>;
  id: string;
  link: Link;
  name: string;
  status: 'connecting' | 'syncing' | 'online' | 'offline' | 'refused';
  /** Why it is offline or refused, as people read it. */
  error?: string;
  role?: 'view' | 'answer' | 'full';
  ops: string[];
  cards: Card[];
  /** Terminals just opened, until a snapshot requested after their receipts arrives. */
  opening?: string[];
  /** Conversations with no running terminal; none from hosts before 12-24. */
  others?: Other[];
  /** How many more ended ones the computer has. */
  othersMore?: number;
  /** Space id to name. */
  spaces: Record<string, string>;
  /** A space's directory to its name. */
  spaceDirs?: Record<string, string>;
  /** The spaces in the computer's order, the ones put aside left out: where a new task can go. */
  spaceList?: Space[];
  /** Spaces put aside on the computer (先不管): their conversations do not come here. */
  quietSpaces?: Space[];
  todos?: Todo[];
  /** What is broken on the computer, in its words: the states here may be old. */
  warnings?: string[];
  /** `macos` or `linux`; from hosts that speak the 11-04 contract (v2-plan.md). */
  os?: string;
  /** The host's app version, when it says. */
  appVersion?: string;
  /** Seconds since the epoch when it was last online. */
  seen?: number;
};

/** What a computer last listed, kept on this phone: at a cold start with the computer away
 *  its rows show as 「断开前：…」 instead of an empty home screen. */
export type SavedCards = Pick<Machine, 'cards' | 'others' | 'spaces' | 'spaceDirs' | 'seen'> & {
  device: string;
  snapshotAt?: number;
};

export type CardShelf = {
  read: (id: string) => SavedCards | null;
  write: (id: string, saved: SavedCards) => void;
  drop: (id: string) => void;
};
