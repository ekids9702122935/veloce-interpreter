import React, { useEffect, useState } from 'react';
import {
  Activity,
  BookOpen,
  CheckCircle2,
  Cpu,
  Download,
  ExternalLink,
  FileText,
  History,
  Home,
  Power,
  Mic,
  RefreshCw,
  Search,
  Sparkles,
  Trash2,
  Upload,
  Volume2,
  AlertTriangle,
} from 'lucide-react';
import { useAppStore } from '../store/useAppStore';
import { UsagePanel } from './UsagePanel';
import { HomePanel } from './HomePanel';
import { DubbingPanel, sampleSentence } from './DubbingPanel';
import {
  getSpeakerStyle,
  INPUT_LANGUAGE_OPTIONS,
  TARGET_LANGUAGE_OPTIONS,
  type MeetingDetails,
  type MeetingRecord,
  type RagDocumentInfo,
  type RagSnippet,
} from '../types';
import { t as tr, getLang, setLang, dateLocale, UI_LANGUAGES, type UiLang } from '../i18n';
import { EXPORT_KEYS } from '../i18n/engineMessages';

type TabKey = 'home' | 'api' | 'audio' | 'rag' | 'history';

const TestResult: React.FC<{ status?: { ok: boolean; message: string; pending?: boolean } }> = ({
  status,
}) =>
  status ? (
    <div
      className={`whitespace-pre-line text-xs ${
        status.pending ? 'text-slate-400' : status.ok ? 'text-emerald-300' : 'text-rose-300'
      }`}
    >
      {status.message}
    </div>
  ) : null;

export const DashboardApp: React.FC = () => {
  const {
    wsConnected,
    config,
    inputs,
    outputs,
    vbCableDetected,
    vbCableName,
    remoteRms,
    userRms,
    remoteVad,
    userVad,
    providerTests,
    dubbingStatus,
    updateConfig,
    refreshDevices,
    testProvider,
    speakTest,
    requestReview,
  } = useAppStore();

  const [tab, setTab] = useState<TabKey>('home');
  const [savedNotice, setSavedNotice] = useState<string | null>(null);

  // RAG state
  const [ragDocs, setRagDocs] = useState<RagDocumentInfo[]>([]);
  const [ragPasteName, setRagPasteName] = useState('');
  const [ragPasteText, setRagPasteText] = useState('');
  const [ragQuery, setRagQuery] = useState('');
  const [ragResults, setRagResults] = useState<RagSnippet[]>([]);
  const [ragBusy, setRagBusy] = useState(false);

  // History & Review state
  const [meetings, setMeetings] = useState<MeetingRecord[]>([]);
  const [selectedMeeting, setSelectedMeeting] = useState<MeetingDetails | null>(null);
  const [reviewLoading, setReviewLoading] = useState(false);
  const [reviewError, setReviewError] = useState<string | null>(null);

  const loadRag = async () => {
    setRagDocs(await window.api.listRagDocuments());
  };

  const loadMeetings = async () => {
    const list = await window.api.listMeetings();
    setMeetings(list);
    if (list.length > 0 && !selectedMeeting) {
      setSelectedMeeting(await window.api.getMeetingDetails(list[0].id));
    }
  };

  useEffect(() => {
    void loadRag();
    void loadMeetings();
  }, [tab]);

  const openTab = async (next: TabKey, meetingId?: string | null) => {
    setTab(next);
    if (next === 'history' && meetingId) {
      setSelectedMeeting(await window.api.getMeetingDetails(meetingId));
    }
  };

  // After a session ends the main process sends us back here, pointing at the finished record.
  useEffect(
    () =>
      window.api.onNavigate((p) => {
        void openTab(p.tab as TabKey, p.meetingId);
      }),
    [],
  );

  if (!config) {
    return (
      <div className="flex h-screen items-center justify-center bg-obsidian text-slate-300">
        {tr('載入設定中...')}
      </div>
    );
  }

  const handleSavePatch = async (patch: Parameters<typeof updateConfig>[0]) => {
    await updateConfig(patch);
    setSavedNotice(tr('設定已加密儲存並同步至音訊引擎'));
    setTimeout(() => setSavedNotice(null), 2000);
  };

  const handleApplyGeminiAllInOne = async () => {
    await handleSavePatch({
      asr_provider: 'gemini_live',
      llm_provider: 'gemini',
      tts_provider: 'gemini',
    });
    testProvider('gemini');
  };

  const handleIngestFiles = async () => {
    setRagBusy(true);
    try {
      await window.api.pickAndIngestRagFiles();
      await loadRag();
    } finally {
      setRagBusy(false);
    }
  };

  const handleIngestPaste = async () => {
    if (!ragPasteName.trim() || !ragPasteText.trim()) return;
    setRagBusy(true);
    try {
      await window.api.ingestRagText(ragPasteName.trim(), ragPasteText.trim());
      setRagPasteName('');
      setRagPasteText('');
      await loadRag();
    } finally {
      setRagBusy(false);
    }
  };

  const handleGenerateReview = async () => {
    if (!selectedMeeting) return;
    setReviewLoading(true);
    setReviewError(null);
    try {
      await requestReview(
        selectedMeeting.meeting.id,
        selectedMeeting.utterances,
      );
      setSelectedMeeting(
        await window.api.getMeetingDetails(selectedMeeting.meeting.id),
      );
      await loadMeetings();
    } catch (err) {
      setReviewError(err instanceof Error ? err.message : String(err));
    } finally {
      setReviewLoading(false);
    }
  };

  return (
    <div className="flex h-screen bg-obsidian text-slate-100">
      {/* Sidebar */}
      <aside className="flex w-64 flex-col border-r border-white/10 bg-slate-950/70 p-4">
        <div className="mb-6">
          <div className="flex items-center gap-2 text-sm font-bold text-white">
            <Sparkles className="h-4 w-4 text-indigo-400" />
            Veloce
          </div>
          <div className="mt-1 flex items-center gap-1.5 text-[11px] text-slate-400">
            <span
              className={`h-2 w-2 rounded-full ${
                wsConnected ? 'bg-emerald-400' : 'bg-rose-400'
              }`}
            />
            {tr('Rust 引擎：')}{wsConnected ? tr('已連線') : tr('連線中')}
          </div>
          <label className="mt-3 block text-[11px] text-slate-400">
            {tr('介面語言')}
            <select
              value={getLang()}
              onChange={(e) => setLang(e.target.value as UiLang)}
              className="mt-1 w-full rounded-lg border border-white/15 bg-slate-950 px-2 py-1.5 text-xs text-slate-100"
            >
              {UI_LANGUAGES.map((l) => (
                <option key={l.code} value={l.code}>
                  {l.label}
                </option>
              ))}
            </select>
          </label>
        </div>

        <nav className="flex-1 space-y-1">
          {[
            { id: 'home', label: tr('主頁 · 規劃'), icon: Home },
            { id: 'api', label: tr('API 與模型設定'), icon: Cpu },
            { id: 'audio', label: tr('音訊與 VB-CABLE 精靈'), icon: Mic },
            { id: 'rag', label: tr('知識庫 (本地 RAG)'), icon: BookOpen },
            { id: 'history', label: tr('會議紀錄與口說復盤'), icon: History },
          ].map((item) => {
            const Icon = item.icon;
            const active = tab === item.id;
            return (
              <button
                key={item.id}
                onClick={() => setTab(item.id as TabKey)}
                className={`flex w-full items-center gap-2.5 rounded-xl px-3 py-2.5 text-left text-xs font-medium transition ${
                  active
                    ? 'bg-indigo-600/20 text-indigo-300 border border-indigo-500/30'
                    : 'text-slate-400 hover:bg-white/5 hover:text-slate-200'
                }`}
              >
                <Icon className="h-4 w-4" />
                {item.label}
              </button>
            );
          })}
        </nav>

        <div className="space-y-2">
          <button
            onClick={() => void window.api.quitApp()}
            className="flex w-full items-center justify-center gap-1.5 rounded-xl border border-white/10 bg-white/5 px-3 py-2 text-xs font-medium text-slate-300 hover:bg-rose-500/15 hover:text-rose-200"
          >
            <Power className="h-3.5 w-3.5" />
            {tr('結束程式')}
          </button>
          <div className="rounded-xl border border-white/10 bg-slate-900/60 p-3 text-[11px] text-slate-400 space-y-1">
            <div className="font-semibold text-slate-200">{tr('全域快捷鍵')}</div>
            <div>{tr('Ctrl+Shift+S：電影字幕 / 面板切換')}</div>
            <div>{tr('Ctrl+Shift+H：顯示/隱藏懸浮窗')}</div>
            <div>{tr('Ctrl+Shift+Space：AI 回答建議')}</div>
            <div>{tr('Ctrl+Space：展開/收合 AI 面板')}</div>
            <div>{tr('Ctrl+Enter：回應最新問題')}</div>
            <div>{tr('Ctrl+Shift+D：開關代為發聲')}</div>
            <div>{tr('Ctrl+Shift+L：開關耳機口譯')}</div>
          </div>
        </div>
      </aside>

      {/* Main Content */}
      <main className="flex-1 overflow-y-auto p-6">
        {savedNotice && (
          <div className="mb-4 flex items-center gap-2 rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-4 py-2 text-xs text-emerald-300">
            <CheckCircle2 className="h-4 w-4" />
            {savedNotice}
          </div>
        )}

        {/* TAB 1: API & PROVIDERS */}
        {tab === 'home' && <HomePanel onOpenTab={(next, mid) => void openTab(next, mid)} />}

        {tab === 'api' && (
          <div className="mx-auto max-w-4xl space-y-6">
            <div>
              <h1 className="text-xl font-bold">{tr('API 與多模型引擎設定')}</h1>
              <p className="mt-1 text-xs text-slate-400">
                {tr('所有 API Key 均透過 Windows DPAPI (`safeStorage`) 加密保存於本機，絕不經過第三方中繼伺服器。')}
              </p>
            </div>

            <UsagePanel />

            {/* Highlighted Gemini Quick Start Card */}
            <div className="rounded-2xl border border-indigo-500/40 bg-gradient-to-br from-indigo-950/60 to-slate-900/90 p-5 space-y-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div>
                  <span className="rounded-full bg-indigo-500/20 px-2.5 py-0.5 text-[10px] font-semibold text-indigo-300">
                    {tr('快速開始推薦')}
                  </span>
                  <h2 className="mt-1 text-base font-bold text-white">
                    {tr('Gemini API 一鍵全功能測試（語音辨識 + 翻譯 + AI 建議 + RAG + 語音輸出）')}
                  </h2>
                </div>
                <button
                  onClick={() => void handleApplyGeminiAllInOne()}
                  className="rounded-xl bg-indigo-600 px-4 py-2 text-xs font-semibold text-white hover:bg-indigo-500"
                >
                  {tr('全部切換為 Gemini 並測試連線')}
                </button>
              </div>

              <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
                <div>
                  <label className="mb-1 block text-[11px] text-slate-300">
                    Gemini API Key (AIza...)
                  </label>
                  <input
                    type="password"
                    value={config.gemini_api_key}
                    onChange={(e) =>
                      void handleSavePatch({ gemini_api_key: e.target.value })
                    }
                    placeholder={tr('貼上 Google AI Studio Gemini API Key')}
                    className="w-full rounded-xl border border-white/15 bg-slate-950/80 px-3 py-2 text-xs text-white focus:border-indigo-400 focus:outline-none"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-300">
                    {tr('Gemini Live 即時串流聽寫模型')}
                  </label>
                  <select
                    value={config.gemini_live_model}
                    onChange={(e) =>
                      void handleSavePatch({ gemini_live_model: e.target.value })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950/80 px-3 py-2 text-xs text-white focus:border-indigo-400 focus:outline-none"
                  >
                    <option value="gemini-2.5-flash-native-audio-preview-12-2025">
                      {tr('Gemini 2.5 Flash Native Audio Live（最新極速串流 · 推薦）')}
                    </option>
                    <option value="gemini-2.5-flash-native-audio-preview-09-2025">
                      {tr('Gemini 2.5 Flash Native Audio Live（09-2025 備援）')}
                    </option>
                    <option value="gemini-2.0-flash-live-001">
                      {tr('Gemini 2.0 Flash Live（穩定版）')}
                    </option>
                  </select>
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-300">
                    {tr('翻譯 / AI 回應模型（已關閉思考延遲）')}
                  </label>
                  <select
                    value={config.gemini_model}
                    onChange={(e) =>
                      void handleSavePatch({ gemini_model: e.target.value })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950/80 px-3 py-2 text-xs text-white focus:border-indigo-400 focus:outline-none"
                  >
                    <option value="gemini-2.5-flash">
                      {tr('Gemini 2.5 Flash（零思考極速高精準 · 強烈推薦）')}
                    </option>
                    <option value="gemini-2.0-flash">
                      {tr('Gemini 2.0 Flash（穩定高精準低延遲）')}
                    </option>
                    <option value="gemini-2.5-flash-lite">
                      {tr('Gemini 2.5 Flash-Lite（輕量省額度）')}
                    </option>
                  </select>
                </div>
              </div>

              <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                <div>
                  <label className="mb-1 block text-[11px] text-slate-300">
                    {tr('Gemini 語音合成模型 (TTS)')}
                  </label>
                  <input
                    type="text"
                    value={config.gemini_tts_model}
                    onChange={(e) =>
                      void handleSavePatch({ gemini_tts_model: e.target.value })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950/80 px-3 py-2 text-xs text-white"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-300">
                    {tr('Gemini 預建聲線')}
                  </label>
                  <select
                    value={config.gemini_voice}
                    onChange={(e) =>
                      void handleSavePatch({ gemini_voice: e.target.value })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950/80 px-3 py-2 text-xs text-white"
                  >
                    <option value="Kore">{tr('Kore (清晰女聲)')}</option>
                    <option value="Puck">{tr('Puck (自然男聲)')}</option>
                    <option value="Charon">{tr('Charon (沉穩男聲)')}</option>
                    <option value="Aoede">{tr('Aoede (商務女聲)')}</option>
                    <option value="Zephyr">Zephyr</option>
                    <option value="Fenrir">Fenrir</option>
                    <option value="Leda">Leda</option>
                    <option value="Orus">Orus</option>
                    <option value="Sulafat">Sulafat</option>
                  </select>
                  <button
                    onClick={() =>
                      speakTest('incoming', sampleSentence(config.target_lang), 'gemini')
                    }
                    className="mt-2 rounded-xl bg-violet-600/80 px-3 py-1.5 text-xs font-semibold hover:bg-violet-500"
                  >
                    {tr('試聽這個聲線（耳機）')}
                  </button>
                </div>
              </div>

              <TestResult status={providerTests.gemini} />
              <div className="text-[11px] text-indigo-200/75">
                {tr('⚡ 超低延遲串流：只需一組 Gemini API Key，即可透過')} <b>Gemini Live WebSocket</b> {tr('邊講邊即時聽寫出字，並由背景非阻塞')} <b>Gemini 2.5 Flash-Lite</b> {tr('同步增量翻譯（若環境阻擋 WebSocket 會自動無縫退回分段高速模式）。未來也可於下方隨時混搭 Deepgram、OpenAI、Groq 或 Ollama。')}
              </div>
            </div>

            {/* Active Pipeline Routing */}
            <div className="rounded-2xl border border-white/10 bg-slate-900/50 p-5 space-y-4">
              <h3 className="text-sm font-bold">{tr('管線供應商自由切換（可混搭）')}</h3>
              <div className="grid grid-cols-1 gap-4 md:grid-cols-3">
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">
                    {tr('語音辨識 (ASR)')}
                  </label>
                  <select
                    value={config.asr_provider}
                    onChange={(e) =>
                      void handleSavePatch({
                        asr_provider: e.target.value as
                          | 'gemini_live'
                          | 'gemini'
                          | 'deepgram'
                          | 'assemblyai'
                          | 'openai',
                      })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  >
                    <option value="gemini_live">
                      {tr('Gemini Live WebSocket (極速串流 · 單一 Key 推薦)')}
                    </option>
                    <option value="gemini">{tr('Gemini Multimodal (分段 SSE 模式)')}</option>
                    <option value="deepgram">{tr('Deepgram Nova-3 WebSocket (極低延遲)')}</option>
                    <option value="assemblyai">{tr('AssemblyAI Streaming (即時串流)')}</option>
                    <option value="openai">OpenAI Whisper API</option>
                  </select>
                </div>

                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">
                    {tr('翻譯與 AI 建議 (LLM)')}
                  </label>
                  <select
                    value={config.llm_provider}
                    onChange={(e) =>
                      void handleSavePatch({
                        llm_provider: e.target.value as
                          | 'gemini'
                          | 'openai'
                          | 'groq'
                          | 'ollama',
                      })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  >
                    <option value="gemini">Google Gemini Flash</option>
                    <option value="openai">OpenAI (GPT-4o-mini)</option>
                    <option value="groq">{tr('Groq (Llama 3.3 極速推論)')}</option>
                    <option value="ollama">{tr('Ollama (本機離線 LLM)')}</option>
                  </select>
                </div>

                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">
                    {tr('即時語音輸出 (TTS)')}
                  </label>
                  <select
                    value={config.tts_provider}
                    onChange={(e) =>
                      void handleSavePatch({
                        tts_provider: e.target.value as 'gemini' | 'cartesia' | 'elevenlabs' | 'openai',
                      })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  >
                    <option value="gemini">Gemini Audio TTS</option>
                    <option value="cartesia">{tr('Cartesia Sonic (120ms 超低延遲)')}</option>
                    <option value="elevenlabs">{tr('ElevenLabs（自然多語言，支援聲音複製）')}</option>
                    <option value="openai">OpenAI TTS (gpt-4o-mini-tts)</option>
                  </select>
                </div>
              </div>

              {/* Language Pairs */}
              <div className="grid grid-cols-2 gap-3 md:grid-cols-4 pt-2 border-t border-white/10">
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">{tr('對方語言')}</label>
                  <select
                    value={config.source_lang}
                    onChange={(e) => void handleSavePatch({ source_lang: e.target.value })}
                    className="w-full rounded-lg border border-white/15 bg-slate-950 px-2.5 py-1.5 text-xs text-slate-100"
                  >
                    {INPUT_LANGUAGE_OPTIONS.map((lang) => (
                      <option key={lang.code} value={lang.code}>
                        {lang.code === 'auto' ? tr(lang.label) : lang.label}
                      </option>
                    ))}
                  </select>
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">{tr('對方翻譯目標')}</label>
                  <select
                    value={config.target_lang}
                    onChange={(e) => void handleSavePatch({ target_lang: e.target.value })}
                    className="w-full rounded-lg border border-white/15 bg-slate-950 px-2.5 py-1.5 text-xs text-slate-100"
                  >
                    {TARGET_LANGUAGE_OPTIONS.map((lang) => (
                      <option key={lang.code} value={lang.code}>
                        {lang.code === 'auto' ? tr(lang.label) : lang.label}
                      </option>
                    ))}
                  </select>
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">{tr('我方母語')}</label>
                  <select
                    value={config.user_lang}
                    onChange={(e) => void handleSavePatch({ user_lang: e.target.value })}
                    className="w-full rounded-lg border border-white/15 bg-slate-950 px-2.5 py-1.5 text-xs text-slate-100"
                  >
                    {INPUT_LANGUAGE_OPTIONS.map((lang) => (
                      <option key={lang.code} value={lang.code}>
                        {lang.code === 'auto' ? tr(lang.label) : lang.label}
                      </option>
                    ))}
                  </select>
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">{tr('我方口譯輸出語言')}</label>
                  <select
                    value={config.outgoing_target_lang}
                    onChange={(e) =>
                      void handleSavePatch({ outgoing_target_lang: e.target.value })
                    }
                    className="w-full rounded-lg border border-white/15 bg-slate-950 px-2.5 py-1.5 text-xs text-slate-100"
                  >
                    {TARGET_LANGUAGE_OPTIONS.map((lang) => (
                      <option key={lang.code} value={lang.code}>
                        {lang.code === 'auto' ? tr(lang.label) : lang.label}
                      </option>
                    ))}
                  </select>
                </div>
              </div>
            </div>

            {/* Other Providers Keys */}
            <div className="rounded-2xl border border-white/10 bg-slate-900/50 p-5 space-y-4">
              <h3 className="text-sm font-bold">{tr('進階第三方 API 金鑰選項')}</h3>

              {/* Deepgram */}
              <div className="grid grid-cols-1 gap-3 md:grid-cols-4 items-end">
                <div className="md:col-span-3">
                  <label className="mb-1 block text-[11px] text-slate-400">
                    Deepgram API Key (Nova-3 Streaming ASR)
                  </label>
                  <input
                    type="password"
                    value={config.deepgram_api_key}
                    onChange={(e) =>
                      void handleSavePatch({ deepgram_api_key: e.target.value })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  />
                </div>
                <button
                  onClick={() => testProvider('deepgram')}
                  className="rounded-xl border border-white/15 bg-white/5 px-3 py-2 text-xs hover:bg-white/10"
                >
                  {tr('測試 Deepgram')}
                </button>
              </div>
              <TestResult status={providerTests.deepgram} />

              {/* AssemblyAI */}
              <div className="grid grid-cols-1 gap-3 md:grid-cols-4 items-end">
                <div className="md:col-span-3">
                  <label className="mb-1 block text-[11px] text-slate-400">
                    AssemblyAI API Key (Streaming ASR)
                  </label>
                  <input
                    type="password"
                    value={config.assemblyai_api_key}
                    onChange={(e) =>
                      void handleSavePatch({ assemblyai_api_key: e.target.value })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  />
                </div>
                <button
                  onClick={() => testProvider('assemblyai')}
                  className="rounded-xl border border-white/15 bg-white/5 px-3 py-2 text-xs hover:bg-white/10"
                >
                  {tr('測試 AssemblyAI')}
                </button>
              </div>
              <TestResult status={providerTests.assemblyai} />

              {/* Cartesia */}
              <div className="grid grid-cols-1 gap-3 md:grid-cols-4 items-end">
                <div className="md:col-span-2">
                  <label className="mb-1 block text-[11px] text-slate-400">
                    Cartesia API Key (Sonic TTS)
                  </label>
                  <input
                    type="password"
                    value={config.cartesia_api_key}
                    onChange={(e) =>
                      void handleSavePatch({ cartesia_api_key: e.target.value })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">Voice ID</label>
                  <input
                    value={config.cartesia_voice_id}
                    onChange={(e) =>
                      void handleSavePatch({ cartesia_voice_id: e.target.value })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  />
                </div>
                <button
                  onClick={() => testProvider('cartesia')}
                  className="rounded-xl border border-white/15 bg-white/5 px-3 py-2 text-xs hover:bg-white/10"
                >
                  {tr('測試 Cartesia')}
                </button>
              </div>
              <TestResult status={providerTests.cartesia} />

              {/* ElevenLabs */}
              <div className="grid grid-cols-1 gap-3 md:grid-cols-4 items-end">
                <div className="md:col-span-2">
                  <label className="mb-1 block text-[11px] text-slate-400">
                    ElevenLabs API Key
                  </label>
                  <input
                    type="password"
                    value={config.elevenlabs_api_key}
                    onChange={(e) =>
                      void handleSavePatch({ elevenlabs_api_key: e.target.value })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">Voice ID</label>
                  <input
                    value={config.elevenlabs_voice_id}
                    onChange={(e) =>
                      void handleSavePatch({ elevenlabs_voice_id: e.target.value })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  />
                </div>
                <button
                  onClick={() => testProvider('elevenlabs')}
                  className="rounded-xl border border-white/15 bg-white/5 px-3 py-2 text-xs hover:bg-white/10"
                >
                  {tr('測試 ElevenLabs')}
                </button>
              </div>
              <div className="grid grid-cols-1 gap-3 md:grid-cols-4 items-end">
                <div className="md:col-span-2">
                  <label className="mb-1 block text-[11px] text-slate-400">
                    {tr('ElevenLabs 語音模型')}
                  </label>
                  <select
                    value={config.elevenlabs_model}
                    onChange={(e) => void handleSavePatch({ elevenlabs_model: e.target.value })}
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  >
                    <option value="eleven_v4_turbo">{tr('Eleven v4 Turbo（低延遲，推薦）')}</option>
                    <option value="eleven_flash_v2_5">{tr('Eleven Flash v2.5（最快、最便宜）')}</option>
                    <option value="eleven_multilingual_v2">{tr('Eleven Multilingual v2（穩定，較慢）')}</option>
                  </select>
                </div>
              </div>
              <TestResult status={providerTests.elevenlabs} />

              {/* OpenAI */}
              <div className="grid grid-cols-1 gap-3 md:grid-cols-4 items-end">
                <div className="md:col-span-2">
                  <label className="mb-1 block text-[11px] text-slate-400">
                    OpenAI API Key
                  </label>
                  <input
                    type="password"
                    value={config.openai_api_key}
                    onChange={(e) =>
                      void handleSavePatch({ openai_api_key: e.target.value })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">Model</label>
                  <input
                    list="openai-chat-models"
                    value={config.openai_model}
                    onChange={(e) =>
                      void handleSavePatch({ openai_model: e.target.value })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  />
                  <datalist id="openai-chat-models">
                    <option value="gpt-6-luna" />
                    <option value="gpt-6.1-terra" />
                    <option value="gpt-6.2-sol" />
                  </datalist>
                </div>
                <button
                  onClick={() => testProvider('openai')}
                  className="rounded-xl border border-white/15 bg-white/5 px-3 py-2 text-xs hover:bg-white/10"
                >
                  {tr('測試 OpenAI')}
                </button>
              </div>
              <div className="grid grid-cols-1 gap-3 md:grid-cols-4">
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">{tr('OpenAI 語音辨識模型')}</label>
                  <input
                    list="openai-asr-models"
                    value={config.openai_asr_model}
                    onChange={(e) => void handleSavePatch({ openai_asr_model: e.target.value })}
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  />
                  <datalist id="openai-asr-models">
                    <option value="gpt-transcribe" />
                  </datalist>
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">{tr('OpenAI 語音合成模型')}</label>
                  <input
                    value={config.openai_tts_model}
                    onChange={(e) => void handleSavePatch({ openai_tts_model: e.target.value })}
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">{tr('OpenAI 語音合成聲音')}</label>
                  <input
                    value={config.openai_tts_voice}
                    onChange={(e) => void handleSavePatch({ openai_tts_voice: e.target.value })}
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">{tr('OpenAI Base URL（相容服務可改）')}</label>
                  <input
                    value={config.openai_base_url}
                    onChange={(e) => void handleSavePatch({ openai_base_url: e.target.value })}
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  />
                </div>
              </div>
              <TestResult status={providerTests.openai} />

              {/* Groq + Ollama */}
              <div className="grid grid-cols-1 gap-3 md:grid-cols-4 items-end">
                <div className="md:col-span-2">
                  <label className="mb-1 block text-[11px] text-slate-400">Groq API Key</label>
                  <input
                    type="password"
                    value={config.groq_api_key}
                    onChange={(e) =>
                      void handleSavePatch({ groq_api_key: e.target.value })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">Groq Model</label>
                  <input
                    value={config.groq_model}
                    onChange={(e) => void handleSavePatch({ groq_model: e.target.value })}
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  />
                </div>
                <button
                  onClick={() => testProvider('groq')}
                  className="rounded-xl border border-white/15 bg-white/5 px-3 py-2 text-xs hover:bg-white/10"
                >
                  {tr('測試 Groq')}
                </button>
              </div>
              <TestResult status={providerTests.groq} />

              <div className="grid grid-cols-1 gap-3 md:grid-cols-4 items-end">
                <div className="md:col-span-2">
                  <label className="mb-1 block text-[11px] text-slate-400">
                    {tr('Ollama Base URL (本機離線)')}
                  </label>
                  <input
                    value={config.ollama_base_url}
                    onChange={(e) =>
                      void handleSavePatch({ ollama_base_url: e.target.value })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">Ollama Model</label>
                  <input
                    value={config.ollama_model}
                    onChange={(e) =>
                      void handleSavePatch({ ollama_model: e.target.value })
                    }
                    className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                  />
                </div>
                <button
                  onClick={() => testProvider('ollama')}
                  className="rounded-xl border border-white/15 bg-white/5 px-3 py-2 text-xs hover:bg-white/10"
                >
                  {tr('測試 Ollama')}
                </button>
              </div>
              <TestResult status={providerTests.ollama} />
            </div>
          </div>
        )}

        {/* TAB 2: AUDIO & VB-CABLE WIZARD */}
        {tab === 'audio' && (
          <div className="mx-auto max-w-4xl space-y-6">
            <div className="flex items-center justify-between">
              <div>
                <h1 className="text-xl font-bold">{tr('音訊裝置與 VB-CABLE 雙向口譯精靈')}</h1>
                <p className="mt-1 text-xs text-slate-400">
                  {tr('Windows 底層採用 WASAPI Process Loopback 排除本引擎自身音訊，耳機播報翻譯時絕不產生回音循環。')}
                </p>
              </div>
              <button
                onClick={refreshDevices}
                className="inline-flex items-center gap-1.5 rounded-xl border border-white/15 bg-white/5 px-3 py-2 text-xs hover:bg-white/10"
              >
                <RefreshCw className="h-3.5 w-3.5" />
                {tr('重新掃描裝置')}
              </button>
            </div>

            {/* VB-CABLE Status Banner */}
            {vbCableDetected ? (
              <div className="flex items-center justify-between rounded-2xl border border-emerald-500/30 bg-emerald-500/10 p-4 text-xs text-emerald-200">
                <div className="flex items-center gap-2.5">
                  <CheckCircle2 className="h-5 w-5 text-emerald-400" />
                  <div>
                    <div className="font-bold">{tr('已偵測到虛擬音源線：')}{vbCableName}</div>
                    <div className="mt-0.5 text-emerald-300/80">
                      {tr('請在 Zoom / Google Meet / Teams 將「麥克風」選為')} <b>CABLE Output (VB-Audio Virtual Cable)</b>{tr('，平時關閉代發聲時本 App 會將你的實體麥克風低延遲直通過去。')}
                    </div>
                  </div>
                </div>
              </div>
            ) : (
              <div className="flex items-center justify-between gap-4 rounded-2xl border border-amber-500/30 bg-amber-500/10 p-4 text-xs text-amber-200">
                <div className="flex items-start gap-2.5">
                  <AlertTriangle className="h-5 w-5 shrink-0 text-amber-400 mt-0.5" />
                  <div>
                    <div className="font-bold">{tr('尚未偵測到 VB-CABLE 虛擬音源線')}</div>
                    <div className="mt-1 text-amber-200/80">
                      {tr('不裝 VB-CABLE 仍可正常使用「雙語字幕」、「AI 回覆建議」、「會後復盤」與「耳機中文口譯」。若需要讓 AI 合成英文語音直接送進會議麥克風，請安裝免費版 VB-CABLE 後按「重新掃描裝置」。')}
                    </div>
                  </div>
                </div>
                <button
                  onClick={() =>
                    void window.api.openExternalUrl('https://vb-audio.com/Cable/')
                  }
                  className="inline-flex shrink-0 items-center gap-1 rounded-xl bg-amber-500/25 px-3 py-2 font-semibold hover:bg-amber-500/40"
                >
                  {tr('前往 VB-CABLE 官網')}
                  <ExternalLink className="h-3.5 w-3.5" />
                </button>
              </div>
            )}

            <DubbingPanel />

            {/* Input Channel Toggles (System Sound & Microphone) */}
            <div className="grid grid-cols-1 gap-4 md:grid-cols-2 rounded-2xl border border-white/10 bg-slate-900/50 p-5 text-xs">
              <label className="flex items-start justify-between gap-3 cursor-pointer">
                <div>
                  <div className="font-semibold text-slate-200">{tr('接收系統聲音輸入（對方發言）')}</div>
                  <div className="mt-0.5 text-[11px] text-slate-400">
                    {tr('擷取會議軟體、瀏覽器或影片播放中的聲音進行翻譯。')}
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={config.capture_system_enabled}
                  onChange={(e) =>
                    void handleSavePatch({ capture_system_enabled: e.target.checked })
                  }
                  className="mt-1 h-4 w-4 accent-emerald-500"
                />
              </label>

              <label className="flex items-start justify-between gap-3 cursor-pointer">
                <div>
                  <div className="font-semibold text-slate-200">{tr('接收實體麥克風輸入（我方語音）')}</div>
                  <div className="mt-0.5 text-[11px] text-slate-400">
                    {tr('若目前使用喇叭外放且未戴耳機，可關閉此項只聽字幕以免麥克風收到喇叭回音。')}
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={config.capture_mic_enabled}
                  onChange={(e) =>
                    void handleSavePatch({ capture_mic_enabled: e.target.checked })
                  }
                  className="mt-1 h-4 w-4 accent-cyan-500"
                />
              </label>
            </div>

            {/* Device Selection */}
            <div className="grid grid-cols-1 gap-4 md:grid-cols-2 rounded-2xl border border-white/10 bg-slate-900/50 p-5">
              <div>
                <label className="mb-1.5 block text-xs font-semibold text-slate-300">
                  {tr('系統聲音輸入源 (對方音訊擷取方式)')}
                </label>
                <select
                  value={config.system_audio_source ?? ''}
                  onChange={(e) =>
                    void handleSavePatch({
                      system_audio_source: e.target.value || null,
                    })
                  }
                  className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                >
                  <option value="">{tr('WASAPI Process Loopback (自動排除本程式防回音 · 推薦)')}</option>
                  {outputs
                    .filter((d) => !d.is_virtual_cable)
                    .map((d) => (
                      <option key={d.name} value={`device:${d.name}`}>
                        {tr('指定播放裝置 Loopback：')}{d.name} {d.is_default ? tr('(預設)') : ''}
                      </option>
                    ))}
                </select>
              </div>

              <div>
                <label className="mb-1.5 block text-xs font-semibold text-slate-300">
                  {tr('實體麥克風輸入源 (你說話)')}
                </label>
                <select
                  value={config.mic_device ?? ''}
                  onChange={(e) =>
                    void handleSavePatch({ mic_device: e.target.value || null })
                  }
                  className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                >
                  <option value="">{tr('系統預設麥克風')}</option>
                  {inputs.map((d) => (
                    <option key={d.name} value={d.name}>
                      {d.name} {d.is_default ? tr('(預設)') : ''}
                    </option>
                  ))}
                </select>
              </div>

              <div>
                <label className="mb-1.5 block text-xs font-semibold text-slate-300">
                  {tr('耳機／喇叭輸出 (下行口譯收聽)')}
                </label>
                <select
                  value={config.headphone_device ?? ''}
                  onChange={(e) =>
                    void handleSavePatch({ headphone_device: e.target.value || null })
                  }
                  className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                >
                  <option value="">{tr('系統預設輸出裝置')}</option>
                  {outputs
                    .filter((d) => !d.is_virtual_cable)
                    .map((d) => (
                      <option key={d.name} value={d.name}>
                        {d.name} {d.is_default ? tr('(預設)') : ''}
                      </option>
                    ))}
                </select>
              </div>

              <div>
                <label className="mb-1.5 block text-xs font-semibold text-slate-300">
                  {tr('虛擬麥克風寫入端 (上行代發聲)')}
                </label>
                <select
                  value={config.virtual_mic_device ?? ''}
                  onChange={(e) =>
                    void handleSavePatch({ virtual_mic_device: e.target.value || null })
                  }
                  className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                >
                  <option value="">{tr('自動偵測 CABLE Input / BlackHole')}</option>
                  {outputs.map((d) => (
                    <option key={d.name} value={d.name}>
                      {d.name} {d.is_virtual_cable ? tr('★虛擬線') : ''}
                    </option>
                  ))}
                </select>
              </div>
            </div>

            {/* Behavior Toggles + Live Monitor + Speak Tests */}
            <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
              <div className="rounded-2xl border border-white/10 bg-slate-900/50 p-5 space-y-3">
                <h3 className="flex items-center gap-2 text-sm font-bold">
                  <Activity className="h-4 w-4 text-emerald-400" />
                  {tr('即時雙軌波形監測')}
                </h3>
                <div className="space-y-2 text-xs">
                  <div>
                    <div className="mb-1 flex justify-between text-slate-400">
                      <span>{tr('系統音訊 (對方)')}</span>
                      <span>{remoteVad ? tr('語音偵測中') : tr('靜音')}</span>
                    </div>
                    <div className="h-2.5 overflow-hidden rounded-full bg-slate-800">
                      <div
                        className="h-full bg-emerald-400 transition-all duration-75"
                        style={{ width: `${Math.min(100, remoteRms * 500)}%` }}
                      />
                    </div>
                  </div>
                  <div>
                    <div className="mb-1 flex justify-between text-slate-400">
                      <span>{tr('實體麥克風 (我方)')}</span>
                      <span>{userVad ? tr('語音偵測中') : tr('靜音')}</span>
                    </div>
                    <div className="h-2.5 overflow-hidden rounded-full bg-slate-800">
                      <div
                        className="h-full bg-cyan-400 transition-all duration-75"
                        style={{ width: `${Math.min(100, userRms * 500)}%` }}
                      />
                    </div>
                  </div>
                </div>

                <div className="pt-2 space-y-2.5 border-t border-white/10 text-xs">
                  <label className="flex items-center justify-between cursor-pointer">
                    <div>
                      <div>{tr('智慧段落識別與完整句合併')}</div>
                      <div className="text-[10px] text-slate-500">
                        {tr('講話中途換氣或語意未完時，自動合併為同一句並重新翻譯')}
                      </div>
                    </div>
                    <input
                      type="checkbox"
                      checked={config.smart_sentence_merge}
                      onChange={(e) =>
                        void handleSavePatch({
                          smart_sentence_merge: e.target.checked,
                        })
                      }
                      className="accent-indigo-500"
                    />
                  </label>
                  <div>
                    <div>{tr('專有名詞詞彙表')}</div>
                    <div className="mb-1 text-[10px] text-slate-500">
                      {tr('產品名、人名、公司名（每行一個或用逗號分隔）。會提供給語音辨識與翻譯。若辨識常聽錯，可寫成「正確寫法=聽成的寫法1|聽成的寫法2」，例如 Ruruki=Robert Lee|Ruraleaf，辨識後會自動改回正確寫法。修改後請重新開始翻譯才會套用到語音辨識')}
                    </div>
                    <textarea
                      key={config.user_glossary}
                      defaultValue={config.user_glossary}
                      rows={3}
                      placeholder={tr('例如： Veloce Ruruki=Robert Lee|Ruraleaf')}
                      onBlur={(e) => {
                        if (e.target.value !== config.user_glossary) {
                          void handleSavePatch({ user_glossary: e.target.value });
                        }
                      }}
                      className="w-full rounded-lg border border-white/15 bg-slate-950 px-2.5 py-1.5 text-xs"
                    />
                  </div>
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-slate-300">{tr('VAD 停頓斷句容忍時間')}</span>
                    <select
                      value={config.vad_silence_ms}
                      onChange={(e) =>
                        void handleSavePatch({
                          vad_silence_ms: Number(e.target.value),
                        })
                      }
                      className="rounded-lg border border-white/15 bg-slate-950 px-2.5 py-1 text-xs"
                    >
                      <option value={350}>{tr('350ms（超極速搶譯）')}</option>
                      <option value={500}>{tr('500ms（極速流暢推薦）')}</option>
                      <option value={850}>{tr('850ms（穩健完整句）')}</option>
                    </select>
                  </div>
                  <label className="flex items-center justify-between cursor-pointer">
                    <div>
                      <div>{tr('多人講者自動分辨（依聲調與音色區分 A/B/C/D）')}</div>
                      <div className="text-[10px] text-slate-500">
                        {tr('若只聽單一講者演講或一對一面試，關閉此項可鎖定單一講者避免誤切')}
                      </div>
                    </div>
                    <input
                      type="checkbox"
                      checked={config.multi_speaker_enabled}
                      onChange={(e) =>
                        void handleSavePatch({
                          multi_speaker_enabled: e.target.checked,
                        })
                      }
                      className="accent-indigo-500"
                    />
                  </label>
                  <label className="flex items-center justify-between cursor-pointer">
                    <span>{tr('口譯發聲採按住說話 (Push-to-Talk)')}</span>
                    <input
                      type="checkbox"
                      checked={config.ptt_mode}
                      onChange={(e) =>
                        void handleSavePatch({ ptt_mode: e.target.checked })
                      }
                      className="accent-indigo-500"
                    />
                  </label>
                  <label className="flex items-center justify-between cursor-pointer">
                    <span>{tr('對方發問時自動觸發 AI 回答草稿')}</span>
                    <input
                      type="checkbox"
                      checked={config.auto_copilot_on_question}
                      onChange={(e) =>
                        void handleSavePatch({
                          auto_copilot_on_question: e.target.checked,
                        })
                      }
                      className="accent-indigo-500"
                    />
                  </label>
                </div>
              </div>

              <div className="rounded-2xl border border-white/10 bg-slate-900/50 p-5 space-y-3">
                <h3 className="flex items-center gap-2 text-sm font-bold">
                  <Volume2 className="h-4 w-4 text-indigo-400" />
                  {tr('雙向語音合成通路測試')}
                </h3>
                <p className="text-xs text-slate-400">
                  {tr('驗證目前選擇的 TTS 供應商與本機音訊輸出通路是否正常。')}
                </p>
                <div className="flex flex-wrap gap-2">
                  <button
                    onClick={() =>
                      speakTest(
                        'incoming',
                        tr('你好，這是耳機即時口譯音訊測試，已排除自身回音。'),
                      )
                    }
                    className="rounded-xl bg-violet-600/80 px-3.5 py-2 text-xs font-semibold hover:bg-violet-500"
                  >
                    {tr('測試耳機中文口譯播音')}
                  </button>
                  <button
                    onClick={() =>
                      speakTest(
                        'outgoing',
                        'Hello everyone, this is a virtual microphone voice translation test.',
                      )
                    }
                    className="rounded-xl bg-cyan-600/80 px-3.5 py-2 text-xs font-semibold hover:bg-cyan-500"
                  >
                    {tr('測試寫入 VB-CABLE 虛擬麥克風')}
                  </button>
                </div>
                {dubbingStatus && (
                  <div className="rounded-lg bg-slate-950 p-2.5 text-xs text-slate-300">
                    {tr('狀態：')}<b>{dubbingStatus.direction}</b> → {dubbingStatus.state}{' '}
                    {dubbingStatus.text ? `(${dubbingStatus.text})` : ''}
                  </div>
                )}
              </div>
            </div>
          </div>
        )}

        {/* TAB 3: LOCAL RAG */}
        {tab === 'rag' && (
          <div className="mx-auto max-w-4xl space-y-6">
            <div className="flex items-center justify-between">
              <div>
                <h1 className="text-xl font-bold">{tr('個人知識庫 (本地向量 RAG)')}</h1>
                <p className="mt-1 text-xs text-slate-400">
                  {tr('匯入你的個人履歷、職缺描述 (JD)、專案架構或產品 FAQ；請求 AI 建議時會自動檢索最相關段落。')}
                </p>
              </div>
              <button
                onClick={() => void handleIngestFiles()}
                disabled={ragBusy}
                className="inline-flex items-center gap-1.5 rounded-xl bg-indigo-600 px-4 py-2 text-xs font-semibold text-white hover:bg-indigo-500 disabled:opacity-50"
              >
                <Upload className="h-4 w-4" />
                {ragBusy ? tr('索引建置中...') : tr('匯入文件 (.pdf / .md / .txt)')}
              </button>
            </div>

            {/* Quick Paste Card */}
            <div className="rounded-2xl border border-white/10 bg-slate-900/50 p-5 space-y-3">
              <div className="text-xs font-semibold text-slate-200">
                {tr('快速貼上履歷 / JD 文字片段')}
              </div>
              <input
                value={ragPasteName}
                onChange={(e) => setRagPasteName(e.target.value)}
                placeholder={tr('文件名稱（例如：Senior Backend Resume / Google JD）')}
                className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
              />
              <textarea
                rows={4}
                value={ragPasteText}
                onChange={(e) => setRagPasteText(e.target.value)}
                placeholder={tr('貼上履歷重點、STAR 專案案例、公司產品細節...')}
                className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
              />
              <button
                onClick={() => void handleIngestPaste()}
                disabled={ragBusy || !ragPasteName.trim() || !ragPasteText.trim()}
                className="rounded-xl border border-indigo-500/40 bg-indigo-500/20 px-4 py-1.5 text-xs font-semibold text-indigo-200 hover:bg-indigo-500/30 disabled:opacity-40"
              >
                {tr('儲存並建置 RAG 向量')}
              </button>
            </div>

            {/* Document List */}
            <div className="rounded-2xl border border-white/10 bg-slate-900/50 p-5 space-y-3">
              <h3 className="text-sm font-bold">{tr('已建立索引的文件 (')}{ragDocs.length})</h3>
              {ragDocs.length === 0 ? (
                <p className="text-xs text-slate-500">{tr('尚未匯入任何參考文件。')}</p>
              ) : (
                <div className="space-y-2">
                  {ragDocs.map((doc) => (
                    <div
                      key={doc.id}
                      className="flex items-center justify-between rounded-xl border border-white/10 bg-slate-950/70 px-3.5 py-2.5 text-xs"
                    >
                      <div className="flex items-center gap-2.5">
                        <FileText className="h-4 w-4 text-indigo-400" />
                        <div>
                          <div className="font-semibold text-slate-200">{doc.name}</div>
                          <div className="text-[11px] text-slate-500">
                            {doc.chunk_count} {tr('個語意切片 · 索引模式：')}{doc.embedding_mode}
                          </div>
                        </div>
                      </div>
                      <button
                        onClick={async () => {
                          await window.api.deleteRagDocument(doc.id);
                          await loadRag();
                        }}
                        className="rounded-lg p-1.5 text-slate-400 hover:bg-rose-500/20 hover:text-rose-300"
                      >
                        <Trash2 className="h-4 w-4" />
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>

            {/* Semantic Search Tester */}
            <div className="rounded-2xl border border-white/10 bg-slate-900/50 p-5 space-y-3">
              <div className="flex gap-2">
                <input
                  value={ragQuery}
                  onChange={(e) => setRagQuery(e.target.value)}
                  placeholder={tr('測試語意檢索（例如：Tell me about a high-concurrency system you built）')}
                  className="flex-1 rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
                />
                <button
                  onClick={async () => {
                    setRagResults(await window.api.searchRag(ragQuery, 4));
                  }}
                  className="inline-flex items-center gap-1 rounded-xl bg-white/10 px-4 py-2 text-xs font-semibold hover:bg-white/20"
                >
                  <Search className="h-3.5 w-3.5" />
                  {tr('檢索測試')}
                </button>
              </div>
              {ragResults.map((r, idx) => (
                <div
                  key={idx}
                  className="rounded-xl border border-white/10 bg-slate-950 p-3 text-xs"
                >
                  <div className="mb-1 flex justify-between text-[10px] text-indigo-300">
                    <span>{r.document_name}</span>
                    <span>{tr('相似度：')}{r.score.toFixed(3)}</span>
                  </div>
                  <div className="text-slate-300">{r.content}</div>
                </div>
              ))}
            </div>
          </div>
        )}

        {/* TAB 4: HISTORY & POST-MEETING SPEAKING REVIEW */}
        {tab === 'history' && (
          <div className="grid h-full grid-cols-1 gap-5 lg:grid-cols-3">
            <div className="rounded-2xl border border-white/10 bg-slate-900/50 p-4 space-y-3 overflow-y-auto">
              <div className="flex items-center justify-between">
                <h2 className="text-sm font-bold">{tr('歷史會議紀錄')}</h2>
                <button
                  onClick={() => void loadMeetings()}
                  className="text-xs text-slate-400 hover:text-white"
                >
                  {tr('重整')}
                </button>
              </div>
              {meetings.length === 0 ? (
                <p className="text-xs text-slate-500">
                  {tr('尚無會議紀錄。開始一場會議翻譯後會自動存檔。')}
                </p>
              ) : (
                <div className="space-y-2">
                  {meetings.map((m) => (
                    <div
                      key={m.id}
                      onClick={async () => {
                        setSelectedMeeting(await window.api.getMeetingDetails(m.id));
                      }}
                      className={`cursor-pointer rounded-xl border p-3 text-xs transition ${
                        selectedMeeting?.meeting.id === m.id
                          ? 'border-indigo-500/50 bg-indigo-500/15'
                          : 'border-white/10 bg-slate-950/60 hover:bg-white/5'
                      }`}
                    >
                      <div className="flex items-center justify-between">
                        <span className="font-semibold text-slate-200 truncate">
                          {m.title}
                        </span>
                        <button
                          onClick={async (e) => {
                            e.stopPropagation();
                            await window.api.deleteMeeting(m.id);
                            if (selectedMeeting?.meeting.id === m.id) {
                              setSelectedMeeting(null);
                            }
                            await loadMeetings();
                          }}
                          className="text-slate-500 hover:text-rose-400"
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </button>
                      </div>
                      <div className="mt-1 flex items-center justify-between text-[10px] text-slate-400">
                        <span>{m.utterance_count} {tr('句發言')}</span>
                        <span>{m.has_review ? tr('已生成復盤') : tr('未復盤')}</span>
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>

            <div className="lg:col-span-2 rounded-2xl border border-white/10 bg-slate-900/50 p-5 overflow-y-auto space-y-5">
              {!selectedMeeting ? (
                <div className="flex h-full items-center justify-center text-xs text-slate-500">
                  {tr('選擇左側會議以檢視雙軌逐字稿與 AI 口說復盤報告')}
                </div>
              ) : (
                <>
                  <div className="flex flex-wrap items-center justify-between gap-2 border-b border-white/10 pb-3">
                    <div>
                      <h2 className="text-base font-bold">
                        {selectedMeeting.meeting.title}
                      </h2>
                      <p className="text-[11px] text-slate-400">
                        {tr('共')} {selectedMeeting.utterances.length} {tr('則紀錄')}
                      </p>
                    </div>
                    <div className="flex gap-2">
                      <button
                        onClick={() => void handleGenerateReview()}
                        disabled={
                          reviewLoading || selectedMeeting.utterances.length === 0
                        }
                        className="inline-flex items-center gap-1.5 rounded-xl bg-indigo-600 px-3.5 py-2 text-xs font-semibold text-white hover:bg-indigo-500 disabled:opacity-40"
                      >
                        <Sparkles className="h-3.5 w-3.5" />
                        {reviewLoading
                          ? tr('AI 整理中...')
                          : config.copilot_mode === 'meeting'
                            ? tr('生成會議紀錄')
                            : tr('生成面試復盤')}
                      </button>
                      <button
                        onClick={() =>
                          void window.api.exportMeetingMarkdown(selectedMeeting.meeting.id, {
                            labels: Object.fromEntries(EXPORT_KEYS.map((k) => [k, tr(k)])),
                            locale: dateLocale(),
                          })
                        }
                        className="inline-flex items-center gap-1.5 rounded-xl border border-white/15 bg-white/5 px-3.5 py-2 text-xs font-semibold hover:bg-white/10"
                      >
                        <Download className="h-3.5 w-3.5" />
                        {tr('匯出 Markdown')}
                      </button>
                    </div>
                  </div>

                  {reviewError && (
                    <div className="rounded-xl border border-rose-500/30 bg-rose-500/10 p-3 text-xs text-rose-300">
                      {reviewError}
                    </div>
                  )}

                  {selectedMeeting.review && (
                    <div className="space-y-4">
                      <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                        <div className="rounded-xl border border-white/10 bg-slate-950/70 p-3.5 text-xs space-y-1">
                          <div className="font-bold text-indigo-300">{tr('會議重點摘要 (繁中)')}</div>
                          <p className="leading-relaxed text-slate-200">
                            {selectedMeeting.review.summary_zh}
                          </p>
                        </div>
                        <div className="rounded-xl border border-white/10 bg-slate-950/70 p-3.5 text-xs space-y-1">
                          <div className="font-bold text-indigo-300">Executive Summary</div>
                          <p className="leading-relaxed text-slate-200">
                            {selectedMeeting.review.summary_en}
                          </p>
                        </div>
                      </div>

                      {(selectedMeeting.review.key_points?.length ?? 0) > 0 && (
                        <div className="rounded-xl border border-white/10 bg-slate-950/70 p-3.5 text-xs">
                          <div className="mb-2 font-bold text-sky-300">{tr('討論重點')}</div>
                          <ul className="list-disc pl-5 space-y-1 text-slate-200">
                            {selectedMeeting.review.key_points!.map((a, i) => (
                              <li key={i}>{a}</li>
                            ))}
                          </ul>
                        </div>
                      )}

                      {(selectedMeeting.review.decisions?.length ?? 0) > 0 && (
                        <div className="rounded-xl border border-white/10 bg-slate-950/70 p-3.5 text-xs">
                          <div className="mb-2 font-bold text-violet-300">{tr('決議事項')}</div>
                          <ul className="list-disc pl-5 space-y-1 text-slate-200">
                            {selectedMeeting.review.decisions!.map((a, i) => (
                              <li key={i}>{a}</li>
                            ))}
                          </ul>
                        </div>
                      )}

                      {selectedMeeting.review.action_items.length > 0 && (
                        <div className="rounded-xl border border-white/10 bg-slate-950/70 p-3.5 text-xs">
                          <div className="mb-2 font-bold text-emerald-300">Action Items</div>
                          <ul className="list-disc pl-5 space-y-1 text-slate-200">
                            {selectedMeeting.review.action_items.map((a, i) => (
                              <li key={i}>{a}</li>
                            ))}
                          </ul>
                        </div>
                      )}

                      {(selectedMeeting.review.open_questions?.length ?? 0) > 0 && (
                        <div className="rounded-xl border border-white/10 bg-slate-950/70 p-3.5 text-xs">
                          <div className="mb-2 font-bold text-amber-300">{tr('待釐清事項')}</div>
                          <ul className="list-disc pl-5 space-y-1 text-slate-200">
                            {selectedMeeting.review.open_questions!.map((a, i) => (
                              <li key={i}>{a}</li>
                            ))}
                          </ul>
                        </div>
                      )}

                      {selectedMeeting.review.minutes_md && (
                        <details className="rounded-xl border border-white/10 bg-slate-950/70 p-3.5 text-xs">
                          <summary className="cursor-pointer font-bold text-indigo-300">{tr('結構化會議紀錄')}</summary>
                          <pre className="mt-2 whitespace-pre-wrap font-sans leading-relaxed text-slate-200">
                            {selectedMeeting.review.minutes_md}
                          </pre>
                        </details>
                      )}

                      {selectedMeeting.review.speaking_review.length > 0 && (
                        <div className="space-y-2">
                          <div className="text-xs font-bold text-amber-300">
                            {tr('我方發言逐句口說復盤（文法修正與道地改寫）')}
                          </div>
                          {selectedMeeting.review.speaking_review.map((item, i) => (
                            <div
                              key={i}
                              className="rounded-xl border border-white/10 bg-slate-950/70 p-3 text-xs space-y-1"
                            >
                              <div>
                                <span className="text-slate-500">{tr('原句：')}</span>
                                <span className="text-slate-300">{item.original}</span>
                              </div>
                              <div>
                                <span className="text-emerald-400">{tr('文法修正：')}</span>
                                <span className="text-emerald-200">{item.corrected}</span>
                              </div>
                              <div>
                                <span className="text-cyan-400">{tr('道地職場表達：')}</span>
                                <span className="font-medium text-cyan-200">
                                  {item.natural_business}
                                </span>
                              </div>
                              <div className="text-[11px] text-slate-400">
                                {item.explanation}
                              </div>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                  )}

                  {/* Utterance List */}
                  <div className="space-y-2">
                    <div className="text-xs font-bold text-slate-300">{tr('完整雙軌逐字稿')}</div>
                    {selectedMeeting.utterances.map((u) => {
                      const style = getSpeakerStyle(u.speaker, u.speaker_label);
                      return (
                        <div
                          key={u.id}
                          className={`rounded-xl border p-3 text-xs ${style.boxClass}`}
                        >
                          <div className="mb-1 flex justify-between text-[10px] text-slate-400">
                            <span className={`font-semibold ${style.badgeClass}`}>
                              {style.label}
                            </span>
                            <span>
                              {new Date(u.timestamp_ms).toLocaleTimeString('zh-TW', {
                                hour12: false,
                              })}
                            </span>
                          </div>
                          <div className="text-slate-200">{u.original}</div>
                          {u.translated && (
                            <div className="mt-1 text-amber-200/90">{u.translated}</div>
                          )}
                        </div>
                      );
                    })}
                  </div>
                </>
              )}
            </div>
          </div>
        )}
      </main>
    </div>
  );
};
