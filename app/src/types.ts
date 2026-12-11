import { t as tr } from './i18n';
export interface EngineConfig {
  source_lang: string;
  target_lang: string;
  user_lang: string;
  outgoing_target_lang: string;

  asr_provider: 'gemini_live' | 'gemini' | 'deepgram' | 'assemblyai' | 'openai';
  llm_provider: 'gemini' | 'openai' | 'groq' | 'ollama';
  tts_provider: 'gemini' | 'cartesia' | 'elevenlabs' | 'openai';

  gemini_api_key: string;
  gemini_model: string;
  gemini_live_model: string;
  gemini_tts_model: string;
  gemini_voice: string;

  deepgram_api_key: string;
  assemblyai_api_key: string;

  openai_api_key: string;
  openai_base_url: string;
  openai_model: string;
  openai_asr_model: string;
  openai_tts_model: string;
  openai_tts_voice: string;

  groq_api_key: string;
  groq_model: string;

  ollama_base_url: string;
  ollama_model: string;

  cartesia_api_key: string;
  cartesia_voice_id: string;
  elevenlabs_api_key: string;
  elevenlabs_model: string;
  elevenlabs_voice_id: string;

  mic_device: string | null;
  headphone_device: string | null;
  virtual_mic_device: string | null;
  system_audio_source: string | null;

  capture_mic_enabled: boolean;
  capture_system_enabled: boolean;
  vad_silence_ms: number;
  smart_sentence_merge: boolean;
  multi_speaker_enabled: boolean;
  user_glossary: string;

  outgoing_dubbing_enabled: boolean;
  incoming_dubbing_enabled: boolean;
  ptt_mode: boolean;
  outgoing_original_mode: 'replace' | 'duck' | 'mix';
  self_monitor_enabled: boolean;
  self_monitor_volume: number;
  disclosure_enabled: boolean;
  disclosure_text: string;
  tts_fallback_provider: '' | 'gemini' | 'cartesia' | 'elevenlabs' | 'openai';
  dub_fallback_original: boolean;
  dub_max_backlog_ms: number;
  dub_first_audio_timeout_ms: number;
  use_cloned_voice: boolean;
  cloned_voice_id: string;
  cloned_voice_provider: '' | 'cartesia' | 'elevenlabs';
  auto_copilot_on_question: boolean;
  copilot_mode: 'interview' | 'meeting';
}

export interface AudioDeviceInfo {
  name: string;
  is_default: boolean;
  is_virtual_cable: boolean;
}

export interface RagSnippet {
  document_name: string;
  content: string;
  score: number;
}

export interface RagDocumentInfo {
  id: string;
  name: string;
  chunk_count: number;
  created_at: number;
  embedding_mode: string;
}

export interface TranscriptEntry {
  id: string;
  speaker: 'remote' | 'user';
  speaker_label?: string | null;
  pitch_hz?: number | null;
  intent?: 'question' | 'objection' | 'action' | null;
  original: string;
  translated: string;
  timestamp_ms: number;
  is_final?: boolean;
  latency_ms?: number;
}

export interface SpeakingReviewItem {
  original: string;
  corrected: string;
  natural_business: string;
  explanation: string;
}

export interface MeetingReviewReport {
  summary_zh: string;
  summary_en: string;
  action_items: string[];
  speaking_review: SpeakingReviewItem[];
  /** Meeting-mode reports only (absent on older reports). */
  key_points?: string[];
  decisions?: string[];
  open_questions?: string[];
  minutes_md?: string;
}

export interface MeetingRecord {
  id: string;
  title: string;
  started_at: number;
  ended_at: number | null;
  utterance_count: number;
  has_review: boolean;
}

export interface MeetingPlan {
  id: string;
  title: string;
  kind: 'meeting' | 'interview';
  scheduled_at: number | null;
  participants: string;
  agenda: string;
  background: string;
  notes: string;
  doc_ids: string[];
  status: 'planned' | 'done';
  meeting_id: string | null;
  created_at: number;
  updated_at: number;
}

export interface MeetingDetails {
  meeting: MeetingRecord;
  utterances: TranscriptEntry[];
  review: MeetingReviewReport | null;
}

export interface UsageSnapshot {
  total: Record<string, number>;
  session: Record<string, number>;
  prices: Record<string, number>;
  since: number;
}

export interface ElectronApiBridge {
  getUsage: () => Promise<UsageSnapshot>;
  addUsage: (items: { provider: string; kind: string; amount: number }[]) => Promise<UsageSnapshot>;
  newUsageSession: () => Promise<UsageSnapshot>;
  resetUsage: () => Promise<UsageSnapshot>;
  setUsagePrice: (key: string, price: number | null) => Promise<UsageSnapshot>;
  getDeepgramBalance: () => Promise<{ ok: boolean; message: string }>;
  onUsageUpdated: (cb: (snap: UsageSnapshot) => void) => () => void;

  getEngineWsUrl: () => Promise<string>;
  loadConfig: () => Promise<EngineConfig>;
  saveConfig: (config: EngineConfig) => Promise<EngineConfig>;
  setOverlayClickThrough: (enabled: boolean) => Promise<void>;
  setOverlayOpacity: (opacity: number) => Promise<void>;
  setOverlayContentProtection: (enabled: boolean) => Promise<void>;
  setOverlayPanelOpen: (open: boolean, extra: number) => Promise<void>;
  setOverlayMode: (mode: 'panel' | 'subtitle') => Promise<'panel' | 'subtitle'>;
  toggleOverlay: () => Promise<void>;
  minimizeOverlay: () => Promise<void>;
  quitApp: () => Promise<void>;
  openDashboard: () => Promise<void>;
  openExternalUrl: (url: string) => Promise<void>;

  pickAndIngestRagFiles: () => Promise<RagDocumentInfo[]>;
  ingestRagText: (name: string, text: string) => Promise<RagDocumentInfo>;
  listRagDocuments: () => Promise<RagDocumentInfo[]>;
  deleteRagDocument: (docId: string) => Promise<void>;
  searchRag: (query: string, topK?: number) => Promise<RagSnippet[]>;

  listPlans: () => Promise<MeetingPlan[]>;
  savePlan: (plan: MeetingPlan) => Promise<MeetingPlan>;
  deletePlan: (planId: string) => Promise<void>;
  markPlanStarted: (planId: string, meetingId: string) => Promise<void>;
  startSessionFromPlan: (planId: string | null, mode: 'panel' | 'subtitle') => Promise<void>;
  endSessionToHome: (meetingId: string | null) => Promise<void>;
  onSessionBegin: (
    cb: (payload: { planId: string | null; mode: 'panel' | 'subtitle' }) => void,
  ) => () => void;
  onNavigate: (cb: (payload: { tab: string; meetingId?: string | null }) => void) => () => void;

  createMeeting: (title?: string) => Promise<MeetingRecord>;
  endMeeting: (meetingId: string) => Promise<void>;
  appendUtterance: (meetingId: string, entry: TranscriptEntry) => Promise<void>;
  deleteUtterance: (utteranceId: string) => Promise<void>;
  saveMeetingReview: (meetingId: string, report: MeetingReviewReport) => Promise<void>;
  listMeetings: () => Promise<MeetingRecord[]>;
  getMeetingDetails: (meetingId: string) => Promise<MeetingDetails | null>;
  deleteMeeting: (meetingId: string) => Promise<void>;
  exportMeetingMarkdown: (
    meetingId: string,
    opts?: { labels: Record<string, string>; locale: string },
  ) => Promise<string | null>;

  onShortcutAction: (cb: (action: string) => void) => () => void;
  onConfigUpdated: (cb: (config: EngineConfig) => void) => () => void;
  onOverlayModeChanged: (cb: (mode: 'panel' | 'subtitle') => void) => () => void;
}

declare global {
  interface Window {
    api: ElectronApiBridge;
  }
}

export interface LanguageOption {
  code: string;
  label: string;
}

export const INPUT_LANGUAGE_OPTIONS: LanguageOption[] = [
  { code: 'auto', label: '自動偵測 (Auto)' },
  { code: 'en', label: 'English' },
  { code: 'zh-TW', label: '繁體中文' },
  { code: 'zh-CN', label: '简体中文' },
  { code: 'ja', label: '日本語' },
  { code: 'ko', label: '한국어' },
  { code: 'es', label: 'Español' },
  { code: 'fr', label: 'Français' },
  { code: 'de', label: 'Deutsch' },
  { code: 'vi', label: 'Tiếng Việt' },
  { code: 'th', label: 'ไทย' },
  { code: 'pt', label: 'Português' },
  { code: 'it', label: 'Italiano' },
  { code: 'ru', label: 'Русский' },
  { code: 'id', label: 'Bahasa Indonesia' },
  { code: 'hi', label: 'हिन्दी' },
  { code: 'ar', label: 'العربية' },
];

export const TARGET_LANGUAGE_OPTIONS: LanguageOption[] = INPUT_LANGUAGE_OPTIONS.filter(
  (l) => l.code !== 'auto',
);

export interface SpeakerStyle {
  label: string;
  boxClass: string;
  badgeClass: string;
}

export function getSpeakerStyle(
  speaker: 'remote' | 'user',
  speakerLabel?: string | null,
): SpeakerStyle {
  if (speaker === 'user') {
    return {
      label: tr('我方 Me'),
      boxClass: 'border-cyan-500/25 bg-cyan-950/25',
      badgeClass: 'text-cyan-300',
    };
  }
  const tag = (speakerLabel || 'A').toUpperCase();
  switch (tag) {
    case 'B':
      return {
        label: tr('講者 {0}', ['B']),
        boxClass: 'border-amber-500/25 bg-amber-950/25',
        badgeClass: 'text-amber-300',
      };
    case 'C':
      return {
        label: tr('講者 {0}', ['C']),
        boxClass: 'border-violet-500/25 bg-violet-950/25',
        badgeClass: 'text-violet-300',
      };
    case 'D':
      return {
        label: tr('講者 {0}', ['D']),
        boxClass: 'border-rose-500/25 bg-rose-950/25',
        badgeClass: 'text-rose-300',
      };
    default:
      return {
        label: tr('講者 {0}', [tag]),
        boxClass: 'border-emerald-500/25 bg-emerald-950/25',
        badgeClass: 'text-emerald-300',
      };
  }
}
