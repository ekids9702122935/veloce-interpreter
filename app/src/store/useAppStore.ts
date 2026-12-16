import { t as tr, tEngine, reportLanguageName } from '../i18n';
import { create } from 'zustand';
import type {
  AudioDeviceInfo,
  EngineConfig,
  MeetingPlan,
  MeetingReviewReport,
  RagSnippet,
  TranscriptEntry,
} from '../types';

interface ProviderTestStatus {
  ok: boolean;
  message: string;
  pending?: boolean;
}

export type OverlayTab = 'live' | 'summary' | 'ask';
export type ReplyStance =
  | 'agree'
  | 'disagree'
  | 'clarify'
  | 'followup'
  | 'buy_time'
  | 'example';

export interface DubbingLatency {
  speechToAudioMs: number | null;
  ttsFirstAudioMs: number;
  backlogMs: number;
  provider: string;
}

export interface VirtualMicTest {
  pending: boolean;
  ok: boolean;
  code: string;
  device: string | null;
  pairedInput: string | null;
  peak: number;
  detail: string | null;
}

export interface QaItem {
  id: string;
  question: string;
  answer: string;
  streaming: boolean;
  error: string | null;
  ragSnippets: RagSnippet[];
  createdAt: number;
}

interface AppState {
  wsConnected: boolean;
  engineState: 'idle' | 'running' | 'error';
  loopbackMode: string;
  statusMessage: string | null;

  config: EngineConfig | null;
  inputs: AudioDeviceInfo[];
  outputs: AudioDeviceInfo[];
  vbCableDetected: boolean;
  vbCableName: string | null;

  remoteRms: number;
  userRms: number;
  remoteVad: boolean;
  userVad: boolean;

  currentMeetingId: string | null;
  transcripts: TranscriptEntry[];

  copilotStreaming: boolean;
  copilotText: string;
  copilotError: string | null;
  copilotRagSnippets: RagSnippet[];

  activeOverlayTab: OverlayTab;
  showReplyCard: boolean;
  selectedStance: ReplyStance | null;
  replyAction: 'reply' | 'translate';
  replyStreaming: boolean;
  replyText: string;
  replyError: string | null;
  replyRagSnippets: RagSnippet[];
  lastReplyParams: {
    stance?: ReplyStance | null;
    customQuestion?: string;
    targetUtterance?: string;
    action?: 'reply' | 'translate';
  } | null;

  summaryStreaming: boolean;
  summaryText: string;
  summaryError: string | null;
  liveSummaryUpdatedAt: number | null;
  liveGlossary: string[];
  detectedPromptEntry: TranscriptEntry | null;
  qaItems: QaItem[];

  dubbingStatus: { direction: string; state: string; text?: string } | null;
  virtualMicStatus: { active: boolean; device: string | null; code: string; detail: string | null } | null;
  dubbingLatency: DubbingLatency | null;
  latencyHistory: number[];
  vmicTest: VirtualMicTest | null;
  voiceRecording: { active: boolean; level: number; seconds: number };
  voiceClone: { pending: boolean; action: string; code: string; detail: string | null } | null;
  providerTests: Record<string, ProviderTestStatus>;
  pendingReviews: Record<string, (res: { report?: MeetingReviewReport; error?: string }) => void>;

  pttActive: boolean;
  clickThrough: boolean;
  stealthEnabled: boolean;
  overlayOpacity: number;
  overlayMode: 'panel' | 'subtitle';
  subtitleFontSize: 'normal' | 'large';
  subtitleShowOriginal: boolean;
  aiAssistEnabled: boolean;
  activePlan: MeetingPlan | null;
  activePlanDocNames: string[];
  toggleAiAssist: () => void;

  init: () => Promise<void>;
  updateConfig: (patch: Partial<EngineConfig>) => Promise<void>;
  refreshDevices: () => void;
  startSession: () => Promise<void>;
  stopSession: () => Promise<void>;
  setPtt: (active: boolean) => void;
  setActiveOverlayTab: (tab: OverlayTab) => void;
  setShowReplyCard: (show: boolean) => void;
  dismissDetectedPrompt: () => void;
  triggerReply: (opts?: {
    stance?: ReplyStance | null;
    customQuestion?: string;
    targetUtterance?: string;
    action?: 'reply' | 'translate';
  }) => Promise<void>;
  triggerSummary: () => Promise<void>;
  triggerAsk: (question: string) => Promise<void>;
  triggerCopilot: (customQuestion?: string) => Promise<void>;
  testProvider: (provider: string) => void;
  speakTest: (direction: 'incoming' | 'outgoing', text: string, provider?: string) => void;
  clearDubbing: () => void;
  startVoiceRecord: () => void;
  cancelVoiceRecord: () => void;
  finishVoiceRecord: (consent: boolean, language: string, provider: 'cartesia' | 'elevenlabs') => void;
  deleteClonedVoice: () => void;
  forgetClonedVoice: () => Promise<void>;
  testVirtualMic: () => void;
  requestReview: (
    meetingId: string,
    utterances: TranscriptEntry[],
  ) => Promise<MeetingReviewReport>;
  toggleClickThrough: () => Promise<void>;
  toggleStealth: () => Promise<void>;
  setOverlayOpacity: (opacity: number) => Promise<void>;
  setOverlayMode: (mode: 'panel' | 'subtitle') => Promise<void>;
  toggleOverlayMode: () => Promise<void>;
  toggleSubtitleFontSize: () => void;
  toggleSubtitleShowOriginal: () => void;
}

let wsInstance: WebSocket | null = null;
let initialized = false;
let activeReplyRequestId: string | null = null;
let activeSummaryRequestId: string | null = null;
let lastReplyTriggeredAt = 0;

function sendWs(payload: Record<string, unknown>): void {
  if (wsInstance && wsInstance.readyState === WebSocket.OPEN) {
    wsInstance.send(JSON.stringify(payload));
  }
}

/** Plan details (agenda, JD / company info, participants...) sent to the AI as extra context. */
function planContextSnippet(plan: MeetingPlan | null): RagSnippet | null {
  if (!plan) return null;
  const lines = [
    `Type: ${plan.kind === 'interview' ? 'Job interview' : 'Meeting'}`,
    `Title: ${plan.title}`,
    plan.scheduled_at ? `Scheduled: ${new Date(plan.scheduled_at).toLocaleString()}` : '',
    plan.participants.trim() ? `Participants: ${plan.participants.trim()}` : '',
    plan.agenda.trim() ? `Agenda / goals:\n${plan.agenda.trim()}` : '',
    plan.background.trim()
      ? `${plan.kind === 'interview' ? 'Job description / company info' : 'Background'}:\n${plan.background.trim()}`
      : '',
    plan.notes.trim() ? `Notes:\n${plan.notes.trim()}` : '',
  ].filter(Boolean);
  return { document_name: 'Session plan', content: lines.join('\n'), score: 1 };
}

/** RAG snippets for a query, restricted to the plan's attached documents when it has any. */
async function gatherContext(
  query: string,
  plan: MeetingPlan | null,
  docNames: string[],
): Promise<RagSnippet[]> {
  let rag: RagSnippet[] = [];
  try {
    if (docNames.length > 0) {
      const wide = await window.api.searchRag(query, 12);
      const filtered = wide.filter((r) => docNames.includes(r.document_name));
      rag = (filtered.length > 0 ? filtered : wide).slice(0, 4);
    } else {
      rag = await window.api.searchRag(query, 4);
    }
  } catch {
    rag = [];
  }
  const planSnippet = planContextSnippet(plan);
  return planSnippet ? [planSnippet, ...rag] : rag;
}

function loadOverlayOpacity(): number {
  try {
    const v = Number(localStorage.getItem('veloce.overlayOpacity'));
    if (v >= 0.5 && v <= 1) return v;
  } catch {
    /* ignore */
  }
  return 0.94;
}

function loadAiAssistEnabled(): boolean {
  try {
    return localStorage.getItem('veloce.aiAssistEnabled') !== '0';
  } catch {
    return true;
  }
}

export const useAppStore = create<AppState>((set, get) => ({
  wsConnected: false,
  engineState: 'idle',
  loopbackMode: 'ready',
  statusMessage: null,

  config: null,
  inputs: [],
  outputs: [],
  vbCableDetected: false,
  vbCableName: null,

  remoteRms: 0,
  userRms: 0,
  remoteVad: false,
  userVad: false,

  currentMeetingId: null,
  transcripts: [],

  copilotStreaming: false,
  copilotText: '',
  copilotError: null,
  copilotRagSnippets: [],

  activeOverlayTab: 'live',
  showReplyCard: true,
  selectedStance: null,
  replyAction: 'reply',
  replyStreaming: false,
  replyText: '',
  replyError: null,
  replyRagSnippets: [],
  lastReplyParams: null,

  summaryStreaming: false,
  summaryText: '',
  summaryError: null,
  liveSummaryUpdatedAt: null,
  liveGlossary: [],
  detectedPromptEntry: null,
  qaItems: [],

  dubbingStatus: null,
  virtualMicStatus: null,
  dubbingLatency: null,
  latencyHistory: [],
  vmicTest: null,
  voiceRecording: { active: false, level: 0, seconds: 0 },
  voiceClone: null,
  providerTests: {},
  pendingReviews: {},

  pttActive: false,
  clickThrough: false,
  stealthEnabled: false,
  overlayOpacity: loadOverlayOpacity(),
  overlayMode: 'panel',
  subtitleFontSize: 'normal',
  subtitleShowOriginal: true,
  aiAssistEnabled: loadAiAssistEnabled(),
  activePlan: null,
  activePlanDocNames: [],

  init: async () => {
    if (initialized) return;
    initialized = true;

    const cfg = await window.api.loadConfig();
    set({ config: cfg });

    window.api.onConfigUpdated((updatedCfg) => {
      set({ config: updatedCfg });
      sendWs({ type: 'update_config', config: updatedCfg });
    });

    // Home window started a session (optionally from a plan): load its context, then begin.
    if (!window.location.hash.includes('dashboard')) {
      window.api.onSessionBegin(async ({ planId, mode }) => {
        const st = get();
        if (st.engineState === 'running') return;
        let plan: MeetingPlan | null = null;
        let docNames: string[] = [];
        if (planId) {
          const plans = await window.api.listPlans();
          plan = plans.find((p) => p.id === planId) ?? null;
          if (plan && plan.doc_ids.length > 0) {
            const docs = await window.api.listRagDocuments();
            docNames = docs.filter((d) => plan!.doc_ids.includes(d.id)).map((d) => d.name);
          }
        }
        set({ activePlan: plan, activePlanDocNames: docNames });
        if (plan && get().config) {
          await get().updateConfig({ copilot_mode: plan.kind });
        }
        if (mode === 'subtitle' && get().overlayMode === 'panel') {
          await get().toggleOverlayMode();
        } else if (mode === 'panel' && get().overlayMode === 'subtitle') {
          await get().toggleOverlayMode();
        }
        await get().startSession();
      });
    }

    window.api.onOverlayModeChanged((mode) => {
      set({ overlayMode: mode });
    });

    window.api.onShortcutAction((action) => {
      const state = get();
      if (action === 'trigger_copilot') {
        void state.triggerCopilot();
      } else if (action === 'toggle_outgoing_dubbing' && state.config) {
        void state.updateConfig({
          outgoing_dubbing_enabled: !state.config.outgoing_dubbing_enabled,
        });
      } else if (action === 'toggle_incoming_dubbing' && state.config) {
        void state.updateConfig({
          incoming_dubbing_enabled: !state.config.incoming_dubbing_enabled,
        });
      } else if (action === 'toggle_click_through') {
        void state.toggleClickThrough();
      } else if (action === 'toggle_subtitle_mode') {
        void state.toggleOverlayMode();
      }
    });

    const connectLoop = async () => {
      try {
        const wsUrl = await window.api.getEngineWsUrl();
        const ws = new WebSocket(wsUrl);
        wsInstance = ws;

        ws.onopen = () => {
          set({ wsConnected: true });
          const latest = get().config;
          if (latest) {
            sendWs({ type: 'update_config', config: latest });
          }
          sendWs({ type: 'get_devices' });
        };

        ws.onmessage = (ev) => {
          try {
            const msg = JSON.parse(String(ev.data)) as Record<string, unknown>;
            const kind = String(msg.type);

            if (kind === 'usage_delta') {
              // Both windows receive this event; only the overlay (always running) forwards it to the main
              // process, which owns the persisted totals, so nothing is counted twice.
              if (!window.location.hash.includes('dashboard')) {
                const items = (msg.items as { provider: string; kind: string; amount: number }[]) ?? [];
                if (items.length > 0) void window.api.addUsage(items);
              }
            } else if (kind === 'engine_status') {
              if (
                msg.state === 'running' &&
                get().engineState !== 'running' &&
                !window.location.hash.includes('dashboard')
              ) {
                void window.api.newUsageSession();
              }
              set({
                engineState: msg.state as 'idle' | 'running' | 'error',
                loopbackMode: String(msg.loopback_mode ?? 'ready'),
                statusMessage: tEngine((msg.message as string | null) ?? null) || null,
              });
            } else if (kind === 'devices_list') {
              set({
                inputs: (msg.inputs as AudioDeviceInfo[]) ?? [],
                outputs: (msg.outputs as AudioDeviceInfo[]) ?? [],
                vbCableDetected: Boolean(msg.vb_cable_detected),
                vbCableName: (msg.vb_cable_name as string | null) ?? null,
              });
            } else if (kind === 'audio_levels') {
              set({
                remoteRms: Number(msg.remote_rms ?? 0),
                userRms: Number(msg.user_rms ?? 0),
                remoteVad: Boolean(msg.remote_vad),
                userVad: Boolean(msg.user_vad),
              });
            } else if (kind === 'transcript') {
              const entry = msg.entry as TranscriptEntry;
              const isFinal = Boolean(msg.is_final);
              const latencyMs = Number(msg.latency_ms ?? 0);
              const fullEntry: TranscriptEntry = {
                ...entry,
                is_final: isFinal,
                latency_ms: latencyMs,
              };

              set((prev) => {
                const idx = prev.transcripts.findIndex((t) => t.id === fullEntry.id);
                let nextList: TranscriptEntry[];
                if (idx >= 0) {
                  nextList = [...prev.transcripts];
                  nextList[idx] = fullEntry;
                } else {
                  nextList = [...prev.transcripts.slice(-99), fullEntry];
                }
                return { transcripts: nextList };
              });

              const mid = get().currentMeetingId;
              if (isFinal && mid) {
                void window.api.appendUtterance(mid, fullEntry);
              }

              // Proactive question detection (only auto-fire LLM on genuine >=5-word questions with 10s cooldown so subtitle translation stays blazing fast!)
              const curCfg = get().config;
              const wordCount = fullEntry.original.trim().split(/\s+/).length;
              const isClearQuestion =
                (fullEntry.intent === 'question' ||
                  /[?？]$/.test(fullEntry.original.trim()) ||
                  /[?？]$/.test(fullEntry.translated.trim())) &&
                (wordCount >= 5 || fullEntry.original.trim().length >= 14);

              if (
                get().aiAssistEnabled &&
                isFinal &&
                fullEntry.speaker === 'remote' &&
                isClearQuestion
              ) {
                const stateNow = get();
                const recentlyGenerated =
                  Boolean(stateNow.replyText) && Date.now() - lastReplyTriggeredAt < 10_000;

                if (curCfg?.auto_copilot_on_question && !stateNow.replyStreaming && !recentlyGenerated) {
                  set({ detectedPromptEntry: null });
                  void stateNow.triggerReply({
                    targetUtterance: `${fullEntry.original} (${fullEntry.translated})`,
                    customQuestion: fullEntry.original,
                    stance: stateNow.selectedStance,
                    action: 'reply',
                  });
                } else {
                  set({ detectedPromptEntry: fullEntry });
                }
              }
            } else if (kind === 'live_summary') {
              const md = String(msg.summary_markdown ?? '').trim();
              const glossary = ((msg.glossary as string[]) ?? []).slice(0, 28);
              const updatedAt = Number(msg.updated_at_ms ?? Date.now());
              if (md && !get().summaryStreaming) {
                set({
                  summaryText: md,
                  summaryError: null,
                  liveGlossary: glossary,
                  liveSummaryUpdatedAt: updatedAt,
                });
              } else if (glossary.length > 0) {
                set({ liveGlossary: glossary });
              }
            } else if (kind === 'transcript_remove') {
              const removeId = String(msg.id);
              set((prev) => ({
                transcripts: prev.transcripts.filter((t) => t.id !== removeId),
              }));
              void window.api.deleteUtterance(removeId);
            } else if (kind === 'copilot_chunk') {
              const rid = String(msg.request_id);
              const delta = String(msg.delta ?? '');
              const done = Boolean(msg.done);
              const error = tEngine((msg.error as string | null) ?? null) || null;

              if (rid.startsWith('sum_')) {
                if (rid !== activeSummaryRequestId) return;
                set((prev) => ({
                  summaryText: prev.summaryText + delta,
                  summaryStreaming: !done,
                  summaryError: error,
                  liveSummaryUpdatedAt: done ? Date.now() : prev.liveSummaryUpdatedAt,
                }));
              } else if (rid.startsWith('ask_')) {
                set((prev) => ({
                  qaItems: prev.qaItems.map((item) =>
                    item.id === rid
                      ? {
                          ...item,
                          answer: item.answer + delta,
                          streaming: !done,
                          error,
                        }
                      : item,
                  ),
                }));
              } else {
                if (rid !== activeReplyRequestId) return;
                set((prev) => ({
                  replyText: prev.replyText + delta,
                  replyStreaming: !done,
                  replyError: error,
                  copilotText: prev.copilotText + delta,
                  copilotStreaming: !done,
                  copilotError: error,
                }));
              }
            } else if (kind === 'dubbing_status') {
              set({
                dubbingStatus: {
                  direction: String(msg.direction),
                  state: String(msg.state),
                  text: tEngine((msg.text as string | undefined) ?? undefined) || undefined,
                },
              });
            } else if (kind === 'voice_record_level') {
              set((prev) =>
                prev.voiceRecording.active
                  ? {
                      voiceRecording: {
                        active: true,
                        level: Number(msg.level ?? 0),
                        seconds: Number(msg.seconds ?? 0),
                      },
                    }
                  : {},
              );
            } else if (kind === 'voice_clone_result') {
              const action = String(msg.action ?? '');
              const ok = Boolean(msg.ok);
              set({
                voiceRecording: { active: false, level: 0, seconds: 0 },
                voiceClone: {
                  pending: false,
                  action,
                  code: String(msg.code ?? ''),
                  detail: (msg.detail as string | null) ?? null,
                },
              });
              const id = (msg.voice_id as string | null) ?? '';
              const provider = (msg.provider === 'elevenlabs' ? 'elevenlabs' : 'cartesia') as
                | 'cartesia'
                | 'elevenlabs';
              if (action === 'clone' && ok && id) {
                // Keep only the provider-side id; the recording itself never leaves memory.
                void get().updateConfig({
                  cloned_voice_id: id,
                  cloned_voice_provider: provider,
                  use_cloned_voice: true,
                  disclosure_enabled: true,
                  tts_provider: provider,
                });
              } else if (action === 'clone' && msg.code === 'needs_verification' && id) {
                // The voice exists but cannot be used until verified; keep the id so it can be deleted.
                void get().updateConfig({
                  cloned_voice_id: id,
                  cloned_voice_provider: provider,
                  use_cloned_voice: false,
                });
              } else if (action === 'delete' && ok) {
                void get().updateConfig({ cloned_voice_id: '', use_cloned_voice: false });
              }
            } else if (kind === 'virtual_mic_status') {
              set({
                virtualMicStatus: {
                  active: Boolean(msg.active),
                  device: (msg.device as string | null) ?? null,
                  code: String(msg.code ?? ''),
                  detail: (msg.detail as string | null) ?? null,
                },
              });
            } else if (kind === 'dubbing_latency') {
              if (msg.direction === 'outgoing') {
                const total = (msg.speech_to_audio_ms as number | null) ?? null;
                set((prev) => ({
                  dubbingLatency: {
                    speechToAudioMs: total,
                    ttsFirstAudioMs: Number(msg.tts_first_audio_ms ?? 0),
                    backlogMs: Number(msg.backlog_ms ?? 0),
                    provider: String(msg.provider ?? ''),
                  },
                  latencyHistory:
                    total === null ? prev.latencyHistory : [...prev.latencyHistory, total].slice(-10),
                }));
              }
            } else if (kind === 'virtual_mic_test_result') {
              set({
                vmicTest: {
                  pending: false,
                  ok: Boolean(msg.ok),
                  code: String(msg.code ?? ''),
                  device: (msg.device as string | null) ?? null,
                  pairedInput: (msg.paired_input as string | null) ?? null,
                  peak: Number(msg.peak ?? 0),
                  detail: (msg.detail as string | null) ?? null,
                },
              });
            } else if (kind === 'provider_test_result') {
              const provider = String(msg.provider);
              set((prev) => ({
                providerTests: {
                  ...prev.providerTests,
                  [provider]: {
                    ok: Boolean(msg.ok),
                    message: tEngine(String(msg.message ?? '')),
                  },
                },
              }));
            } else if (kind === 'review_result') {
              const rid = String(msg.request_id);
              const cb = get().pendingReviews[rid];
              if (cb) {
                cb({
                  report: msg.report as MeetingReviewReport | undefined,
                  error: tEngine((msg.error as string | undefined) ?? undefined) || undefined,
                });
                set((prev) => {
                  const next = { ...prev.pendingReviews };
                  delete next[rid];
                  return { pendingReviews: next };
                });
              }
            }
          } catch (err) {
            console.error('WS parse error:', err);
          }
        };

        ws.onclose = () => {
          set({ wsConnected: false });
          setTimeout(() => void connectLoop(), 2000);
        };
      } catch (err) {
        set({
          wsConnected: false,
          statusMessage: err instanceof Error ? err.message : String(err),
        });
        setTimeout(() => void connectLoop(), 2500);
      }
    };

    void connectLoop();
  },

  updateConfig: async (patch) => {
    const cur = get().config;
    if (!cur) return;
    const next = { ...cur, ...patch };
    set({ config: next });
    await window.api.saveConfig(next);
    sendWs({ type: 'update_config', config: next });
  },

  refreshDevices: () => {
    sendWs({ type: 'get_devices' });
  },

  startSession: async () => {
    const cfg = get().config;
    if (cfg) {
      sendWs({ type: 'update_config', config: cfg });
    }
    const plan = get().activePlan;
    const meeting = await window.api.createMeeting(plan?.title);
    if (plan) void window.api.markPlanStarted(plan.id, meeting.id);
    set({
      currentMeetingId: meeting.id,
      transcripts: [],
      statusMessage: null,
      summaryText: '',
      summaryError: null,
      liveSummaryUpdatedAt: null,
      liveGlossary: [],
      detectedPromptEntry: null,
    });
    sendWs({ type: 'start_session' });
  },

  stopSession: async () => {
    sendWs({ type: 'stop_session' });
    const mid = get().currentMeetingId;
    if (mid) {
      await window.api.endMeeting(mid);
    }
    // The overlay hands control back to the home window, which shows the finished record.
    if (!window.location.hash.includes('dashboard')) {
      set({ activePlan: null, activePlanDocNames: [] });
      void window.api.endSessionToHome(mid ?? null);
    }
  },

  setPtt: (active) => {
    set({ pttActive: active });
    sendWs({ type: 'set_ptt', active });
  },

  setActiveOverlayTab: (tab) => {
    set({ activeOverlayTab: tab });
    if (
      tab === 'summary' &&
      !get().summaryText &&
      !get().summaryStreaming &&
      get().transcripts.length > 0
    ) {
      void get().triggerSummary();
    }
  },

  setShowReplyCard: (show) => {
    set({ showReplyCard: show });
  },

  dismissDetectedPrompt: () => {
    set({ detectedPromptEntry: null });
  },

  triggerReply: async (opts = {}) => {
    // Explicit 'translate' (user typed Chinese to convert) still works when AI suggestions are off.
    if (!get().aiAssistEnabled && opts.action !== 'translate') return;
    const cfg = get().config;
    const mode = cfg?.copilot_mode ?? 'interview';
    const action = opts.action ?? 'reply';
    const stance = opts.stance === undefined ? null : opts.stance;
    const lastRemote = [...get().transcripts]
      .reverse()
      .find((t) => t.speaker === 'remote');
    const targetUtterance =
      opts.targetUtterance ??
      (lastRemote ? `${lastRemote.original} (${lastRemote.translated})` : undefined);
    const query = (opts.customQuestion ?? lastRemote?.original ?? '').trim();

    const ragSnippets = await gatherContext(
      query || 'experience project summary',
      get().activePlan,
      get().activePlanDocNames,
    );

    const requestId = `reply_${Date.now()}`;
    activeReplyRequestId = requestId;
    lastReplyTriggeredAt = Date.now();
    set({
      showReplyCard: true,
      detectedPromptEntry: null,
      selectedStance: stance,
      replyAction: action,
      replyStreaming: true,
      replyText: '',
      replyError: null,
      replyRagSnippets: ragSnippets,
      lastReplyParams: {
        stance,
        customQuestion: opts.customQuestion,
        targetUtterance,
        action,
      },
      copilotStreaming: true,
      copilotText: '',
      copilotError: null,
      copilotRagSnippets: ragSnippets,
    });

    sendWs({
      type: 'trigger_copilot',
      request_id: requestId,
      mode,
      action,
      stance,
      target_utterance: targetUtterance ?? null,
      rag_context: ragSnippets,
      custom_question: opts.customQuestion?.trim() || null,
    });
  },

  triggerSummary: async () => {
    const cfg = get().config;
    const mode = cfg?.copilot_mode ?? 'meeting';
    const requestId = `sum_${Date.now()}`;
    activeSummaryRequestId = requestId;
    set({
      activeOverlayTab: 'summary',
      summaryStreaming: true,
      summaryText: '',
      summaryError: null,
    });

    sendWs({
      type: 'trigger_copilot',
      request_id: requestId,
      mode,
      action: 'summary',
      stance: null,
      target_utterance: null,
      rag_context: planContextSnippet(get().activePlan) ? [planContextSnippet(get().activePlan)!] : [],
      custom_question: null,
    });
  },

  triggerAsk: async (question) => {
    const trimmed = question.trim();
    if (!trimmed) return;
    const cfg = get().config;
    const mode = cfg?.copilot_mode ?? 'interview';

    const ragSnippets = await gatherContext(trimmed, get().activePlan, get().activePlanDocNames);

    const requestId = `ask_${Date.now()}`;
    const newItem: QaItem = {
      id: requestId,
      question: trimmed,
      answer: '',
      streaming: true,
      error: null,
      ragSnippets,
      createdAt: Date.now(),
    };

    set((prev) => ({
      activeOverlayTab: 'ask',
      qaItems: [...prev.qaItems, newItem],
    }));

    sendWs({
      type: 'trigger_copilot',
      request_id: requestId,
      mode,
      action: 'ask',
      stance: null,
      target_utterance: null,
      rag_context: ragSnippets,
      custom_question: trimmed,
    });
  },

  triggerCopilot: async (customQuestion) => {
    await get().triggerReply({
      customQuestion,
      targetUtterance: customQuestion,
      action: 'reply',
    });
  },

  testProvider: (provider) => {
    const setStatus = (st: ProviderTestStatus) =>
      set((prev) => ({ providerTests: { ...prev.providerTests, [provider]: st } }));
    if (!wsInstance || wsInstance.readyState !== WebSocket.OPEN) {
      setStatus({ ok: false, message: tr('尚未連線到音訊引擎，請稍候再試') });
      return;
    }
    const cfg = get().config;
    if (cfg) {
      sendWs({ type: 'update_config', config: cfg });
    }
    setStatus({ ok: false, pending: true, message: tr('測試中…') });
    sendWs({ type: 'test_provider', provider });
    // If the engine never answers, say so instead of leaving the button looking dead.
    setTimeout(() => {
      if (get().providerTests[provider]?.pending) {
        setStatus({ ok: false, message: tr('沒有收到引擎回應（逾時），請確認網路後再試') });
      }
    }, 20_000);
  },

  speakTest: (direction, text, provider) => {
    const cfg = get().config;
    if (cfg) {
      sendWs({ type: 'update_config', config: cfg });
    }
    sendWs({ type: 'speak_test', direction, text, provider });
  },

  startVoiceRecord: () => {
    set({
      voiceClone: null,
      voiceRecording: { active: true, level: 0, seconds: 0 },
    });
    sendWs({ type: 'update_config', config: get().config });
    sendWs({ type: 'voice_record_start' });
  },

  cancelVoiceRecord: () => {
    set({ voiceRecording: { active: false, level: 0, seconds: 0 } });
    sendWs({ type: 'voice_record_cancel' });
  },

  finishVoiceRecord: (consent, language, provider) => {
    set({
      voiceRecording: { active: false, level: 0, seconds: 0 },
      voiceClone: { pending: true, action: 'clone', code: '', detail: null },
    });
    sendWs({ type: 'update_config', config: get().config });
    sendWs({ type: 'voice_record_stop', consent, language, provider });
  },

  deleteClonedVoice: () => {
    const cfg = get().config;
    const id = cfg?.cloned_voice_id;
    if (!cfg || !id) return;
    set({ voiceClone: { pending: true, action: 'delete', code: '', detail: null } });
    sendWs({ type: 'update_config', config: cfg });
    sendWs({
      type: 'delete_cloned_voice',
      voice_id: id,
      provider: cfg.cloned_voice_provider || 'cartesia',
    });
  },

  forgetClonedVoice: async () => {
    set({ voiceClone: null });
    await get().updateConfig({ cloned_voice_id: '', use_cloned_voice: false });
  },

  clearDubbing: () => {
    sendWs({ type: 'clear_dubbing' });
  },

  testVirtualMic: () => {
    const cfg = get().config;
    if (cfg) {
      sendWs({ type: 'update_config', config: cfg });
    }
    set({ vmicTest: { pending: true, ok: false, code: '', device: null, pairedInput: null, peak: 0, detail: null } });
    sendWs({ type: 'test_virtual_mic' });
    setTimeout(() => {
      const cur = get().vmicTest;
      if (cur?.pending) {
        set({ vmicTest: { ...cur, pending: false, code: 'timeout' } });
      }
    }, 15_000);
  },

  requestReview: (meetingId, utterances) => {
    const requestId = `rev_${Date.now()}`;
    return new Promise<MeetingReviewReport>((resolve, reject) => {
      set((prev) => ({
        pendingReviews: {
          ...prev.pendingReviews,
          [requestId]: async (res) => {
            if (res.report) {
              await window.api.saveMeetingReview(meetingId, res.report);
              resolve(res.report);
            } else {
              reject(new Error(res.error || tr('生成復盤報告失敗')));
            }
          },
        },
      }));
      sendWs({
        type: 'generate_review',
        request_id: requestId,
        utterances,
        mode: get().config?.copilot_mode === 'meeting' ? 'meeting' : 'interview',
        report_lang: reportLanguageName(),
      });
    });
  },

  toggleClickThrough: async () => {
    const next = !get().clickThrough;
    set({ clickThrough: next });
    await window.api.setOverlayClickThrough(next);
  },

  toggleStealth: async () => {
    const next = !get().stealthEnabled;
    set({ stealthEnabled: next });
    await window.api.setOverlayContentProtection(next);
  },

  setOverlayOpacity: async (opacity) => {
    try {
      localStorage.setItem('veloce.overlayOpacity', String(opacity));
    } catch {
      /* ignore */
    }
    set({ overlayOpacity: opacity });
    await window.api.setOverlayOpacity(opacity);
  },

  setOverlayMode: async (mode) => {
    const actual = await window.api.setOverlayMode(mode);
    set({ overlayMode: actual });
  },

  toggleOverlayMode: async () => {
    const next = get().overlayMode === 'panel' ? 'subtitle' : 'panel';
    const actual = await window.api.setOverlayMode(next);
    set({ overlayMode: actual });
  },

  toggleSubtitleFontSize: () => {
    set((prev) => ({
      subtitleFontSize: prev.subtitleFontSize === 'normal' ? 'large' : 'normal',
    }));
  },

  toggleAiAssist: () => {
    const next = !get().aiAssistEnabled;
    try {
      localStorage.setItem('veloce.aiAssistEnabled', next ? '1' : '0');
    } catch {
      /* ignore */
    }
    set(
      next
        ? { aiAssistEnabled: true }
        : { aiAssistEnabled: false, showReplyCard: false, detectedPromptEntry: null },
    );
  },

  toggleSubtitleShowOriginal: () => {
    set((prev) => ({
      subtitleShowOriginal: !prev.subtitleShowOriginal,
    }));
  },
}));
