import React, { useEffect, useMemo, useState } from 'react';
import { CalendarClock, FileText, Play, Plus, Subtitles, Trash2 } from 'lucide-react';
import type { MeetingPlan, RagDocumentInfo } from '../types';
import { t as tr } from '../i18n';
import '../i18n/homeStrings';

interface Props {
  onOpenTab: (tab: 'rag' | 'history', meetingId?: string | null) => void;
}

function toInputValue(ms: number | null): string {
  if (!ms) return '';
  const d = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function blankPlan(): MeetingPlan {
  const now = Date.now();
  return {
    id: '',
    title: '',
    kind: 'meeting',
    scheduled_at: null,
    participants: '',
    agenda: '',
    background: '',
    notes: '',
    doc_ids: [],
    status: 'planned',
    meeting_id: null,
    created_at: now,
    updated_at: now,
  };
}

const fieldCls =
  'w-full rounded-lg border border-white/15 bg-slate-950 px-2.5 py-1.5 text-xs text-slate-100 placeholder:text-slate-500 focus:border-indigo-400/60 focus:outline-none';

export const HomePanel: React.FC<Props> = ({ onOpenTab }) => {
  const [plans, setPlans] = useState<MeetingPlan[]>([]);
  const [docs, setDocs] = useState<RagDocumentInfo[]>([]);
  const [draft, setDraft] = useState<MeetingPlan | null>(null);
  const [saved, setSaved] = useState(false);

  const reload = async () => {
    setPlans(await window.api.listPlans());
    setDocs(await window.api.listRagDocuments());
  };

  useEffect(() => {
    void reload();
  }, []);

  const patch = (p: Partial<MeetingPlan>) => {
    setSaved(false);
    setDraft((d) => (d ? { ...d, ...p } : d));
  };

  const save = async (): Promise<MeetingPlan | null> => {
    if (!draft) return null;
    const result = await window.api.savePlan(draft);
    setDraft(result);
    setSaved(true);
    await reload();
    return result;
  };

  const start = async (mode: 'panel' | 'subtitle') => {
    const plan = await save();
    if (plan) await window.api.startSessionFromPlan(plan.id, mode);
  };

  const remove = async () => {
    if (!draft || !draft.id) {
      setDraft(null);
      return;
    }
    if (!window.confirm(tr('確定要刪除這個規劃嗎？'))) return;
    await window.api.deletePlan(draft.id);
    setDraft(null);
    await reload();
  };

  const upcoming = useMemo(() => plans, [plans]);

  return (
    <div className="space-y-5">
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h1 className="text-lg font-bold text-white">{tr('主頁 · 會議與面試規劃')}</h1>
          <p className="mt-1 max-w-xl text-xs leading-relaxed text-slate-400">
            {tr('預先規劃會議或面試，提供背景資料讓 AI 回應建議更具體。開始後主視窗會縮小，改以小視窗或字幕模式輔助你。')}
          </p>
        </div>
        <div className="flex items-center gap-2">
          <button
            onClick={() => {
              setSaved(false);
              setDraft(blankPlan());
            }}
            className="inline-flex items-center gap-1.5 rounded-xl bg-indigo-600 px-3.5 py-2 text-xs font-semibold text-white hover:bg-indigo-500"
          >
            <Plus className="h-3.5 w-3.5" />
            {tr('新增規劃')}
          </button>
          <button
            onClick={() => void window.api.startSessionFromPlan(null, 'panel')}
            className="inline-flex items-center gap-1.5 rounded-xl border border-white/15 bg-white/5 px-3.5 py-2 text-xs font-semibold text-slate-200 hover:bg-white/10"
          >
            <Play className="h-3.5 w-3.5" />
            {tr('立即開始（不預先規劃）')}
          </button>
        </div>
      </header>

      <div className="grid gap-4 lg:grid-cols-[240px_minmax(0,1fr)]">
        <section className="space-y-2">
          <h2 className="text-xs font-semibold text-slate-300">{tr('我的規劃')}</h2>
          {upcoming.length === 0 ? (
            <div className="rounded-xl border border-white/10 bg-white/[0.03] p-4 text-xs text-slate-500">
              {tr('尚無規劃。點「新增規劃」建立第一場會議或面試。')}
            </div>
          ) : (
            upcoming.map((p) => (
              <button
                key={p.id}
                onClick={() => {
                  setSaved(false);
                  setDraft(p);
                }}
                className={`block w-full rounded-xl border px-3 py-2.5 text-left transition ${
                  draft?.id === p.id
                    ? 'border-indigo-400/50 bg-indigo-600/15'
                    : 'border-white/10 bg-white/[0.03] hover:bg-white/[0.06]'
                }`}
              >
                <div className="flex items-center gap-1.5">
                  <span
                    className={`rounded-md px-1.5 py-0.5 text-[10px] font-semibold ${
                      p.kind === 'interview'
                        ? 'bg-amber-500/20 text-amber-200'
                        : 'bg-sky-500/20 text-sky-200'
                    }`}
                  >
                    {p.kind === 'interview' ? tr('面試') : tr('會議')}
                  </span>
                  {p.status === 'done' && (
                    <span className="text-[10px] text-emerald-300">{tr('已進行')}</span>
                  )}
                </div>
                <div className="mt-1 truncate text-sm font-medium text-slate-100">{p.title}</div>
                {p.scheduled_at && (
                  <div className="mt-0.5 flex items-center gap-1 text-[11px] text-slate-400">
                    <CalendarClock className="h-3 w-3" />
                    {new Date(p.scheduled_at).toLocaleString(undefined, {
                      hour12: false,
                      dateStyle: 'medium',
                      timeStyle: 'short',
                    })}
                  </div>
                )}
              </button>
            ))
          )}
        </section>

        <section className="min-w-0">
          {!draft ? (
            <div className="flex h-48 items-center justify-center rounded-2xl border border-dashed border-white/10 text-xs text-slate-500">
              {tr('選擇左側規劃或新增一個')}
            </div>
          ) : (
            <div className="space-y-3.5 rounded-2xl border border-white/10 bg-white/[0.03] p-4">
              <div>
                <label className="mb-1 block text-[11px] text-slate-400">{tr('標題')}</label>
                <input
                  className={fieldCls}
                  value={draft.title}
                  onChange={(e) => patch({ title: e.target.value })}
                  placeholder={tr('例如：週五產品週會 / Google 後端工程師面試')}
                />
              </div>

              <div className="grid gap-3 sm:grid-cols-2">
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">{tr('類型')}</label>
                  <div className="flex rounded-lg border border-white/15 bg-slate-950 p-0.5 text-xs">
                    {(['meeting', 'interview'] as const).map((k) => (
                      <button
                        key={k}
                        onClick={() => patch({ kind: k })}
                        className={`flex-1 rounded-md px-3 py-1.5 font-medium transition ${
                          draft.kind === k
                            ? 'bg-indigo-600 text-white'
                            : 'text-slate-400 hover:text-slate-200'
                        }`}
                      >
                        {k === 'meeting' ? tr('會議') : tr('面試')}
                      </button>
                    ))}
                  </div>
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">{tr('時間')}</label>
                  <input
                    type="datetime-local"
                    className={fieldCls}
                    value={toInputValue(draft.scheduled_at)}
                    onChange={(e) =>
                      patch({
                        scheduled_at: e.target.value ? new Date(e.target.value).getTime() : null,
                      })
                    }
                  />
                </div>
              </div>

              <div>
                <label className="mb-1 block text-[11px] text-slate-400">{tr('參與者')}</label>
                <input
                  className={fieldCls}
                  value={draft.participants}
                  onChange={(e) => patch({ participants: e.target.value })}
                  placeholder={tr('姓名與職稱，例如：Amy（產品經理）、Bob（工程主管）')}
                />
              </div>

              <div>
                <label className="mb-1 block text-[11px] text-slate-400">{tr('議程 / 目標')}</label>
                <textarea
                  className={`${fieldCls} h-20 resize-y`}
                  value={draft.agenda}
                  onChange={(e) => patch({ agenda: e.target.value })}
                  placeholder={tr('想討論或達成的重點，每行一項')}
                />
              </div>

              <div>
                <label className="mb-1 block text-[11px] text-slate-400">
                  {draft.kind === 'interview' ? tr('職缺描述 / 公司資料') : tr('背景資料')}
                </label>
                <textarea
                  className={`${fieldCls} h-28 resize-y`}
                  value={draft.background}
                  onChange={(e) => patch({ background: e.target.value })}
                  placeholder={tr('貼上職缺描述 (JD)、公司介紹或相關背景')}
                />
              </div>

              <div>
                <label className="mb-1 block text-[11px] text-slate-400">{tr('備註')}</label>
                <textarea
                  className={`${fieldCls} h-16 resize-y`}
                  value={draft.notes}
                  onChange={(e) => patch({ notes: e.target.value })}
                  placeholder={tr('你的立場、想問的問題、需要注意的事')}
                />
              </div>

              <div>
                <div className="mb-1 flex items-center justify-between">
                  <label className="text-[11px] text-slate-400">
                    {tr('附加參考文件（來自知識庫）')}
                  </label>
                  <button
                    onClick={() => onOpenTab('rag')}
                    className="text-[11px] text-indigo-300 hover:text-indigo-200"
                  >
                    {tr('前往知識庫')}
                  </button>
                </div>
                {docs.length === 0 ? (
                  <div className="text-[11px] text-slate-500">{tr('尚無文件，請先到「知識庫」匯入。')}</div>
                ) : (
                  <div className="flex flex-wrap gap-1.5">
                    {docs.map((d) => {
                      const on = draft.doc_ids.includes(d.id);
                      return (
                        <button
                          key={d.id}
                          onClick={() =>
                            patch({
                              doc_ids: on
                                ? draft.doc_ids.filter((x) => x !== d.id)
                                : [...draft.doc_ids, d.id],
                            })
                          }
                          className={`inline-flex items-center gap-1 rounded-full border px-2.5 py-1 text-[11px] transition ${
                            on
                              ? 'border-indigo-400/50 bg-indigo-600/25 text-indigo-100'
                              : 'border-white/15 bg-slate-950 text-slate-400 hover:text-slate-200'
                          }`}
                        >
                          <FileText className="h-3 w-3" />
                          {d.name}
                        </button>
                      );
                    })}
                  </div>
                )}
              </div>

              <div className="flex flex-wrap items-center gap-2 border-t border-white/10 pt-3.5">
                <button
                  onClick={() => void start('panel')}
                  className="inline-flex items-center gap-1.5 rounded-xl bg-indigo-600 px-3.5 py-2 text-xs font-semibold text-white hover:bg-indigo-500"
                >
                  <Play className="h-3.5 w-3.5" />
                  {tr('以浮動面板開始')}
                </button>
                <button
                  onClick={() => void start('subtitle')}
                  className="inline-flex items-center gap-1.5 rounded-xl border border-white/15 bg-white/5 px-3.5 py-2 text-xs font-semibold text-slate-200 hover:bg-white/10"
                >
                  <Subtitles className="h-3.5 w-3.5" />
                  {tr('以字幕模式開始')}
                </button>
                <button
                  onClick={() => void save()}
                  className="rounded-xl border border-white/15 px-3.5 py-2 text-xs font-medium text-slate-200 hover:bg-white/10"
                >
                  {saved ? tr('已儲存') : tr('儲存')}
                </button>
                {draft.meeting_id && (
                  <button
                    onClick={() => onOpenTab('history', draft.meeting_id)}
                    className="rounded-xl px-2 py-2 text-xs text-emerald-300 hover:text-emerald-200"
                  >
                    {tr('查看會議紀錄')}
                  </button>
                )}
                <button
                  onClick={() => void remove()}
                  className="ml-auto inline-flex items-center gap-1 rounded-xl px-2.5 py-2 text-xs text-rose-300 hover:bg-rose-500/10"
                >
                  <Trash2 className="h-3.5 w-3.5" />
                  {tr('刪除')}
                </button>
              </div>
              <p className="text-[11px] text-slate-500">
                {tr('開始前會自動儲存；規劃內容會在開始時帶入 AI 的上下文。')}
              </p>
            </div>
          )}
        </section>
      </div>
    </div>
  );
};
