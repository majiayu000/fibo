// Cross-language RPC op & core DTO contract guard: checks `crates/fibo-remote/vectors/ops_v1.json`
// against TypeScript definitions (`src/remote/types.ts`, `src/store/quota.ts`), runtime parsers,
// and every op name invoked across `mobile/src/`.
import { describe, expect, test } from 'bun:test';
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import ts from 'typescript';
import { patch } from '../src/remote/cards';
import { type HistoryMessage, type HistoryPage, pageLines } from '../src/remote/chatHistory';
import type { Remote } from '../src/remote/client';
import { readSnapshot } from '../src/remote/snapshot';
import type {
  AgentChoices,
  AgentControls,
  AgentQuota,
  Card,
  Found,
  Handover,
  HelloReply,
  ListReply,
  Machine,
  Phase,
  QuotaReport,
  QuotaWindow,
  SendReply,
  Subagent,
  Todo,
  WaitKind,
  Workflow,
  WorkflowStep,
} from '../src/remote/types';
import { pickAgent } from '../src/ui/agentPick';
import { arrange, shelve } from '../src/ui/inbox';
import { offersComplete } from '../src/ui/status';
import { shelveTodos } from '../src/ui/todos';

type OpsVector = {
  protocol_version: number;
  ops: string[];
  capabilities: string[];
  rpc_ops: string[];
  wait_kinds: WaitKind[];
  phases: Phase[];
  fields: Record<string, string[]>;
  samples: {
    card: Card;
    card_minimal: Card;
    todo: Todo;
    quota_report: QuotaReport;
    list_reply: ListReply;
    hello_reply: HelloReply;
    agent_choices: AgentChoices;
    chat: HistoryPage<HistoryMessage>;
    handover: Handover;
    found: Found;
    send_held: SendReply;
  };
};

const vector: OpsVector = JSON.parse(
  readFileSync(join(import.meta.dir, '../../crates/fibo-remote/vectors/ops_v1.json'), 'utf8'),
);

const SRC_ROOT = join(import.meta.dir, '../src');

function walkTsFiles(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const full = join(dir, name);
    if (statSync(full).isDirectory()) return walkTsFiles(full);
    return /\.tsx?$/.test(name) ? [full] : [];
  });
}

function readSource(file: string): ts.SourceFile {
  return ts.createSourceFile(
    file,
    readFileSync(file, 'utf8'),
    ts.ScriptTarget.Latest,
    true,
    file.endsWith('x') ? ts.ScriptKind.TSX : ts.ScriptKind.TS,
  );
}

/** Collects declared top-level property names of a type alias, resolving intersections in the same file. */
function typeFields(file: ts.SourceFile, typeName: string): string[] {
  const aliases = new Map<string, ts.TypeNode>();
  for (const stmt of file.statements) {
    if (ts.isTypeAliasDeclaration(stmt)) {
      aliases.set(stmt.name.text, stmt.type);
    }
  }
  const collect = (node: ts.TypeNode | undefined, out: Set<string>) => {
    if (!node) return;
    if (ts.isTypeLiteralNode(node)) {
      for (const member of node.members) {
        if (ts.isPropertySignature(member) && member.name) {
          if (ts.isIdentifier(member.name) || ts.isStringLiteral(member.name)) {
            out.add(member.name.text);
          }
        }
      }
    } else if (ts.isIntersectionTypeNode(node)) {
      for (const part of node.types) collect(part, out);
    } else if (ts.isTypeReferenceNode(node) && ts.isIdentifier(node.typeName)) {
      collect(aliases.get(node.typeName.text), out);
    }
  };
  const out = new Set<string>();
  collect(aliases.get(typeName), out);
  return [...out].sort();
}

/** Collects string-literal union members of a type alias (e.g. `WaitKind`, `Phase`). */
function stringUnionMembers(file: ts.SourceFile, typeName: string): string[] {
  for (const stmt of file.statements) {
    if (ts.isTypeAliasDeclaration(stmt) && stmt.name.text === typeName && ts.isUnionTypeNode(stmt.type)) {
      return stmt.type.types
        .map((member) =>
          ts.isLiteralTypeNode(member) && ts.isStringLiteral(member.literal) ? member.literal.text : '',
        )
        .filter(Boolean);
    }
  }
  return [];
}

function stringLiteralText(node: ts.Expression | undefined): string | null {
  if (!node) return null;
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) return node.text;
  return null;
}

describe('ops_v1.json cross-language contract', () => {
  test('declares 42+ callable RPC ops disjoint from capability flags', () => {
    const opsSet = new Set(vector.ops);
    const capSet = new Set(vector.capabilities);
    const rpcSet = new Set(vector.rpc_ops);

    expect(vector.protocol_version).toBe(2);
    expect(vector.rpc_ops.length).toBeGreaterThanOrEqual(42);
    expect(opsSet.size).toBe(vector.ops.length);
    for (const cap of capSet) {
      expect(opsSet.has(cap)).toBe(true);
      expect(rpcSet.has(cap)).toBe(false);
    }
    expect(new Set([...capSet, ...rpcSet])).toEqual(opsSet);
  });

  test('TS DTO field definitions match Rust serialized wire fields 100%', () => {
    const typesFile = readSource(join(SRC_ROOT, 'remote/types.ts'));
    const chatFile = readSource(join(SRC_ROOT, 'remote/chatHistory.ts'));
    const changesFile = readSource(join(SRC_ROOT, 'remote/changes.ts'));
    const quotaFile = readSource(join(SRC_ROOT, 'store/quota.ts'));

    const checkedPairs: [string, ts.SourceFile, string][] = [
      ['Card', typesFile, 'Card'],
      ['AgentControls', typesFile, 'AgentControls'],
      ['Subagent', typesFile, 'Subagent'],
      ['Workflow', typesFile, 'Workflow'],
      ['WorkflowStep', typesFile, 'WorkflowStep'],
      ['Todo', typesFile, 'Todo'],
      ['ListReply', typesFile, 'ListReply'],
      ['Space', typesFile, 'ListedSpace'],
      ['HelloReply', typesFile, 'HelloReply'],
      ['Other', typesFile, 'Other'],
      ['Launch', typesFile, 'Launch'],
      ['ContinueAfter', typesFile, 'ContinueAfter'],
      ['Chat', chatFile, 'HistoryPage'],
      ['Stop', chatFile, 'Stop'],
      ['Tools', chatFile, 'Tools'],
      ['AgentChoices', typesFile, 'AgentChoices'],
      ['AgentChoice', typesFile, 'AgentChoice'],
      ['ModelChoice', typesFile, 'ModelChoice'],
      ['Handover', typesFile, 'Handover'],
      ['HandoverAgent', typesFile, 'HandoverAgent'],
      ['Found', typesFile, 'Found'],
      ['Match', typesFile, 'Match'],
      ['SendReply', typesFile, 'SendReply'],
      ['QuotaReport', typesFile, 'QuotaReport'],
      ['AgentQuota', typesFile, 'AgentQuota'],
      ['QuotaWindow', typesFile, 'QuotaWindow'],
      ['Diff', changesFile, 'Diff'],
      ['DiffFile', changesFile, 'DiffFile'],
      ['FileRead', changesFile, 'FileRead'],
      ['AgentQuota', quotaFile, 'QuotaReading'],
      ['QuotaWindow', quotaFile, 'QuotaWindow'],
    ];

    for (const [contractName, file, tsName] of checkedPairs) {
      const expected = [...vector.fields[contractName]].sort();
      const actual = typeFields(file, tsName);
      expect(actual, `${tsName} vs ops_v1.json fields.${contractName}`).toEqual(expected);
    }

    expect(stringUnionMembers(typesFile, 'WaitKind').sort()).toEqual([...vector.wait_kinds].sort());
    expect(stringUnionMembers(typesFile, 'Phase').sort()).toEqual([...vector.phases].sort());
  });

  test('runtime parsers accept every Rust sample in ops_v1.json', async () => {
    // Compile-time + runtime checks for all core DTO samples.
    const card: Card = vector.samples.card;
    const minimal: Card = vector.samples.card_minimal;
    const controls: AgentControls | null | undefined = card.controls;
    const subagent: Subagent | undefined = card.subagents?.[0];
    const workflow: Workflow | null | undefined = subagent?.workflow;
    const step: WorkflowStep | undefined = workflow?.steps[0];
    const todo: Todo = vector.samples.todo;
    const quota: QuotaReport = vector.samples.quota_report;
    const agentQuota: AgentQuota = quota.agents[0];
    const windowQuota: QuotaWindow = agentQuota.windows[0];
    const listReply: ListReply = vector.samples.list_reply;
    const hello: HelloReply = vector.samples.hello_reply;

    expect(card.outcome_version).toBe('ver-42');
    expect(card.wait_kind).toBe('choices');
    expect(controls?.busy_input).toBe('steer');
    expect(step?.agent.name).toBe('tests');
    expect(todo.outcome_version).toBe('todo-ver-1');
    expect(windowQuota.used).toBe(42);
    expect(hello.version).toBe(2);
    expect(card.continue_after).toEqual({ ticked: true, line: '约 15:01 接着做' });
    expect(card.pass_on).toEqual(['codex']);
    expect(vector.samples.handover.agents[0].id).toBe('codex');
    expect(vector.samples.found.matches[0].role).toBe('agent');
    expect(card.choice_notes).toEqual(['Straight into main', '']);
    expect(vector.samples.send_held.draft).toBe('half a sentence');
    expect(vector.samples.send_held.draft_instance).toBe('draft-17');
    expect(pickAgent(vector.samples.agent_choices)?.id).toBe('codex');
    expect(controls?.tools).toBe(true);
    expect(pageLines(vector.samples.chat).map((l) => l.role)).toEqual(['agent', 'stop']);

    // Feed `list_reply` directly into `readSnapshot` (the real list parser).
    const fakeRemote = {
      request: async <T>(op: string): Promise<T> => {
        expect(op).toBe('list');
        return listReply as unknown as T;
      },
    } as unknown as Remote;
    const snap = await readSnapshot(fakeRemote, ['list'], 'fallback');
    expect(snap).not.toBeNull();
    expect(snap!.fields.name).toBe('Studio Mac');
    expect(snap!.fields.cards).toHaveLength(1);
    expect(snap!.fields.spaces).toEqual({ 'sp-1': 'fibo' });
    expect(snap!.fields.quietSpaces).toEqual([{ id: 'sp-2', name: 'archive', cwd: '/Users/dev/archive', waiting: 2 }]);
    expect(snap!.fields.warnings).toEqual(['工作区保存失败：disk full']);
    expect(snap!.fields.todos).toHaveLength(1);
    expect(snap!.fields.agentNames).toEqual({ claude: 'Claude Code', codex: 'Codex' });

    // Feed both full and legacy-minimal cards into `patch`, `arrange`, `shelve`, and `shelveTodos`.
    const patched = patch([minimal], { rev: 2, order: [card.id, minimal.id], changed: [card] });
    expect(patched?.map((c) => c.id)).toEqual([card.id, minimal.id]);

    const machine: Machine = {
      id: listReply.machine?.id ?? 'mach-1',
      name: snap!.fields.name ?? 'Studio Mac',
      status: 'online',
      ops: hello.ops ?? [],
      cards: patched ?? [],
      spaces: snap!.fields.spaces ?? {},
      spaceDirs: snap!.fields.spaceDirs,
      spaceList: snap!.fields.spaceList,
      quietSpaces: snap!.fields.quietSpaces,
      todos: snap!.fields.todos,
      others: snap!.fields.others,
      agentNames: snap!.fields.agentNames,
      link: {
        machine: 'mach-1',
        name: 'Studio Mac',
        device: 'phone',
        relay: 'https://relay.example.com',
        code: new Uint8Array(32),
        key: new Uint8Array(32),
      },
    };
    const inbox = shelve(arrange([machine], []), null);
    expect(inbox.pinned.map((i) => i.c.id)).toEqual([card.id]);
    expect(inbox.ahead.map((i) => i.c.session)).toContain('sess-9');

    const todos = shelveTodos([machine], null);
    expect(todos.total).toBe(1);
    expect(todos.groups[0]?.items[0]?.todo.id).toBe(todo.id);
  });

  test('done is offered in the states the computer offers it in', () => {
    const core = readFileSync(join(import.meta.dir, '../../crates/fibo-core/src/status.rs'), 'utf8');
    const never = /fn offers_complete[^{]*\{\s*!matches!\(self, ([^)]*)\)/.exec(core)?.[1].match(/\w+(?= *\||$)/g);
    const states = [...core.matchAll(/Self::(\w+) => "([a-z]+)",/g)].map(([, name, key]) => ({ name, key }));
    expect(never).toHaveLength(3);
    expect(states.length).toBeGreaterThanOrEqual(10);
    for (const { name, key } of states) expect([key, offersComplete({ status: key })]).toEqual([key, !never!.includes(name)]);
  });

  test('every RPC op and capability literal used across mobile/src/ exists in ops_v1.json', () => {
    const validOps = new Set(vector.ops);
    const validRpcOps = new Set(vector.rpc_ops);

    type Hit = { file: string; line: number; kind: 'rpc' | 'capability'; op: string };
    const hits: Hit[] = [];

    for (const file of walkTsFiles(SRC_ROOT)) {
      const sf = readSource(file);
      const rel = relative(SRC_ROOT, file);
      const at = (node: ts.Node) => sf.getLineAndCharacterOfPosition(node.getStart()).line + 1;

      const visit = (node: ts.Node) => {
        if (ts.isCallExpression(node)) {
          const callee = node.expression;
          // 1) remote.request('op', ...) / remote.stream('op', ...)
          if (ts.isPropertyAccessExpression(callee)) {
            const method = callee.name.text;
            if (method === 'request' || method === 'stream') {
              const op = stringLiteralText(node.arguments[0]);
              if (op) hits.push({ file: rel, line: at(node.arguments[0]), kind: 'rpc', op });
            } else if (method === 'includes') {
              const target = callee.expression;
              const isOpsArray =
                (ts.isIdentifier(target) && target.text === 'ops') ||
                (ts.isPropertyAccessExpression(target) && target.name.text === 'ops');
              if (isOpsArray) {
                const op = stringLiteralText(node.arguments[0]);
                if (op) hits.push({ file: rel, line: at(node.arguments[0]), kind: 'capability', op });
              }
            }
          }
          // 2) write(machine, 'op', ...) / writeAgentControl(machine, 'op', ...) / supports(m, 'op')
          if (ts.isIdentifier(callee)) {
            if (callee.text === 'write' || callee.text === 'writeAgentControl') {
              const op = stringLiteralText(node.arguments[1]);
              if (op) hits.push({ file: rel, line: at(node.arguments[1]), kind: 'rpc', op });
            } else if (callee.text === 'supports') {
              const op = stringLiteralText(node.arguments[1]);
              if (op) hits.push({ file: rel, line: at(node.arguments[1]), kind: 'capability', op });
            }
          }
        } else if (ts.isPropertyAssignment(node)) {
          // 3) { capability: 'op' }
          if (ts.isIdentifier(node.name) && node.name.text === 'capability') {
            const op = stringLiteralText(node.initializer);
            if (op) hits.push({ file: rel, line: at(node.initializer), kind: 'capability', op });
          }
        }
        ts.forEachChild(node, visit);
      };
      visit(sf);
    }

    const rpcCalled = new Set(hits.filter((h) => h.kind === 'rpc').map((h) => h.op));
    expect(rpcCalled.size).toBeGreaterThanOrEqual(25);

    const invalid = hits.filter((h) =>
      h.kind === 'rpc' ? !validRpcOps.has(h.op) : !validOps.has(h.op),
    );
    expect(
      invalid.map((h) => `${h.file}:${h.line} unknown ${h.kind} op "${h.op}"`),
    ).toEqual([]);
  });
});
