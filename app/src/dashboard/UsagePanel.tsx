import React, { useCallback, useEffect, useState } from 'react';
import type { UsageSnapshot } from '../types';
import { t as tr, tEngine } from '../i18n';

const PROVIDER_NAMES: Record<string, string> = {
  gemini: 'Gemini',
  deepgram: 'Deepgram',
  assemblyai: 'AssemblyAI',
  openai: 'OpenAI',
  groq: 'Groq',
  ollama: 'Ollama（本機）',
  cartesia: 'Cartesia',
  elevenlabs: 'ElevenLabs',
};

type KindInfo = { label: string; unit: string; priceLabel: string; divisor: number };

// Price units are the ones providers usually quote: per hour of audio, per million characters.
const KINDS: Record<string, KindInfo> = {
  audio_sec: { label: '語音辨識', unit: '時間', priceLabel: '每小時單價', divisor: 3600 },
  llm_in_chars: { label: '翻譯／AI 輸入', unit: '字元', priceLabel: '每百萬字元', divisor: 1_000_000 },
  llm_out_chars: { label: '翻譯／AI 輸出', unit: '字元', priceLabel: '每百萬字元', divisor: 1_000_000 },
  tts_chars: { label: '語音合成', unit: '字元', priceLabel: '每百萬字元', divisor: 1_000_000 },
};

function formatAmount(kind: string, v: number): string {
  if (kind === 'audio_sec') {
    const m = v / 60;
    return m >= 60 ? tr('{0} 小時', [(m / 60).toFixed(2)]) : tr('{0} 分鐘', [m.toFixed(1)]);
  }
  return v >= 1_000_000 ? tr('{0} M 字元', [(v / 1_000_000).toFixed(2)]) : tr('{0} 字元', [Math.round(v).toLocaleString()]);
}

function rows(snap: UsageSnapshot): { key: string; provider: string; kind: string }[] {
  const keys = new Set<string>([...Object.keys(snap.total), ...Object.keys(snap.session)]);
  return [...keys]
    .map((key) => {
      const [provider, kind] = key.split('|');
      return { key, provider, kind };
    })
    .filter((r) => KINDS[r.kind])
    .sort((a, b) => a.provider.localeCompare(b.provider) || a.kind.localeCompare(b.kind));
}

export const UsagePanel: React.FC = () => {
  const [snap, setSnap] = useState<UsageSnapshot | null>(null);
  const [balance, setBalance] = useState<{ ok: boolean; message: string } | null>(null);
  const [loadingBalance, setLoadingBalance] = useState(false);

  useEffect(() => {
    void window.api.getUsage().then(setSnap);
    return window.api.onUsageUpdated(setSnap);
  }, []);

  const queryBalance = useCallback(async () => {
    setLoadingBalance(true);
    try {
      setBalance(await window.api.getDeepgramBalance());
    } finally {
      setLoadingBalance(false);
    }
  }, []);

  if (!snap) return null;
  const list = rows(snap);
  const cost = (key: string, kind: string, amount: number): string | null => {
    const price = snap.prices[key];
    if (price === undefined) return null;
    return (price * (amount / KINDS[kind].divisor)).toFixed(4);
  };
  const totalCost = list.reduce((sum, r) => {
    const c = cost(r.key, r.kind, snap.total[r.key] ?? 0);
    return c === null ? sum : sum + Number(c);
  }, 0);
  const anyPrice = list.some((r) => snap.prices[r.key] !== undefined);

  return (
    <div className="rounded-2xl border border-slate-700 bg-slate-900/70 p-5 space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-base font-bold text-white">{tr('API 用量統計')}</h2>
          <p className="mt-0.5 text-[11px] text-slate-400">
            {tr('由 Veloce 在本機計量（自')} {new Date(snap.since).toLocaleString()} {tr('起），不是各家官方帳單；字元數只是 token 的近似值。 只有填寫單價的項目才會換算費用。')}
          </p>
        </div>
        <button
          onClick={() => {
            if (window.confirm(tr('確定要清除所有累計用量統計嗎？（單價設定會保留）'))) void window.api.resetUsage();
          }}
          className="rounded-lg border border-rose-500/50 px-3 py-1.5 text-xs text-rose-300 hover:bg-rose-500/10"
        >
          {tr('重置統計')}
        </button>
      </div>

      {list.length === 0 ? (
        <p className="text-xs text-slate-400">{tr('尚無用量，開始翻譯後會自動累計。')}</p>
      ) : (
        <div className="overflow-x-auto">
          <table className="w-full text-left text-xs">
            <thead className="text-slate-400">
              <tr>
                <th className="py-1 pr-3">{tr('服務')}</th>
                <th className="py-1 pr-3">{tr('項目')}</th>
                <th className="py-1 pr-3">{tr('本次會議')}</th>
                <th className="py-1 pr-3">{tr('累計')}</th>
                <th className="py-1 pr-3">{tr('單價（選填）')}</th>
                <th className="py-1">{tr('累計費用')}</th>
              </tr>
            </thead>
            <tbody>
              {list.map((r) => {
                const k = KINDS[r.kind];
                const total = snap.total[r.key] ?? 0;
                const c = cost(r.key, r.kind, total);
                return (
                  <tr key={r.key} className="border-t border-slate-800">
                    <td className="py-1.5 pr-3 text-slate-200">{r.provider === 'ollama' ? tr('Ollama（本機）') : (PROVIDER_NAMES[r.provider] ?? r.provider)}</td>
                    <td className="py-1.5 pr-3 text-slate-300">{tr(k.label)}</td>
                    <td className="py-1.5 pr-3 text-slate-300">{formatAmount(r.kind, snap.session[r.key] ?? 0)}</td>
                    <td className="py-1.5 pr-3 text-slate-100">{formatAmount(r.kind, total)}</td>
                    <td className="py-1.5 pr-3">
                      <input
                        type="number"
                        min={0}
                        step="any"
                        placeholder={tr(k.priceLabel)}
                        defaultValue={snap.prices[r.key] ?? ''}
                        onBlur={(e) => {
                          const raw = e.target.value.trim();
                          void window.api.setUsagePrice(r.key, raw === '' ? null : Number(raw));
                        }}
                        className="w-28 rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100"
                      />
                    </td>
                    <td className="py-1.5 text-emerald-300">{c === null ? '—' : c}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
          {anyPrice && (
            <p className="mt-1 text-[11px] text-slate-400">{tr('已填單價項目的累計費用合計：')}{totalCost.toFixed(4)}{tr('（幣別依你填寫的單價為準）')}</p>
          )}
        </div>
      )}

      <div className="flex flex-wrap items-center gap-2 border-t border-slate-800 pt-3">
        <button
          onClick={() => void queryBalance()}
          disabled={loadingBalance}
          className="rounded-lg bg-slate-800 px-3 py-1.5 text-xs text-slate-100 hover:bg-slate-700 disabled:opacity-50"
        >
          {loadingBalance ? tr('查詢中…') : tr('查詢 Deepgram 剩餘餘額')}
        </button>
        {balance && (
          <span className={`text-xs ${balance.ok ? 'text-emerald-300' : 'text-rose-300'}`}>{tEngine(balance.message)}</span>
        )}
        <span className="text-[11px] text-slate-500">
          {tr('只有 Deepgram 提供官方餘額查詢；其他服務（Gemini、AssemblyAI 等）請至其官方後台查看剩餘額度。')}
        </span>
      </div>
    </div>
  );
};
