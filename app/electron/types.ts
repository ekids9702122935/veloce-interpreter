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

export const DEFAULT_CONFIG: EngineConfig = {
  source_lang: 'en',
  target_lang: 'zh-TW',
  user_lang: 'zh-TW',
  outgoing_target_lang: 'en',
  asr_provider: 'gemini_live',
  llm_provider: 'gemini',
  tts_provider: 'gemini',
  gemini_api_key: '',
  gemini_model: 'gemini-2.5-flash',
  gemini_live_model: 'gemini-2.5-flash-native-audio-preview-12-2025',
  gemini_tts_model: 'gemini-2.5-flash-preview-tts',
  gemini_voice: 'Kore',
  deepgram_api_key: '',
  assemblyai_api_key: '',
  openai_api_key: '',
  openai_base_url: 'https://api.openai.com/v1',
  openai_model: 'gpt-6-luna',
  openai_asr_model: 'gpt-transcribe',
  openai_tts_model: 'gpt-4o-mini-tts',
  openai_tts_voice: 'alloy',
  groq_api_key: '',
  groq_model: 'llama-3.3-70b-versatile',
  ollama_base_url: 'http://127.0.0.1:11434/v1',
  ollama_model: 'qwen2.5:7b',
  cartesia_api_key: '',
  cartesia_voice_id: 'a0e99841-438c-4a64-b679-ae501e7d6091',
  elevenlabs_api_key: '',
  elevenlabs_model: 'eleven_v4_turbo',
  elevenlabs_voice_id: '21m00Tcm4TlvDq8ikWAM',
  mic_device: null,
  headphone_device: null,
  virtual_mic_device: null,
  system_audio_source: null,
  capture_mic_enabled: true,
  capture_system_enabled: true,
  vad_silence_ms: 450,
  smart_sentence_merge: true,
  multi_speaker_enabled: true,
  user_glossary: '',
  outgoing_dubbing_enabled: false,
  incoming_dubbing_enabled: false,
  ptt_mode: false,
  outgoing_original_mode: 'replace',
  self_monitor_enabled: false,
  self_monitor_volume: 0.6,
  disclosure_enabled: true,
  disclosure_text: '',
  tts_fallback_provider: '',
  dub_fallback_original: true,
  dub_max_backlog_ms: 6000,
  dub_first_audio_timeout_ms: 4000,
  use_cloned_voice: false,
  cloned_voice_id: '',
  cloned_voice_provider: '',
  auto_copilot_on_question: true,
  copilot_mode: 'interview',
};
