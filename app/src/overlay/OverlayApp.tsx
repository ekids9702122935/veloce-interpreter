import React, { useEffect, useMemo, useRef, useState } from 'react';
import {
  ArrowDown,
  ArrowUp,
  Check,
  ChevronDown,
  ChevronLeft,
  Contrast,
  ChevronRight,
  ChevronUp,
  Copy,
  Ear,
  Eye,
  EyeOff,
  GripHorizontal,
  HelpCircle,
  Languages,
  Lock,
  Mic,
  MicOff,
  Minus,
  PanelRight,
  Play,
  RefreshCw,
  Settings,
  SlidersHorizontal,
  Sparkles,
  Speaker,
  Square,
  Subtitles,
  Unlock,
  User,
  Users,
  Volume2,
  VolumeX,
  X,
  Zap,
} from 'lucide-react';
import { type ReplyStance, useAppStore } from '../store/useAppStore';
import { getSpeakerStyle } from '../types';
import { t as tr } from '../i18n';

interface ParsedReplyHint {
  points: string[];
  zh: string;
  en: string;
  next: string;
}

function parseStructuredReply(raw: string): ParsedReplyHint {
  const cleaned = raw.trim();
  if (!cleaned) return { points: [], zh: '', en: '', next: '' };

  const pointsMatch = cleaned.match(
    /\[POINTS\]\s*([\s\S]*?)(?=\[EN\]|\[ZH\]|\[NEXT\]|$)/i,
  );
  const enMatch = cleaned.match(/\[EN\]\s*([\s\S]*?)(?=\[ZH\]|\[NEXT\]|$)/i);
  const zhMatch = cleaned.match(/\[ZH\]\s*([\s\S]*?)(?=\[EN\]|\[NEXT\]|$)/i);
  const nextMatch = cleaned.match(/\[NEXT\]\s*([\s\S]*)$/i);

  if (pointsMatch || zhMatch || enMatch || nextMatch) {
    const points = (pointsMatch?.[1] ?? '')
      .split('\n')
      .map((line) => line.replace(/^[-•*0-9.)\s]+/, '').trim())
      .filter((line) => line.length > 0 && !line.startsWith('['));
    return {
      points,
      zh: (zhMatch?.[1] ?? '').trim(),
      en: (enMatch?.[1] ?? '').trim(),
      next: (nextMatch?.[1] ?? '').trim(),
    };
  }

  // Fallback for unstructured partial text before markers arrive
  if (cleaned.startsWith('[')) {
    return { points: [], zh: '', en: '', next: '' };
  }
  return { points: [], zh: '', en: cleaned, next: '' };
}

function formatTimeHHMM(ts: number): string {
  const d = new Date(ts);
  if (Number.isNaN(d.getTime())) return '';
  return d.toLocaleTimeString('zh-TW', {
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  });
}

// An unfinished line stays in view until its final translation arrives. Safety release only
// for translations that never complete (failed), so the view cannot freeze forever.
const PENDING_HOLD_MS = 20000;

const STANCE_OPTIONS: { id: ReplyStance; label: string }[] = [
  { id: 'agree', label: '同意' },
  { id: 'disagree', label: '提出異議' },
  { id: 'clarify', label: '澄清' },
  { id: 'followup', label: '追問' },
  { id: 'buy_time', label: '⏳ 爭取時間' },
  { id: 'example', label: '📎 舉實例' },
];

export const OverlayApp: React.FC = () => {
  const {
    wsConnected,
    engineState,
    loopbackMode,
    statusMessage,
    config,
    inputs,
    outputs,
    remoteRms,
    userRms,
    remoteVad,
    userVad,
    transcripts,
    activeOverlayTab,
    selectedStance,
    replyStreaming,
    replyText,
    replyError,
    replyRagSnippets,
    lastReplyParams,
    summaryStreaming,
    summaryText,
    summaryError,
    liveSummaryUpdatedAt,
    liveGlossary,
    detectedPromptEntry,
    qaItems,
    dubbingStatus,
    pttActive,
    clickThrough,
    stealthEnabled,
    overlayOpacity,
    overlayMode,
    subtitleFontSize,
    subtitleShowOriginal,
    aiAssistEnabled,
    toggleAiAssist,
    startSession,
    stopSession,
    updateConfig,
    refreshDevices,
    setPtt,
    setActiveOverlayTab,
    triggerReply,
    triggerSummary,
    triggerAsk,
    speakTest,
    toggleClickThrough,
    toggleStealth,
    setOverlayOpacity,
    toggleOverlayMode,
    toggleSubtitleFontSize,
    toggleSubtitleShowOriginal,
  } = useAppStore();

  const [inputText, setInputText] = useState('');
  const [inputMode, setInputMode] = useState<'ask' | 'translate'>('ask');
  const [nextExpanded, setNextExpanded] = useState(false);
  const [copied, setCopied] = useState(false);
  const [showAudioSources, setShowAudioSources] = useState(false);
  const [userScrolledUp, setUserScrolledUp] = useState(false);
  const feedContainerRef = useRef<HTMLDivElement>(null);
  const isPinnedToBottomRef = useRef(true);
  const feedEndRef = useRef<HTMLDivElement>(null);

  const [sidebarOpen, setSidebarOpen] = useState(false);
  const [replyUnseen, setReplyUnseen] = useState(false);

  const parsedReply = useMemo(() => parseStructuredReply(replyText), [replyText]);

  const handleFeedScroll = () => {
    const el = feedContainerRef.current;
    if (!el) return;
    const distFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    const nearBottom = distFromBottom <= 90;
    isPinnedToBottomRef.current = nearBottom;
    setUserScrolledUp(!nearBottom);
  };

  const scrollToLatest = () => {
    const el = feedContainerRef.current;
    if (!el) return;
    isPinnedToBottomRef.current = true;
    setUserScrolledUp(false);
    el.scrollTop = el.scrollHeight;
  };

  useEffect(() => {
    const el = feedContainerRef.current;
    let timer: ReturnType<typeof setTimeout> | undefined;
    if (el && isPinnedToBottomRef.current) {
      // After the brief hold expires, follow the newest content even if nothing else arrives.
      timer = setTimeout(() => {
        if (isPinnedToBottomRef.current) el.scrollTop = el.scrollHeight;
      }, PENDING_HOLD_MS + 100);
      requestAnimationFrame(() => {
        // Never push a line out of view before its final translation has arrived:
        // hold the view at the oldest unfinished line (ignoring stale ones).
        const now = Date.now();
        const pending = transcripts.find(
          (t) => t.is_final === false && now - t.timestamp_ms < PENDING_HOLD_MS,
        );
        const bottom = el.scrollHeight;
        if (pending) {
          const row = el.querySelector<HTMLElement>(`[data-tid="${pending.id}"]`);
          if (row) {
            const top = row.offsetTop - 6;
            el.scrollTop = Math.max(0, Math.min(bottom, top));
            return;
          }
        }
        el.scrollTop = bottom;
      });
    }
    return () => {
      if (timer) clearTimeout(timer);
    };
  }, [transcripts]);

  const handleCopyReply = async () => {
    const textToCopy = parsedReply.en || replyText;
    if (!textToCopy) return;
    await navigator.clipboard.writeText(textToCopy);
    setCopied(true);
    setTimeout(() => setCopied(false), 1500);
  };

  const handlePromptSubmit = () => {
    const q = inputText.trim();
    if (!q) {
      if (inputMode === 'ask') return;
      void triggerReply({ action: 'translate', stance: selectedStance });
      return;
    }
    setInputText('');
    if (inputMode === 'translate') {
      void triggerReply({
        action: 'translate',
        customQuestion: q,
        stance: selectedStance,
      });
    } else {
      void triggerAsk(q);
    }
  };

  const isRunning = engineState === 'running';

  // --- Subtitle mode: per-line timing so unfinished lines are never dropped before they are read ---
  const subSeenRef = useRef(new Map<string, { first: number; finalAt: number | null; text: string }>());
  const [subTick, setSubTick] = useState(0);
  const subNow = Date.now();
  for (const tr0 of transcripts) {
    const text = tr0.translated || '';
    let e = subSeenRef.current.get(tr0.id);
    if (!e) {
      e = { first: subNow, finalAt: null, text };
      subSeenRef.current.set(tr0.id, e);
    }
    if (e.text !== text) {
      e.text = text;
      if (e.finalAt !== null) e.finalAt = subNow; // a revised final restarts its reading time
    }
    if (tr0.is_final !== false && e.finalAt === null) e.finalAt = subNow;
  }
  const subMinShow = (tr0: (typeof transcripts)[number]) =>
    Math.min(8000, 2000 + 70 * (tr0.translated || tr0.original || '').length);
  const subtitleReleased = (tr0: (typeof transcripts)[number]): boolean => {
    const e = subSeenRef.current.get(tr0.id);
    if (!e) return false;
    if (subNow - e.first > PENDING_HOLD_MS) return true; // translation never completed
    return e.finalAt !== null && subNow - e.finalAt >= subMinShow(tr0);
  };
  useEffect(() => {
    if (overlayMode !== 'subtitle') return;
    const now = Date.now();
    let next = Infinity;
    for (const tr0 of transcripts) {
      const e = subSeenRef.current.get(tr0.id);
      if (!e) continue;
      const due = e.finalAt !== null ? e.finalAt + subMinShow(tr0) : e.first + PENDING_HOLD_MS;
      if (due > now) next = Math.min(next, due - now);
    }
    if (!Number.isFinite(next)) return;
    const timer = setTimeout(() => setSubTick((v) => v + 1), next + 30);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [transcripts, subTick, overlayMode]);

  const aiTabs = [
    ...(aiAssistEnabled || replyText ? [{ id: 'live' as const, label: tr('回應') }] : []),
    { id: 'summary' as const, label: tr('重點') },
    { id: 'ask' as const, label: tr('提問') },
  ];
  const aiTab = aiTabs.some((t) => t.id === activeOverlayTab) ? activeOverlayTab : aiTabs[0].id;

  const openAiPanel = (tab?: 'live' | 'summary' | 'ask') => {
    if (tab) setActiveOverlayTab(tab);
    setReplyUnseen(false);
    setSidebarOpen(true);
  };

  const askReplyFor = (t: (typeof transcripts)[number]) => {
    openAiPanel('live');
    void triggerReply({
      targetUtterance: `${t.original} (${t.translated})`,
      customQuestion: t.original,
      stance: t.intent === 'objection' ? 'clarify' : selectedStance,
      action: 'reply',
    });
  };

  const latestQuestion = [...transcripts]
    .reverse()
    .find(
      (t) =>
        t.speaker === 'remote' &&
        t.is_final !== false &&
        (t.intent === 'question' || t.intent === 'objection'),
    );
  const lastFinalId = [...transcripts]
    .reverse()
    .find((t) => t.is_final !== false && (t.translated || t.original))?.id;

  const stripText = replyStreaming
    ? tr('AI 正在生成回應建議...')
    : replyUnseen
      ? tr('有新的回應建議，點此查看')
      : aiAssistEnabled && detectedPromptEntry
        ? tr('偵測到 1 個問題，點此查看並生成回應')
        : aiAssistEnabled
          ? tr('AI 面板 · 回應 / 重點 / 提問')
          : tr('AI 面板 · 重點 / 提問');

  useEffect(() => {
    void setOverlayOpacity(overlayOpacity);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    void window.api.setOverlayPanelOpen(sidebarOpen, 330);
  }, [sidebarOpen]);

  useEffect(() => {
    if (replyText && !sidebarOpen) setReplyUnseen(true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [replyText]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey && !e.shiftKey && e.code === 'Space') {
        e.preventDefault();
        setSidebarOpen((v) => !v);
        setReplyUnseen(false);
      } else if (e.ctrlKey && !e.shiftKey && e.key === 'Enter') {
        if (aiAssistEnabled && latestQuestion) {
          e.preventDefault();
          askReplyFor(latestQuestion);
        }
      } else if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 'c') {
        e.preventDefault();
        void handleCopyReply();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });
  const hasAnyKey = Boolean(
    config?.gemini_api_key || config?.deepgram_api_key || config?.openai_api_key,
  );

  // ---------------- Cinema Subtitle Mode (Bottom of Screen) ----------------
  if (overlayMode === 'subtitle') {
    // A line leaves the screen only after its final translation has been shown for a readable time;
    // until then it stays (older lines shift up) so fast speech never hides an unfinished sentence.
    const heldIdx = transcripts.findIndex((t) => !subtitleReleased(t));
    const subStart = heldIdx >= 0 ? heldIdx : Math.max(0, transcripts.length - 2);
    const visibleLines = transcripts.slice(subStart, subStart + 4);
    return (
      <div
        className="flex h-screen w-screen flex-col justify-end bg-transparent px-4 pb-2 select-none"
      >
        {/* Hover-revealed Floating Mini Control Bar */}
        <div className="app-drag mb-2 flex items-center justify-center">
          <div className="app-no-drag flex items-center gap-1.5 rounded-full border border-white/15 bg-slate-950/75 px-3 py-1 text-[11px] text-slate-200 opacity-70 backdrop-blur-md transition-opacity hover:opacity-100">
            <span
              className={`h-2 w-2 rounded-full ${
                isRunning
                  ? 'bg-emerald-400 animate-pulse'
                  : wsConnected
                    ? 'bg-slate-400'
                    : 'bg-rose-400'
              }`}
            />
            {!isRunning ? (
              <button
                onClick={() => void startSession()}
                disabled={!wsConnected}
                className="inline-flex items-center gap-1 rounded-full bg-indigo-600 px-2.5 py-0.5 font-semibold text-white hover:bg-indigo-500 disabled:opacity-40"
              >
                <Play className="h-3 w-3" />
                {tr('開始')}
              </button>
            ) : (
              <button
                onClick={() => void stopSession()}
                className="inline-flex items-center gap-1 rounded-full bg-rose-600 px-2.5 py-0.5 font-semibold text-white hover:bg-rose-500"
              >
                <Square className="h-3 w-3" />
                {tr('結束')}
              </button>
            )}
            <button
              onClick={() =>
                config &&
                void updateConfig({
                  capture_system_enabled: !config.capture_system_enabled,
                })
              }
              className={`rounded-full px-2 py-0.5 ${
                config?.capture_system_enabled !== false
                  ? 'bg-emerald-500/20 text-emerald-200'
                  : 'text-slate-500 line-through'
              }`}
              title={tr('系統聲音輸入')}
            >
              {tr('系統音')}
            </button>
            <button
              onClick={() =>
                config &&
                void updateConfig({
                  capture_mic_enabled: !config.capture_mic_enabled,
                })
              }
              className={`rounded-full px-2 py-0.5 ${
                config?.capture_mic_enabled !== false
                  ? 'bg-sky-500/20 text-sky-200'
                  : 'text-rose-300'
              }`}
              title={tr('麥克風輸入')}
            >
              {config?.capture_mic_enabled !== false ? tr('麥克風') : tr('靜音')}
            </button>
            <button
              onClick={toggleSubtitleShowOriginal}
              className="rounded-full bg-white/10 px-2 py-0.5 hover:bg-white/20"
              title={tr('切換雙語顯示或純翻譯字幕')}
            >
              {subtitleShowOriginal ? tr('雙語') : tr('純譯文')}
            </button>
            <button
              onClick={toggleSubtitleFontSize}
              className="rounded-full bg-white/10 px-2 py-0.5 hover:bg-white/20"
              title={tr('切換字幕字體大小')}
            >
              {subtitleFontSize === 'large' ? tr('大字') : tr('標準')}
            </button>
            <button
              onClick={() => void toggleClickThrough()}
              className={`rounded-full p-1 hover:bg-white/15 ${
                clickThrough ? 'text-amber-300' : 'text-slate-300'
              }`}
              title={tr('滑鼠穿透鎖定 (Ctrl+Shift+P)')}
            >
              {clickThrough ? <Lock className="h-3 w-3" /> : <Unlock className="h-3 w-3" />}
            </button>
            <button
              onClick={() => void window.api.openDashboard()}
              className="rounded-full p-1 text-slate-300 hover:bg-white/15"
              title={tr('開啟主控台')}
            >
              <Settings className="h-3 w-3" />
            </button>
            <button
              onClick={() => void toggleOverlayMode()}
              className="inline-flex items-center gap-1 rounded-full bg-indigo-500/30 px-2.5 py-0.5 font-semibold text-indigo-100 hover:bg-indigo-500/50"
              title={tr('切回完整懸浮面板 (Ctrl+Shift+S)')}
            >
              <PanelRight className="h-3 w-3" />
              {tr('完整面板')}
            </button>
            <button
              onClick={() => void window.api.quitApp()}
              className="rounded-full p-1 text-slate-300 hover:bg-rose-500/30 hover:text-rose-200"
              title={tr('關閉 Veloce')}
            >
              <X className="h-3 w-3" />
            </button>
          </div>
        </div>

        {/* Bottom-Anchored Cinema Subtitle Canvas */}
        <div className="mx-auto w-full max-w-[96%] rounded-2xl border border-white/10 bg-slate-950/75 px-6 py-3 shadow-2xl backdrop-blur-md">
          {visibleLines.length === 0 ? (
            <div className="text-center text-sm text-slate-400">
              {isRunning
                ? tr('電影字幕模式待機中，講話後將即時顯示於螢幕下方...')
                : tr('點擊上方「開始」即可啟動螢幕下方即時雙語字幕 (Ctrl+Shift+S 可切回完整面板)')}
            </div>
          ) : (
            <div className="space-y-1.5 text-center">
              {visibleLines.map((t) => {
                const style = getSpeakerStyle(t.speaker, t.speaker_label);
                return (
                  <div
                    key={t.id}
                    className={`transition-opacity ${t.is_final === false ? 'opacity-90' : ''}`}
                  >
                    <div className="flex items-baseline justify-center gap-2.5 flex-wrap">
                      <span
                        className={`shrink-0 rounded-md bg-white/10 px-2 py-0.5 text-xs font-bold ${style.badgeClass}`}
                      >
                        {style.label}
                      </span>
                      <span
                        className={`font-semibold tracking-wide [text-shadow:0_2px_6px_rgba(0,0,0,0.95)] ${
                          t.translated ? 'text-amber-100' : 'text-slate-100'
                        } ${
                          subtitleFontSize === 'large'
                            ? 'text-2xl leading-snug'
                            : 'text-lg leading-snug'
                        }`}
                      >
                        {t.translated || t.original}
                      </span>
                      {t.is_final === false && !t.translated && t.original && (
                        <span className="rounded bg-amber-500/20 px-1.5 py-0.5 text-[10px] font-medium text-amber-200">
                          {tr('翻譯中...')}
                        </span>
                      )}
                      {t.is_final === false && (
                        <span className="h-2 w-2 rounded-full bg-amber-300 animate-ping" />
                      )}
                    </div>
                    {subtitleShowOriginal && t.original && t.translated && (
                      <div className="mt-0.5 text-xs text-slate-300/90 [text-shadow:0_1px_4px_rgba(0,0,0,0.9)]">
                        {t.original}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>
    );
  }

  const latestRemoteTranslated = [...transcripts]
    .reverse()
    .find((t) => t.speaker === 'remote' && (t.translated || t.original));
  const liveHeadline =
    latestRemoteTranslated?.translated ||
    latestRemoteTranslated?.original ||
    (isRunning
      ? tr('即時翻譯監聽中 ({0})', [loopbackMode === 'process_loopback' ? '防回音' : '標準'])
      : wsConnected
        ? tr('待機中 · 按左上 ▶ 開始會議翻譯')
        : tr('Rust 音訊引擎連線中...'));

  return (
    <div
      className="flex h-screen w-screen flex-col overflow-hidden rounded-2xl border border-white/15 bg-[#0f0f12] text-zinc-100 shadow-2xl backdrop-blur-xl"
    >
      {/* Title bar: large drag area + window controls */}
      <div className="app-drag flex h-8 shrink-0 cursor-move items-center gap-2 border-b border-white/10 bg-[#202026]/95 pl-3 pr-1.5">
        <GripHorizontal className="h-3.5 w-3.5 shrink-0 text-zinc-500" />
        <span className="flex-1 select-none truncate text-[11px] font-semibold tracking-wide text-zinc-400">
          Veloce
        </span>
        <div className="app-no-drag flex shrink-0 items-center gap-0.5">
          <Contrast className="h-3 w-3 shrink-0 text-zinc-500" />
          <input
            type="range"
            min={0.5}
            max={1}
            step={0.02}
            value={overlayOpacity}
            onChange={(e) => void setOverlayOpacity(Number(e.target.value))}
            className="mr-1 h-1 w-14 shrink-0 cursor-pointer accent-amber-400"
            title={tr('視窗透明度 {0}%', [Math.round(overlayOpacity * 100)])}
          />
          <button
            onClick={toggleSubtitleShowOriginal}
            className={`shrink-0 whitespace-nowrap rounded-full px-2 py-1 text-[10px] font-medium hover:bg-white/10 ${
              subtitleShowOriginal ? 'text-zinc-200' : 'text-zinc-500'
            }`}
            title={tr('顯示／隱藏英文原文')}
          >
            {tr('原文')}
          </button>
          <button
            onClick={() => void toggleOverlayMode()}
            className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded-full px-2 py-1 text-[10px] font-medium text-indigo-200 hover:bg-indigo-500/25"
            title={tr('切換螢幕下方電影字幕模式 (Ctrl+Shift+S)')}
          >
            <Subtitles className="h-3 w-3 shrink-0" />
            <span>{tr('字幕')}</span>
          </button>
          <button
            onClick={() => void toggleStealth()}
            className={`shrink-0 rounded-full p-1.5 transition hover:bg-white/10 ${
              stealthEnabled ? 'text-emerald-300' : 'text-amber-300'
            }`}
            title={stealthEnabled ? tr('隱私模式 ON（分享畫面時不顯示此視窗）') : tr('隱私模式 OFF')}
          >
            {stealthEnabled ? <EyeOff className="h-3.5 w-3.5" /> : <Eye className="h-3.5 w-3.5" />}
          </button>
          <button
            onClick={() => void toggleClickThrough()}
            className={`shrink-0 rounded-full p-1.5 transition hover:bg-white/10 ${
              clickThrough ? 'text-amber-300' : 'text-zinc-400 hover:text-white'
            }`}
            title={tr('滑鼠穿透鎖定 (Ctrl+Shift+P)')}
          >
            {clickThrough ? <Lock className="h-3.5 w-3.5" /> : <Unlock className="h-3.5 w-3.5" />}
          </button>
          <button
            onClick={() => void window.api.openDashboard()}
            className="shrink-0 rounded-full p-1.5 text-zinc-400 transition hover:bg-white/10 hover:text-white"
            title={tr('開啟設定與復盤主控台')}
          >
            <Settings className="h-3.5 w-3.5" />
          </button>
          <button
            onClick={() => void window.api.minimizeOverlay()}
            className="shrink-0 rounded-full p-1.5 text-zinc-400 transition hover:bg-white/10 hover:text-white"
            title={tr('最小化')}
          >
            <Minus className="h-3.5 w-3.5" />
          </button>
          <button
            onClick={() => void window.api.quitApp()}
            className="shrink-0 rounded-full p-1.5 text-zinc-400 transition hover:bg-rose-500/30 hover:text-rose-200"
            title={tr('關閉 Veloce')}
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      {/* Controls row */}
      <div className="flex items-center justify-between gap-1.5 border-b border-white/10 bg-[#18181c]/90 px-2.5 py-1.5">
        {/* Left: Compact Audio Controls + Segmented Tabs + Prompt Pill */}
        <div className="flex shrink-0 items-center gap-1.5">
          {/* Audio Capture Capsule */}
          <div className="flex shrink-0 items-center gap-0.5 rounded-full border border-white/10 bg-zinc-900/90 p-0.5">
            {!isRunning ? (
              <button
                onClick={() => void startSession()}
                disabled={!wsConnected}
                className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-indigo-600 text-white hover:bg-indigo-500 disabled:opacity-40"
                title={tr('開始會議翻譯')}
              >
                <Play className="h-3 w-3 fill-current" />
              </button>
            ) : (
              <button
                onClick={() => void stopSession()}
                className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-rose-600 text-white hover:bg-rose-500"
                title={tr('結束會議')}
              >
                <Square className="h-3 w-3 fill-current" />
              </button>
            )}
            <button
              onClick={() =>
                config &&
                void updateConfig({
                  capture_mic_enabled: !config.capture_mic_enabled,
                })
              }
              className={`inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full transition ${
                config?.capture_mic_enabled !== false
                  ? 'text-zinc-200 hover:bg-white/10'
                  : 'bg-rose-500/20 text-rose-300'
              }`}
              title={config?.capture_mic_enabled !== false ? tr('麥克風開啟中') : tr('麥克風已靜音')}
            >
              {config?.capture_mic_enabled !== false ? (
                <Mic className="h-3 w-3" />
              ) : (
                <MicOff className="h-3 w-3" />
              )}
            </button>
            <button
              onClick={() =>
                config &&
                void updateConfig({
                  capture_system_enabled: !config.capture_system_enabled,
                })
              }
              className={`inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full transition ${
                config?.capture_system_enabled !== false
                  ? 'text-emerald-300 hover:bg-white/10'
                  : 'bg-white/5 text-zinc-500'
              }`}
              title={config?.capture_system_enabled !== false ? tr('系統音擷取中') : tr('系統音已暫停')}
            >
              {config?.capture_system_enabled !== false ? (
                <Speaker className="h-3 w-3" />
              ) : (
                <VolumeX className="h-3 w-3" />
              )}
            </button>
            <button
              onClick={() => {
                if (!showAudioSources) refreshDevices();
                setShowAudioSources((v) => !v);
              }}
              className={`inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full transition ${
                showAudioSources
                  ? 'bg-indigo-500/30 text-indigo-200'
                  : 'text-zinc-400 hover:bg-white/10 hover:text-zinc-200'
              }`}
              title={tr('音源與模型設定')}
            >
              <SlidersHorizontal className="h-3 w-3" />
            </button>
          </div>

          {/* Master switch: AI reply suggestions on/off */}
          <button
            onClick={toggleAiAssist}
            className={`inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded-full border px-2 py-1 text-[11px] font-semibold transition ${
              aiAssistEnabled
                ? 'border-emerald-400/40 bg-emerald-500/15 text-emerald-200'
                : 'border-white/15 bg-zinc-900 text-zinc-500'
            }`}
            title={
              aiAssistEnabled
                ? tr('AI 輔助回應：開啟中（點擊關閉，關閉後不會產生任何回應建議）')
                : tr('AI 輔助回應：已關閉（點擊開啟）')
            }
          >
            <span
              className={`h-2 w-2 rounded-full ${aiAssistEnabled ? 'bg-emerald-400' : 'bg-zinc-600'}`}
            />
            {tr('AI 輔助')} {aiAssistEnabled ? tr('開') : tr('關')}
          </button>

          <button
            onClick={() => (sidebarOpen ? setSidebarOpen(false) : openAiPanel())}
            className={`inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded-full border px-2.5 py-1 text-[11px] font-semibold transition ${
              sidebarOpen
                ? 'border-amber-500/45 bg-amber-500/15 text-amber-300'
                : 'border-white/15 bg-zinc-900 text-zinc-300 hover:text-amber-300'
            }`}
            title={tr('展開／收合 AI 面板 (Ctrl+Space)')}
          >
            <Sparkles className="h-3 w-3 shrink-0 text-amber-300" />
            <span>{tr('AI 面板')}</span>
          </button>
        </div>
      </div>

      {/* Live Status Ticker + Quick Dubbing & Audio Meters */}
      <div className="relative z-30 border-b border-white/10 bg-[#141418] px-3 py-1.5 space-y-1.5">
        <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1 text-[11px]">
          <div className="flex min-w-0 basis-full items-center gap-2">
            <span
              className={`h-2 w-2 shrink-0 rounded-full ${
                isRunning
                  ? 'bg-amber-400 shadow-[0_0_8px_rgba(251,191,36,0.75)]'
                  : wsConnected
                    ? 'bg-emerald-400/80'
                    : 'bg-rose-400 animate-pulse'
              }`}
            />
            <span className="truncate font-medium text-zinc-200">{liveHeadline}</span>
          </div>

          <div className="flex flex-wrap items-center gap-1">
            {/* Compact Audio Activity Bars */}
            {isRunning && (
              <div className="mr-1 flex items-center gap-1.5 text-[9px] text-zinc-400">
                <span className="inline-flex items-center gap-1">
                  <span
                    className={`h-1.5 w-1.5 rounded-full ${
                      remoteVad ? 'bg-emerald-400' : 'bg-zinc-600'
                    }`}
                  />
                  <span className="h-1 w-6 overflow-hidden rounded-full bg-zinc-800">
                    <span
                      className="block h-full bg-emerald-400 transition-all duration-75"
                      style={{ width: `${Math.min(100, remoteRms * 500)}%` }}
                    />
                  </span>
                </span>
                <span className="inline-flex items-center gap-1">
                  <span
                    className={`h-1.5 w-1.5 rounded-full ${
                      userVad ? 'bg-cyan-400' : 'bg-zinc-600'
                    }`}
                  />
                  <span className="h-1 w-6 overflow-hidden rounded-full bg-zinc-800">
                    <span
                      className="block h-full bg-cyan-400 transition-all duration-75"
                      style={{ width: `${Math.min(100, userRms * 500)}%` }}
                    />
                  </span>
                </span>
              </div>
            )}

            <select
              value={config?.copilot_mode ?? 'interview'}
              onChange={(e) =>
                void updateConfig({
                  copilot_mode: e.target.value as 'interview' | 'meeting',
                })
              }
              className="shrink-0 rounded-full border border-white/10 bg-zinc-900 px-2 py-0.5 text-[10px] font-medium text-zinc-200 outline-none hover:border-white/25"
              title={tr('切換情境：模擬面試練習 / 商務會議')}
            >
              <option value="interview">{tr('面試練習')}</option>
              <option value="meeting">{tr('會議')}</option>
            </select>

            <button
              onClick={() =>
                config &&
                void updateConfig({
                  multi_speaker_enabled: !config.multi_speaker_enabled,
                })
              }
              className={`inline-flex shrink-0 items-center gap-0.5 whitespace-nowrap rounded-full border px-2 py-0.5 text-[10px] font-medium transition ${
                config?.multi_speaker_enabled
                  ? 'border-emerald-400/35 bg-emerald-500/15 text-emerald-200'
                  : 'border-white/15 bg-zinc-900 text-zinc-200 hover:border-white/30'
              }`}
              title={
                config?.multi_speaker_enabled
                  ? tr('多人辨識模式（點擊可鎖定為單一講者，適合演講/影片/1對1面試）')
                  : tr('單一講者鎖定模式（遠端固定為講者 A，不拆分講者）')
              }
            >
              {config?.multi_speaker_enabled ? (
                <>
                  <Users className="h-2.5 w-2.5 shrink-0" />
                  <span>{tr('多人')}</span>
                </>
              ) : (
                <>
                  <User className="h-2.5 w-2.5 shrink-0" />
                  <span>{tr('單人')}</span>
                </>
              )}
            </button>

            {aiAssistEnabled && (<button
              onClick={() =>
                config &&
                void updateConfig({
                  auto_copilot_on_question: !config.auto_copilot_on_question,
                })
              }
              className={`inline-flex shrink-0 items-center gap-0.5 whitespace-nowrap rounded-full border px-2 py-0.5 text-[10px] font-medium transition ${
                config?.auto_copilot_on_question
                  ? 'border-amber-400/40 bg-amber-500/15 text-amber-200'
                  : 'border-white/10 bg-white/5 text-zinc-400 hover:text-zinc-200'
              }`}
              title={tr('偵測到對方提問或異議時，自動預先生成提詞建議')}
            >
              <Zap className="h-2.5 w-2.5 shrink-0" />
              <span>{tr('自動提詞')}</span>
            </button>)}

            <button
              onClick={() =>
                config &&
                void updateConfig({
                  outgoing_dubbing_enabled: !config.outgoing_dubbing_enabled,
                })
              }
              className={`inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded-full border px-2 py-0.5 text-[10px] font-medium transition ${
                config?.outgoing_dubbing_enabled
                  ? 'border-cyan-400/40 bg-cyan-500/15 text-cyan-200'
                  : 'border-white/10 bg-white/5 text-zinc-400 hover:text-zinc-200'
              }`}
              title={tr('即時翻譯並輸出至虛擬麥克風 (Ctrl+Shift+D)')}
            >
              <Volume2 className="h-2.5 w-2.5 shrink-0" />
              <span>{tr('代發聲')}</span>
            </button>
            <button
              onClick={() =>
                config &&
                void updateConfig({
                  incoming_dubbing_enabled: !config.incoming_dubbing_enabled,
                })
              }
              className={`inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded-full border px-2 py-0.5 text-[10px] font-medium transition ${
                config?.incoming_dubbing_enabled
                  ? 'border-violet-400/40 bg-violet-500/15 text-violet-200'
                  : 'border-white/10 bg-white/5 text-zinc-400 hover:text-zinc-200'
              }`}
              title={tr('對方語音合成中文播到耳機 (Ctrl+Shift+L)')}
            >
              <Ear className="h-2.5 w-2.5 shrink-0" />
              <span>{tr('耳機口譯')}</span>
            </button>
            {config?.outgoing_dubbing_enabled && config?.ptt_mode && (
              <button
                onMouseDown={() => setPtt(true)}
                onMouseUp={() => setPtt(false)}
                onMouseLeave={() => pttActive && setPtt(false)}
                className={`inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded-full px-2 py-0.5 text-[10px] font-semibold ${
                  pttActive
                    ? 'bg-emerald-500 text-zinc-950'
                    : 'border border-white/15 bg-zinc-800 text-zinc-200'
                }`}
              >
                {pttActive ? tr('發聲中') : tr('按住說')}
              </button>
            )}
          </div>
        </div>

        {/* Inline Expandable Audio Source & Opacity Drawer */}
        {showAudioSources && config && (
          <div className="absolute inset-x-2 top-full z-30 mt-1 max-h-[70vh] space-y-2 overflow-y-auto rounded-xl border border-white/15 bg-zinc-950 p-2.5 text-[11px] shadow-2xl">
            <div className="flex items-center justify-between text-zinc-300">
              <span className="font-semibold">{tr('音源與模型設定')}</span>
              <div className="flex items-center gap-2">
                <button
                  onClick={refreshDevices}
                  className="inline-flex items-center gap-1 text-[10px] text-amber-300 hover:text-amber-200"
                >
                  <RefreshCw className="h-3 w-3" />
                  {tr('重掃裝置')}
                </button>
                <button
                  onClick={() => setShowAudioSources(false)}
                  className="rounded-full p-0.5 text-zinc-400 hover:bg-white/10 hover:text-white"
                  title={tr('關閉')}
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <div>
                <label className="mb-1 block text-[10px] text-zinc-400">
                  {tr('系統聲音輸入源 (對方發言)')}
                </label>
                <select
                  value={config.system_audio_source ?? ''}
                  onChange={(e) =>
                    void updateConfig({
                      system_audio_source: e.target.value || null,
                    })
                  }
                  className="w-full rounded-lg border border-white/15 bg-zinc-900 px-2 py-1 text-[11px] text-zinc-100"
                >
                  <option value="">{tr('WASAPI Process Loopback (排除自身防回音)')}</option>
                  {outputs
                    .filter((d) => !d.is_virtual_cable)
                    .map((d) => (
                      <option key={d.name} value={`device:${d.name}`}>
                        {tr('播放裝置：')}{d.name}
                      </option>
                    ))}
                </select>
              </div>
              <div>
                <label className="mb-1 block text-[10px] text-zinc-400">
                  {tr('麥克風輸入源 (我方語音)')}
                </label>
                <select
                  value={config.mic_device ?? ''}
                  onChange={(e) =>
                    void updateConfig({
                      mic_device: e.target.value || null,
                    })
                  }
                  className="w-full rounded-lg border border-white/15 bg-zinc-900 px-2 py-1 text-[11px] text-zinc-100"
                >
                  <option value="">{tr('系統預設麥克風')}</option>
                  {inputs.map((d) => (
                    <option key={d.name} value={d.name}>
                      {d.name} {d.is_default ? tr('(預設)') : ''}
                    </option>
                  ))}
                </select>
              </div>
            </div>
            {config.llm_provider === 'gemini' && (
              <div>
                <label className="mb-1 block text-[10px] text-zinc-400">
                  {tr('即時口譯與 AI 回應模型（零思考延遲）')}
                </label>
                <select
                  value={config.gemini_model}
                  onChange={(e) =>
                    void updateConfig({
                      gemini_model: e.target.value,
                    })
                  }
                  className="w-full rounded-lg border border-white/15 bg-zinc-900 px-2 py-1 text-[11px] text-zinc-100"
                >
                  <option value="gemini-2.5-flash">
                    {tr('Gemini 2.5 Flash（高精準語意修正 · 推薦）')}
                  </option>
                  <option value="gemini-2.0-flash">{tr('Gemini 2.0 Flash（穩定高速）')}</option>
                  <option value="gemini-2.5-flash-lite">{tr('Gemini 2.5 Flash-Lite（輕量）')}</option>
                </select>
              </div>
            )}
          </div>
        )}

        {!hasAnyKey && (
          <div className="flex items-center justify-between rounded-lg border border-amber-500/30 bg-amber-500/10 px-2.5 py-1 text-[11px] text-amber-200">
            <span>{tr('尚未設定 API Key，請先填入 Gemini API Key 開始使用。')}</span>
            <button
              onClick={() => void window.api.openDashboard()}
              className="rounded bg-amber-500/25 px-2 py-0.5 font-semibold hover:bg-amber-500/40"
            >
              {tr('前往設定')}
            </button>
          </div>
        )}

        {statusMessage &&
          !statusMessage.startsWith('Session started') &&
          !statusMessage.startsWith('Session stopped') && (
            <div className="truncate text-[10px] text-amber-300/90">{statusMessage}</div>
          )}
        {dubbingStatus && dubbingStatus.state !== 'idle' && (
          <div className="truncate text-[10px] text-cyan-300">
            [{dubbingStatus.direction === 'outgoing' ? tr('代為發聲') : tr('耳機口譯')} ·{' '}
            {dubbingStatus.state}] {dubbingStatus.text}
          </div>
        )}
      </div>

      {/* Main area: translation feed (primary) + AI sidebar / strip overlaying it */}
      <div className="relative flex min-h-[150px] flex-1 flex-row overflow-hidden">
        <div className="relative flex min-w-0 flex-1 flex-col">
        <div
          ref={feedContainerRef}
          onScroll={handleFeedScroll}
          className="flex-1 overflow-y-auto px-4 py-3"
        >
          {transcripts.length === 0 ? (
            <div className="flex h-full flex-col items-center justify-center space-y-1.5 text-center text-xs text-zinc-500">
              <p>{tr('按下左上角 ▶ 開始會議翻譯，譯文會大字顯示在這裡。')}</p>
              <p className="text-[11px] text-zinc-600">
                {tr('Ctrl+Space 展開 AI 面板 · Ctrl+Enter 回應最新問題 · Ctrl+Shift+S 字幕模式')}
              </p>
            </div>
          ) : (
            <div className="space-y-3.5">
              {transcripts.map((t, i) => {
                const style = getSpeakerStyle(t.speaker, t.speaker_label);
                const isRemote = t.speaker === 'remote';
                const draft = t.is_final === false;
                const isLatest = t.id === lastFinalId;
                const fromEnd = transcripts.length - 1 - i;
                const fade = isLatest || draft ? 1 : Math.max(0.5, 1 - fromEnd * 0.12);
                const timeStr = formatTimeHHMM(t.timestamp_ms);
                const canAsk =
                  aiAssistEnabled &&
                  isRemote &&
                  (t.intent === 'question' || t.intent === 'objection');
                return (
                  <div
                    key={t.id}
                    data-tid={t.id}
                    style={{ opacity: fade }}
                    className={`border-l-[3px] pl-3 transition-opacity ${
                      isLatest
                        ? 'border-amber-400'
                        : isRemote
                          ? 'border-transparent'
                          : 'border-sky-500/50'
                    }`}
                  >
                    <div className="mb-0.5 flex items-center gap-1.5 text-[10.5px] text-zinc-500">
                      <span className={`font-medium ${style.badgeClass}`}>{style.label}</span>
                      {timeStr && <span>{timeStr}</span>}
                      {draft && (
                        <span className="inline-flex items-center gap-1 text-amber-300/80">
                          <span className="h-1.5 w-1.5 animate-ping rounded-full bg-amber-400" />
                          {tr('翻譯中')}
                        </span>
                      )}
                      {canAsk && (
                        <button
                          onClick={() => askReplyFor(t)}
                          className={`ml-auto inline-flex items-center gap-0.5 rounded-full border px-1.5 py-0.5 text-[10px] font-semibold transition ${
                            t.intent === 'objection'
                              ? 'border-rose-400/40 bg-rose-500/15 text-rose-300 hover:bg-rose-500/30'
                              : 'border-amber-400/40 bg-amber-500/15 text-amber-300 hover:bg-amber-500/30'
                          }`}
                          title={tr('在 AI 面板生成回應建議')}
                        >
                          {t.intent === 'objection' ? tr('⚠️ 顧慮') : tr('❓ 提問')}
                        </button>
                      )}
                    </div>
                    {t.translated ? (
                      <div
                        className={`font-semibold leading-relaxed ${
                          isLatest ? 'text-[18px] text-white' : 'text-[15px] text-amber-50'
                        } ${draft ? 'italic text-amber-50/60' : ''}`}
                      >
                        {t.translated}
                      </div>
                    ) : draft ? (
                      <div className="text-xs italic text-amber-300/70">{tr('即時口譯生成中...')}</div>
                    ) : null}
                    {subtitleShowOriginal && t.original ? (
                      <div className="mt-0.5 text-[11.5px] leading-snug text-zinc-500">
                        {t.original}
                      </div>
                    ) : null}
                  </div>
                );
              })}
            </div>
          )}
          <div ref={feedEndRef} />
          {userScrolledUp && transcripts.length > 0 && (
            <div className="pointer-events-none sticky bottom-1 flex justify-center">
              <button
                onClick={scrollToLatest}
                className="pointer-events-auto inline-flex items-center gap-1 rounded-full border border-amber-400/45 bg-zinc-950/90 px-3 py-1 text-[11px] font-semibold text-amber-300 shadow-lg backdrop-blur hover:bg-zinc-900"
              >
                <ArrowDown className="h-3 w-3" />
                {tr('回到最新翻譯')}
              </button>
            </div>
          )}
        </div>

        {/* Collapsed strip */}
        {!sidebarOpen && (
          <button
            onClick={() => openAiPanel()}
            className="m-2 flex shrink-0 items-center gap-2 rounded-xl border border-white/15 bg-[#17171b] px-3 py-2 text-left text-[12px] hover:border-white/30"
            title={tr('展開 AI 面板 (Ctrl+Space)')}
          >
            <Sparkles className="h-3.5 w-3.5 shrink-0 text-amber-300" />
            <span className="min-w-0 flex-1 truncate text-zinc-200">{stripText}</span>
            <ChevronLeft className="h-3.5 w-3.5 shrink-0 text-zinc-400" />
          </button>
        )}
        </div>

        {/* AI panel: always on the right; opening it widens the window instead of covering text */}
        {sidebarOpen && (
          <div className="flex w-[330px] shrink-0 flex-col border-l border-white/15 bg-[#121216]">
            <div className="flex shrink-0 items-center gap-1 border-b border-white/10 px-2 py-1.5">
              <div className="flex items-center rounded-full border border-white/10 bg-zinc-900/90 p-0.5 text-[11px]">
                {aiTabs.map((tab) => {
                  const active = aiTab === tab.id;
                  return (
                    <button
                      key={tab.id}
                      onClick={() => setActiveOverlayTab(tab.id)}
                      className={`whitespace-nowrap rounded-full px-2.5 py-0.5 transition ${
                        active
                          ? 'bg-white font-semibold text-zinc-950'
                          : 'text-zinc-400 hover:text-zinc-100'
                      }`}
                    >
                      {tab.label}
                    </button>
                  );
                })}
              </div>
              <span className="flex-1" />
              <button
                onClick={() => setSidebarOpen(false)}
                className="rounded-full p-1 text-zinc-400 hover:bg-white/10 hover:text-white"
                title={tr('收合 (Ctrl+Space)')}
              >
                <ChevronRight className="h-4 w-4" />
              </button>
            </div>

            <div className="min-h-0 flex-1 overflow-y-auto px-3 py-2.5">
              {aiTab === 'live' && (
                <div className="space-y-2.5">
                  {replyError ? (
                    <div className="text-xs text-rose-300">{replyError}</div>
                  ) : !replyText && !replyStreaming ? (
                    <div className="space-y-2 py-1 text-xs text-zinc-400">
                      <p>
                        {tr('點翻譯句旁的 ❓ 或按 Ctrl+Enter，就會針對最新的問題生成回應建議。')}
                      </p>
                      <button
                        onClick={() => void triggerReply({ action: 'reply', stance: selectedStance })}
                        disabled={!aiAssistEnabled}
                        className="rounded-full bg-amber-500/20 px-3 py-1 text-[11px] font-semibold text-amber-300 hover:bg-amber-500/30 disabled:opacity-40"
                      >
                        {tr('針對最新對話生成建議')}
                      </button>
                    </div>
                  ) : (
                    <>
                      {parsedReply.points.length > 0 && (
                        <div className="flex flex-wrap items-center gap-1">
                          {parsedReply.points.map((pt, idx) => (
                            <span
                              key={idx}
                              className="inline-flex items-center rounded-md border border-amber-400/30 bg-amber-500/12 px-2 py-0.5 text-[11px] font-semibold text-amber-200"
                            >
                              • {pt}
                            </span>
                          ))}
                        </div>
                      )}
                      {parsedReply.en ? (
                        <div className="text-[15.5px] font-bold leading-snug tracking-tight text-white">
                          {parsedReply.en}
                          {replyStreaming && !parsedReply.zh && (
                            <span className="ml-1 inline-block h-3.5 w-1.5 animate-pulse bg-amber-300 align-middle" />
                          )}
                        </div>
                      ) : replyStreaming ? (
                        <div className="flex items-center gap-1.5 text-xs text-zinc-400">
                          <span className="h-1.5 w-1.5 animate-ping rounded-full bg-amber-400" />
                          {tr('AI 正在提煉回應...')}
                        </div>
                      ) : null}
                      {parsedReply.zh && (
                        <div className="text-[12px] font-medium leading-relaxed text-zinc-300/90">
                          {parsedReply.zh}
                        </div>
                      )}
                      <div className="flex items-center gap-1.5 pt-0.5">
                        <button
                          onClick={() => void handleCopyReply()}
                          className="inline-flex items-center gap-1 rounded-full border border-white/10 bg-white/5 px-2.5 py-1 text-[11px] text-zinc-200 hover:bg-white/10"
                          title={tr('複製英文稿 (Ctrl+Shift+C)')}
                        >
                          {copied ? (
                            <Check className="h-3 w-3 text-emerald-400" />
                          ) : (
                            <Copy className="h-3 w-3" />
                          )}
                          {copied ? tr('已複製') : tr('複製')}
                        </button>
                        <button
                          onClick={() => speakTest('outgoing', parsedReply.en || replyText)}
                          className="inline-flex items-center gap-1 rounded-full border border-white/10 bg-white/5 px-2.5 py-1 text-[11px] text-cyan-300 hover:bg-cyan-500/20"
                          title={tr('由 AI 唸出並送至虛擬麥克風')}
                        >
                          <Volume2 className="h-3 w-3" />
                          {tr('朗讀')}
                        </button>
                        <button
                          onClick={() =>
                            void triggerReply({ ...(lastReplyParams ?? {}), stance: selectedStance })
                          }
                          disabled={replyStreaming}
                          className="inline-flex items-center gap-1 rounded-full border border-white/10 bg-white/5 px-2.5 py-1 text-[11px] text-zinc-200 hover:bg-white/10 disabled:opacity-40"
                        >
                          <RefreshCw className={`h-3 w-3 ${replyStreaming ? 'animate-spin' : ''}`} />
                          {tr('重新生成')}
                        </button>
                      </div>
                      {(parsedReply.next || replyRagSnippets.length > 0) && (
                        <div className="rounded-xl border border-white/10 bg-white/[0.025]">
                          <button
                            onClick={() => setNextExpanded((v) => !v)}
                            className="flex w-full items-center justify-center gap-1 py-1.5 text-[11px] font-medium text-zinc-400 hover:text-zinc-200"
                          >
                            <span>{tr('下一步')}</span>
                            {nextExpanded ? (
                              <ChevronUp className="h-3.5 w-3.5" />
                            ) : (
                              <ChevronDown className="h-3.5 w-3.5" />
                            )}
                          </button>
                          {nextExpanded && (
                            <div className="space-y-1.5 px-3 pb-2.5 text-[11.5px] leading-relaxed text-zinc-300">
                              {replyRagSnippets.length > 0 && (
                                <div className="flex flex-wrap gap-1">
                                  {replyRagSnippets.map((s, i) => (
                                    <span
                                      key={i}
                                      className="rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] text-amber-200"
                                    >
                                      RAG: {s.document_name}
                                    </span>
                                  ))}
                                </div>
                              )}
                              {parsedReply.next && (
                                <div className="whitespace-pre-wrap">{parsedReply.next}</div>
                              )}
                            </div>
                          )}
                        </div>
                      )}
                    </>
                  )}
                  {aiAssistEnabled && (
                    <div className="flex flex-wrap items-center gap-1.5 pt-1">
                      {STANCE_OPTIONS.map((stance) => {
                        const active = selectedStance === stance.id;
                        return (
                          <button
                            key={stance.id}
                            onClick={() =>
                              void triggerReply({
                                action: lastReplyParams?.action ?? 'reply',
                                stance: active ? null : stance.id,
                                customQuestion: lastReplyParams?.customQuestion,
                                targetUtterance: lastReplyParams?.targetUtterance,
                              })
                            }
                            disabled={replyStreaming}
                            className={`shrink-0 whitespace-nowrap rounded-full border px-2.5 py-0.5 text-[11px] font-medium transition ${
                              active
                                ? 'border-amber-400/50 bg-amber-500/20 text-amber-200'
                                : 'border-white/12 bg-[#1a1a1f] text-zinc-300 hover:border-white/25'
                            } disabled:opacity-50`}
                          >
                            {tr(stance.label)}
                          </button>
                        );
                      })}
                    </div>
                  )}
                </div>
              )}

              {aiTab === 'summary' && (
                <div className="space-y-2.5">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                      <span className="text-xs font-semibold text-zinc-200">{tr('會議重點')}</span>
                      {liveSummaryUpdatedAt && (
                        <span className="rounded-full bg-emerald-500/15 px-2 py-0.5 text-[10px] text-emerald-300">
                          {formatTimeHHMM(liveSummaryUpdatedAt)}
                        </span>
                      )}
                    </div>
                    <button
                      onClick={() => void triggerSummary()}
                      disabled={summaryStreaming}
                      className="inline-flex items-center gap-1 rounded-full border border-white/15 bg-zinc-900 px-2.5 py-1 text-[11px] font-medium text-zinc-200 hover:bg-zinc-800 disabled:opacity-50"
                    >
                      <RefreshCw className={`h-3 w-3 ${summaryStreaming ? 'animate-spin' : ''}`} />
                      {summaryStreaming ? tr('整理中...') : tr('立即刷新')}
                    </button>
                  </div>
                  {liveGlossary.length > 0 && (
                    <div className="flex flex-wrap items-center gap-1">
                      {liveGlossary.map((term) => (
                        <span
                          key={term}
                          className="rounded-md border border-indigo-400/25 bg-indigo-500/10 px-1.5 py-0.5 text-[10px] font-medium text-indigo-200"
                        >
                          {term}
                        </span>
                      ))}
                    </div>
                  )}
                  <div className="text-[13px] leading-relaxed text-zinc-200">
                    {summaryError ? (
                      <div className="text-rose-300">{summaryError}</div>
                    ) : summaryText ? (
                      <div className="whitespace-pre-wrap">{summaryText}</div>
                    ) : (
                      <div className="text-xs text-zinc-500">
                        {tr('會議進行中每累積幾句對話，背景會自動整理決定事項、待辦與問題；也可按「立即刷新」。')}
                      </div>
                    )}
                  </div>
                </div>
              )}

              {aiTab === 'ask' && (
                <div className="space-y-3">
                  {qaItems.length === 0 ? (
                    <div className="space-y-1 py-4 text-center text-xs text-zinc-500">
                      <p>{tr('在下方輸入問題，例如「他剛剛說的價格是多少？」')}</p>
                      <p className="text-[11px] text-zinc-600">
                        {tr('AI 會結合即時對話脈絡與你的知識庫 (RAG) 回答。')}
                      </p>
                    </div>
                  ) : (
                    qaItems.map((item) => (
                      <div key={item.id} className="space-y-1.5">
                        <div className="flex justify-end">
                          <div className="max-w-[88%] rounded-2xl border border-amber-500/30 bg-amber-500/10 px-3 py-1.5 text-xs font-medium text-amber-100">
                            {item.question}
                          </div>
                        </div>
                        <div className="rounded-2xl border border-white/10 bg-[#1a1a1f]/90 p-3 text-[13px] leading-relaxed text-zinc-200">
                          {item.ragSnippets.length > 0 && (
                            <div className="mb-1.5 flex flex-wrap gap-1">
                              {item.ragSnippets.map((s, i) => (
                                <span
                                  key={i}
                                  className="rounded bg-white/10 px-1.5 py-0.5 text-[10px] text-zinc-300"
                                >
                                  RAG: {s.document_name}
                                </span>
                              ))}
                            </div>
                          )}
                          {item.error ? (
                            <div className="text-rose-300">{item.error}</div>
                          ) : item.answer ? (
                            <div className="whitespace-pre-wrap">{item.answer}</div>
                          ) : (
                            <div className="text-xs italic text-zinc-400">{tr('思考回答中...')}</div>
                          )}
                        </div>
                      </div>
                    ))
                  )}
                </div>
              )}
            </div>

            {/* Input: ask AI / convert Chinese into spoken English */}
            {aiTab !== 'summary' && (
              <div className="shrink-0 border-t border-white/10 px-2.5 py-2">
                <div className="flex items-center gap-1.5 rounded-2xl border border-white/15 bg-[#1b1b20] px-2.5 py-1 focus-within:border-white/30">
                  <input
                    type="text"
                    value={inputText}
                    onChange={(e) => setInputText(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' && !e.ctrlKey) {
                        e.preventDefault();
                        handlePromptSubmit();
                      }
                    }}
                    placeholder={
                      inputMode === 'ask' ? tr('問 AI 任何問題...') : tr('輸入中文，轉成道地英文...')
                    }
                    className="min-w-0 flex-1 bg-transparent text-xs text-zinc-100 placeholder:text-zinc-500 focus:outline-none"
                  />
                  <div className="flex shrink-0 items-center rounded-full border border-white/10 bg-zinc-950 p-0.5 text-[10.5px]">
                    <button
                      onClick={() => {
                        setInputMode('ask');
                        setActiveOverlayTab('ask');
                      }}
                      className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 ${
                        inputMode === 'ask' ? 'bg-zinc-800 font-semibold text-white' : 'text-zinc-400'
                      }`}
                    >
                      <HelpCircle className="h-3 w-3" />
                      {tr('提問')}
                    </button>
                    <button
                      onClick={() => {
                        setInputMode('translate');
                        setActiveOverlayTab('live');
                      }}
                      className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 ${
                        inputMode === 'translate'
                          ? 'bg-zinc-800 font-semibold text-white'
                          : 'text-zinc-400'
                      }`}
                    >
                      <Languages className="h-3 w-3" />
                      {tr('翻譯')}
                    </button>
                  </div>
                  <button
                    onClick={handlePromptSubmit}
                    className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-white/10 text-zinc-200 hover:bg-white/20"
                    title={tr('送出')}
                  >
                    <ArrowUp className="h-3.5 w-3.5" />
                  </button>
                </div>
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
};
