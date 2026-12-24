// Writes named by a request id (docs/request-envelope): when the link drops before the
// answer, the same request goes again once the machine is back, and the machine applies
// it at most once. Kept apart from the hub so it runs without React Native.
import { tk, tr } from '../i18n';
import { RemoteError } from './client';

/** How long a write waits for its machine to come back before saying it is unsure. */
export const WRITE_PATIENCE_MS = 30_000;

/** What a write needs of a connection. */
export type Link = {
  ended: unknown;
  request<T = unknown>(op: string, fields?: Record<string, unknown>, timeoutMs?: number): Promise<T>;
};

/** A key: the error's message is `tr(UNSURE)`, so compare a message with `tr(UNSURE)`. */
export const UNSURE = tk('连接断了，不确定发出去没有；看一眼对话再决定要不要重发');

const ANSWERED = tk('连接断了，不知道答上没有；连上后看这张卡片，它还在等你，就是没答上');
const DECIDED = tk('连接断了，不知道改上没有；连上后以这里显示的状态为准');
const OPENED = tk('还没收到结果，不知道开起来没有；内容不变再点一次，会接着查同一个请求，不会开出第二个');
export const STOP_UNSURE = tk('连接断了，不知道停下没有；连上后看上面的状态，没停就再按一次停下');

/** What a write that is not a message says when its answer never came: the computer's own state
 *  settles these once it is back, so nobody is asked whether to send again. Keys for `tr`. */
const UNSURE_OF: Record<string, string> = {
  answer: ANSWERED, trust: ANSWERED, update: ANSWERED, hooks: ANSWERED, keys: ANSWERED, stop: STOP_UNSURE,
  outcome: DECIDED, todooutcome: DECIDED, continueafter: DECIDED, spacequiet: DECIDED,
};
/** `kept`: the caller holds this request's id and sends the same one again. */
export const unsure = (op: string, kept = false) => tr(op === 'open' && kept ? OPENED : (UNSURE_OF[op] ?? UNSURE));

/** This write may have arrived. Keep its request id until a confirmed reply. */
export class UnknownWrite extends RemoteError {}

export function requestId() {
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}

/**
 * Sends `op` under the supplied persisted request id, or a fresh one for this call.
 * The machine
 * saying no is the answer; only a connection that ended is tried again, every `stepMs`,
 * until `patienceMs` have gone.
 */
export async function named<T = unknown>(
  current: () => Link | undefined,
  op: string,
  fields: Record<string, unknown> & { request?: string },
  patienceMs = WRITE_PATIENCE_MS,
  stepMs = 500,
): Promise<T> {
  const request = fields.request ?? requestId();
  const worktree = op === 'open' && fields.worktree === true;
  const until = Date.now() + patienceMs;
  for (;;) {
    const r = current();
    if (r && !r.ended) {
      try {
        const reply = await r.request<T & { interrupted?: boolean; pending?: boolean; reason?: string }>(op, { ...fields, request });
        if (worktree && reply?.interrupted === true) {
          throw new UnknownWrite(reply.reason ?? tr('电脑后台在创建 worktree 时中断，请先检查工作区'));
        }
        if (!worktree || reply?.pending !== true) return reply;
      } catch (e) {
        if (!r.ended) throw e;
      }
    }
    if (Date.now() > until) {
      throw new UnknownWrite(worktree ? tr('还没收到 worktree 的创建结果，再次发送同一任务会继续查询') : unsure(op, fields.request !== undefined));
    }
    await new Promise((done) => setTimeout(done, stepMs));
  }
}
