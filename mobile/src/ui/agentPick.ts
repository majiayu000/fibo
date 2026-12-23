// Which Agent a new task starts with, out of what its computer says it can start.
import { tr } from '../i18n';
import type { AgentChoice, AgentChoices, ModelChoice } from '../remote/types';
import { modelName } from './parse';

const own = (id: string, name: string): AgentChoice => ({ id, name, installed: null, message: true, images: true, last: true, last_message: true });

/** What a phone always offered: for a computer that cannot say what it has. */
export const LEGACY: AgentChoices = { default: 'claude', agents: [own('claude', 'Claude Code'), own('codex', 'Codex')] };

/** Why this one cannot be picked, or null. */
export function cannotStart(a: AgentChoice): string | null {
  if (a.installed === false) return tr('这台电脑没装');
  return a.message ? null : tr('它启动时收不了第一句话，请在电脑上开');
}

/** The one picked, when this computer can start it; else the computer's default, else the first it can. */
export function pickAgent(choices: AgentChoices, wanted?: string): AgentChoice | undefined {
  const can = choices.agents.filter((a) => !cannotStart(a));
  return can.find((a) => a.id === wanted) ?? can.find((a) => a.id === choices.default) ?? can[0];
}

/** The model picked, when this Agent on this computer has it: one picked for another is no pick here. */
export const pickModel = (agent: AgentChoice | undefined, wanted?: string): ModelChoice | undefined =>
  wanted === undefined ? undefined : agent?.models?.find((m) => m.key === wanted);

/** The model it will start on, when it is one the computer lists. */
export const startsOn = (agent: AgentChoice | undefined, wanted?: string): ModelChoice | undefined =>
  pickModel(agent, wanted) ?? pickModel(agent, agent?.default_model ?? undefined);

/** The level picked, when the model it will start on has it. */
export const pickedEffort = (agent: AgentChoice | undefined, model?: string, effort?: string): string | undefined =>
  startsOn(agent, model)?.efforts.find((e) => e === effort);

/** What to call the model it will start on; null when the computer does not say. */
export const modelLabel = (agent: AgentChoice | undefined, wanted?: string): string | null =>
  startsOn(agent, wanted)?.label ?? (agent?.models?.length && agent.default_model ? modelName(agent.default_model) : null);

/** A row to pick. No `key`: whatever the computer's settings say, which is what its default is. */
export type ModelRow = { key?: string; label: string; detail: string; byDefault: boolean; on: boolean };

/**
 * The rows of the model sheet, and how many earlier models are held back. The computer's default
 * is marked on its own row; only one the list has not gets a row for itself, named by the page.
 */
export function modelRows(agent: AgentChoice, wanted: string | undefined, older: boolean): { rows: ModelRow[]; hidden: number } {
  const models = agent.models ?? [];
  const usual = pickModel(agent, agent.default_model ?? undefined);
  const now = startsOn(agent, wanted);
  const shown = models.filter((m) => older || !m.older || m === usual || m === now);
  const rows = shown.map((m) => ({ key: m === usual ? undefined : m.key, label: m.label, detail: m.detail, byDefault: m === usual, on: m === now }));
  if (!usual) rows.unshift({ key: undefined, label: '', detail: modelLabel(agent) ?? '', byDefault: true, on: !now });
  return { rows, hidden: models.length - shown.length };
}

/** Those that can be picked first, each half in the computer's order. */
export const listed = (choices: AgentChoices): AgentChoice[] => [
  ...choices.agents.filter((a) => !cannotStart(a)),
  ...choices.agents.filter((a) => !!cannotStart(a)),
];

/** Why this first message cannot go as it is, or null. Said before anything is uploaded or opened. */
export function cannotSend(agent: AgentChoice, message: { text: string; pictures: number; resuming: boolean; canPicture: boolean }): string | null {
  if (message.pictures && !message.canPicture) {
    return agent.images
      ? tr('这台电脑的 Fibo 还不支持，更新后可用')
      : tr('{agent} 开新任务时不能带图片，请去掉图片或换一个 Agent', { agent: agent.name });
  }
  if (message.resuming && message.text && !agent.last_message) {
    return tr('{agent} 恢复对话时不能附带消息，请留空打开，再在对话里说', { agent: agent.name });
  }
  return null;
}
