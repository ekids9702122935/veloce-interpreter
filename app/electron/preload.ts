import { contextBridge, ipcRenderer } from 'electron';
import type {
  EngineConfig,
  MeetingDetails,
  MeetingRecord,
  MeetingReviewReport,
  RagDocumentInfo,
  RagSnippet,
  TranscriptEntry,
} from './types';

export const electronApi = {
  getEngineWsUrl: (): Promise<string> => ipcRenderer.invoke('engine:get-ws-url'),
  loadConfig: (): Promise<EngineConfig> => ipcRenderer.invoke('config:load'),
  saveConfig: (config: EngineConfig): Promise<EngineConfig> =>
    ipcRenderer.invoke('config:save', config),

  setOverlayClickThrough: (enabled: boolean): Promise<void> =>
    ipcRenderer.invoke('overlay:set-click-through', enabled),
  setOverlayOpacity: (opacity: number): Promise<void> =>
    ipcRenderer.invoke('overlay:set-opacity', opacity),
  setOverlayContentProtection: (enabled: boolean): Promise<void> =>
    ipcRenderer.invoke('overlay:set-content-protection', enabled),
  setOverlayPanelOpen: (open: boolean, extra: number): Promise<void> =>
    ipcRenderer.invoke('overlay:set-panel-open', open, extra),
  setOverlayMode: (mode: 'panel' | 'subtitle'): Promise<'panel' | 'subtitle'> =>
    ipcRenderer.invoke('overlay:set-mode', mode),
  toggleOverlay: (): Promise<void> => ipcRenderer.invoke('overlay:toggle'),
  minimizeOverlay: (): Promise<void> => ipcRenderer.invoke('overlay:minimize'),
  listPlans: () => ipcRenderer.invoke('plans:list'),
  savePlan: (plan: unknown) => ipcRenderer.invoke('plans:save', plan),
  deletePlan: (planId: string): Promise<void> => ipcRenderer.invoke('plans:delete', planId),
  markPlanStarted: (planId: string, meetingId: string): Promise<void> =>
    ipcRenderer.invoke('plans:mark-started', { planId, meetingId }),
  startSessionFromPlan: (planId: string | null, mode: 'panel' | 'subtitle'): Promise<void> =>
    ipcRenderer.invoke('session:start-from-plan', { planId, mode }),
  endSessionToHome: (meetingId: string | null): Promise<void> =>
    ipcRenderer.invoke('session:end-to-home', meetingId),
  onSessionBegin: (cb: (payload: { planId: string | null; mode: 'panel' | 'subtitle' }) => void) => {
    const handler = (_e: unknown, p: { planId: string | null; mode: 'panel' | 'subtitle' }) => cb(p);
    ipcRenderer.on('session:begin', handler);
    return () => ipcRenderer.removeListener('session:begin', handler);
  },
  onNavigate: (cb: (payload: { tab: string; meetingId?: string | null }) => void) => {
    const handler = (_e: unknown, p: { tab: string; meetingId?: string | null }) => cb(p);
    ipcRenderer.on('nav:go', handler);
    return () => ipcRenderer.removeListener('nav:go', handler);
  },
  quitApp: (): Promise<void> => ipcRenderer.invoke('app:quit'),
  openDashboard: (): Promise<void> => ipcRenderer.invoke('dashboard:open'),
  openExternalUrl: (url: string): Promise<void> =>
    ipcRenderer.invoke('shell:open-external', url),

  // RAG
  pickAndIngestRagFiles: (): Promise<RagDocumentInfo[]> =>
    ipcRenderer.invoke('rag:pick-and-ingest'),
  ingestRagText: (name: string, text: string): Promise<RagDocumentInfo> =>
    ipcRenderer.invoke('rag:ingest-text', { name, text }),
  listRagDocuments: (): Promise<RagDocumentInfo[]> => ipcRenderer.invoke('rag:list'),
  deleteRagDocument: (docId: string): Promise<void> =>
    ipcRenderer.invoke('rag:delete', docId),
  searchRag: (query: string, topK = 4): Promise<RagSnippet[]> =>
    ipcRenderer.invoke('rag:search', { query, topK }),

  // Meetings & Review
  createMeeting: (title?: string): Promise<MeetingRecord> =>
    ipcRenderer.invoke('meetings:create', title),
  endMeeting: (meetingId: string): Promise<void> =>
    ipcRenderer.invoke('meetings:end', meetingId),
  appendUtterance: (meetingId: string, entry: TranscriptEntry): Promise<void> =>
    ipcRenderer.invoke('meetings:append-utterance', { meetingId, entry }),
  deleteUtterance: (utteranceId: string): Promise<void> =>
    ipcRenderer.invoke('meetings:delete-utterance', utteranceId),
  saveMeetingReview: (
    meetingId: string,
    report: MeetingReviewReport,
  ): Promise<void> =>
    ipcRenderer.invoke('meetings:save-review', { meetingId, report }),
  listMeetings: (): Promise<MeetingRecord[]> => ipcRenderer.invoke('meetings:list'),
  getMeetingDetails: (meetingId: string): Promise<MeetingDetails | null> =>
    ipcRenderer.invoke('meetings:details', meetingId),
  deleteMeeting: (meetingId: string): Promise<void> =>
    ipcRenderer.invoke('meetings:delete', meetingId),
  exportMeetingMarkdown: (
    meetingId: string,
    opts?: { labels: Record<string, string>; locale: string },
  ): Promise<string | null> => ipcRenderer.invoke('meetings:export-md', meetingId, opts),

  // API usage metering
  getUsage: (): Promise<unknown> => ipcRenderer.invoke('usage:get'),
  addUsage: (items: { provider: string; kind: string; amount: number }[]): Promise<unknown> =>
    ipcRenderer.invoke('usage:add', items),
  newUsageSession: (): Promise<unknown> => ipcRenderer.invoke('usage:new-session'),
  resetUsage: (): Promise<unknown> => ipcRenderer.invoke('usage:reset'),
  setUsagePrice: (key: string, price: number | null): Promise<unknown> =>
    ipcRenderer.invoke('usage:set-price', key, price),
  getDeepgramBalance: (): Promise<{ ok: boolean; message: string }> =>
    ipcRenderer.invoke('usage:deepgram-balance'),
  onUsageUpdated: (cb: (snap: unknown) => void): (() => void) => {
    const handler = (_evt: Electron.IpcRendererEvent, snap: unknown) => cb(snap);
    ipcRenderer.on('usage:updated', handler);
    return () => ipcRenderer.removeListener('usage:updated', handler);
  },

  // Global shortcut notifications from main process
  onShortcutAction: (cb: (action: string) => void): (() => void) => {
    const handler = (_evt: Electron.IpcRendererEvent, action: string) => cb(action);
    ipcRenderer.on('shortcut:action', handler);
    return () => ipcRenderer.removeListener('shortcut:action', handler);
  },
  onConfigUpdated: (cb: (config: EngineConfig) => void): (() => void) => {
    const handler = (_evt: Electron.IpcRendererEvent, cfg: EngineConfig) => cb(cfg);
    ipcRenderer.on('config:updated', handler);
    return () => ipcRenderer.removeListener('config:updated', handler);
  },
  onOverlayModeChanged: (
    cb: (mode: 'panel' | 'subtitle') => void,
  ): (() => void) => {
    const handler = (
      _evt: Electron.IpcRendererEvent,
      mode: 'panel' | 'subtitle',
    ) => cb(mode);
    ipcRenderer.on('overlay:mode-changed', handler);
    return () => ipcRenderer.removeListener('overlay:mode-changed', handler);
  },
};

contextBridge.exposeInMainWorld('api', electronApi);
