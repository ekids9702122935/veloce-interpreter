import fs from 'node:fs';
import path from 'node:path';

export interface UsageItem {
  provider: string;
  kind: string;
  amount: number;
}

export interface UsageSnapshot {
  /** Cumulative since `since` (reset by the user). Keys look like "assemblyai|audio_sec". */
  total: Record<string, number>;
  /** Since the latest session start. */
  session: Record<string, number>;
  /** User-entered unit prices, same keys. Absent = unknown, so no cost is shown. */
  prices: Record<string, number>;
  since: number;
}

const EMPTY = (): UsageSnapshot => ({ total: {}, session: {}, prices: {}, since: Date.now() });

export class UsageStore {
  private filePath: string;
  private data: UsageSnapshot = EMPTY();
  private dirty = false;
  private timer: NodeJS.Timeout | null = null;

  constructor(userDataDir: string) {
    this.filePath = path.join(userDataDir, 'usage.json');
    try {
      const parsed = JSON.parse(fs.readFileSync(this.filePath, 'utf8')) as Partial<UsageSnapshot>;
      this.data = { ...EMPTY(), ...parsed };
    } catch {
      /* first run or unreadable file: start empty */
    }
  }

  get(): UsageSnapshot {
    return this.data;
  }

  add(items: UsageItem[]): UsageSnapshot {
    for (const it of items) {
      if (!it || !it.provider || !it.kind || !(it.amount > 0)) continue;
      const key = `${it.provider}|${it.kind}`;
      this.data.total[key] = (this.data.total[key] ?? 0) + it.amount;
      this.data.session[key] = (this.data.session[key] ?? 0) + it.amount;
    }
    this.scheduleSave();
    return this.data;
  }

  newSession(): UsageSnapshot {
    this.data.session = {};
    this.scheduleSave();
    return this.data;
  }

  resetTotal(): UsageSnapshot {
    this.data.total = {};
    this.data.session = {};
    this.data.since = Date.now();
    this.scheduleSave();
    return this.data;
  }

  setPrice(key: string, price: number | null): UsageSnapshot {
    if (price === null || !Number.isFinite(price) || price < 0) {
      delete this.data.prices[key];
    } else {
      this.data.prices[key] = price;
    }
    this.scheduleSave();
    return this.data;
  }

  flush(): void {
    if (!this.dirty) return;
    this.dirty = false;
    try {
      fs.writeFileSync(this.filePath, JSON.stringify(this.data), 'utf8');
    } catch (err) {
      console.error('Failed to save usage:', err);
    }
  }

  private scheduleSave(): void {
    this.dirty = true;
    if (this.timer) return;
    this.timer = setTimeout(() => {
      this.timer = null;
      this.flush();
    }, 2000);
  }
}

const DG_FORBIDDEN =
  '此 API Key 沒有讀取專案／帳務的權限（403）。請到 Deepgram Console → API Keys 另外建立一把角色為 Admin 或 Owner 的 Key，貼到上方 Deepgram API Key 欄位再查詢；若不想換 Key，也可以直接在 Deepgram Console 首頁查看餘額。語音辨識本身用現有 Key 不受影響。';

/** Message the UI translates (zh-TW template as key); same format as the engine's `i18n_msg`. */
function msg(template: string, params: string[] = []): string {
  return `i18n:${JSON.stringify({ k: template, p: params })}`;
}

/** Deepgram is the one provider with a balance API: project lookup, then its balances. */
export async function fetchDeepgramBalance(apiKey: string): Promise<string> {
  if (!apiKey.trim()) throw new Error(msg('尚未設定 Deepgram API Key'));
  const headers = { Authorization: `Token ${apiKey.trim()}` };
  const pr = await fetch('https://api.deepgram.com/v1/projects', { headers });
  if (pr.status === 401) throw new Error(msg('Deepgram 拒絕此 API Key（401），請確認 Key 是否正確'));
  if (pr.status === 403) throw new Error(msg(DG_FORBIDDEN));
  if (!pr.ok) throw new Error(msg('Deepgram 回應 {0}', [String(pr.status)]));
  const pj = (await pr.json()) as { projects?: { project_id: string; name?: string }[] };
  const id = pj.projects?.[0]?.project_id;
  if (!id) throw new Error(msg('找不到 Deepgram 專案'));
  const br = await fetch(`https://api.deepgram.com/v1/projects/${encodeURIComponent(id)}/balances`, { headers });
  if (br.status === 403) throw new Error(msg(DG_FORBIDDEN));
  if (!br.ok) throw new Error(msg('Deepgram 餘額查詢失敗 ({0})', [String(br.status)]));
  const bj = (await br.json()) as { balances?: { amount: number; units: string }[] };
  const list = bj.balances ?? [];
  if (list.length === 0) return msg('沒有餘額資料（可能是隨用隨付帳戶）');
  return list.map((b) => `${Number(b.amount).toFixed(2)} ${b.units}`).join('、');
}
