import {
  app,
  BrowserWindow,
  dialog,
  globalShortcut,
  ipcMain,
  screen,
  shell,
} from 'electron';
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { SecretsStore } from './secrets';
import { RustSidecar } from './sidecar';
import { LocalStorage } from './storage';
import { UsageStore, fetchDeepgramBalance, type UsageItem } from './usage';
import { DEFAULT_CONFIG, type EngineConfig } from './types';

let overlayWin: BrowserWindow | null = null;
let dashboardWin: BrowserWindow | null = null;
let overlayMode: 'panel' | 'subtitle' = 'panel';
let savedPanelBounds: Electron.Rectangle | null = null;

const sidecar = new RustSidecar();
let secretsStore: SecretsStore;
let usageStore: UsageStore;
let storage: LocalStorage;
let currentConfig: EngineConfig = { ...DEFAULT_CONFIG };
let engineWsUrl = '';

function getConfigPath(): string {
  return path.join(app.getPath('userData'), 'config.json');
}

function loadMergedConfig(): EngineConfig {
  let nonSecret: Partial<EngineConfig> & { _v2_flash_migrated?: boolean } = {};
  const cfgPath = getConfigPath();
  if (fs.existsSync(cfgPath)) {
    try {
      nonSecret = JSON.parse(fs.readFileSync(cfgPath, 'utf8')) as Partial<EngineConfig> & {
        _v2_flash_migrated?: boolean;
      };
      // One-time upgrade from legacy default flash-lite to zero-thinking high-accuracy gemini-2.5-flash
      if (!nonSecret._v2_flash_migrated) {
        if (!nonSecret.gemini_model || nonSecret.gemini_model === 'gemini-2.5-flash-lite') {
          nonSecret.gemini_model = 'gemini-2.5-flash';
        }
        nonSecret._v2_flash_migrated = true;
        fs.writeFileSync(cfgPath, JSON.stringify(nonSecret, null, 2), 'utf8');
      }
    } catch {
      nonSecret = {};
    }
  }
  const secrets = secretsStore.load();
  return {
    ...DEFAULT_CONFIG,
    ...nonSecret,
    gemini_api_key: secrets.gemini_api_key,
    deepgram_api_key: secrets.deepgram_api_key,
    assemblyai_api_key: secrets.assemblyai_api_key,
    openai_api_key: secrets.openai_api_key,
    groq_api_key: secrets.groq_api_key,
    cartesia_api_key: secrets.cartesia_api_key,
    elevenlabs_api_key: secrets.elevenlabs_api_key,
  };
}

function saveSplitConfig(cfg: EngineConfig): EngineConfig {
  secretsStore.save({
    gemini_api_key: cfg.gemini_api_key,
    deepgram_api_key: cfg.deepgram_api_key,
    assemblyai_api_key: cfg.assemblyai_api_key,
    openai_api_key: cfg.openai_api_key,
    groq_api_key: cfg.groq_api_key,
    cartesia_api_key: cfg.cartesia_api_key,
    elevenlabs_api_key: cfg.elevenlabs_api_key,
  });

  const nonSecret: Record<string, unknown> = { ...cfg, _v2_flash_migrated: true };
  delete nonSecret.gemini_api_key;
  delete nonSecret.deepgram_api_key;
  delete nonSecret.assemblyai_api_key;
  delete nonSecret.openai_api_key;
  delete nonSecret.groq_api_key;
  delete nonSecret.cartesia_api_key;
  delete nonSecret.elevenlabs_api_key;

  fs.mkdirSync(app.getPath('userData'), { recursive: true });
  fs.writeFileSync(getConfigPath(), JSON.stringify(nonSecret, null, 2), 'utf8');
  currentConfig = cfg;

  for (const win of [overlayWin, dashboardWin]) {
    if (win && !win.isDestroyed()) {
      win.webContents.send('config:updated', cfg);
    }
  }
  return cfg;
}

function getWindowUrl(routeHash: string): string {
  if (!app.isPackaged) {
    return `http://localhost:5173/#/${routeHash}`;
  }
  const htmlPath = path.join(__dirname, '../dist/index.html');
  return `${pathToFileURL(htmlPath).href}#/${routeHash}`;
}

function createOverlayWindow(): BrowserWindow {
  const win = new BrowserWindow({
    width: 470,
    height: 600,
    minWidth: 360,
    minHeight: 320,
    frame: false,
    transparent: true,
    alwaysOnTop: true,
    skipTaskbar: false,
    show: false,
    resizable: true,
    hasShadow: false,
    webPreferences: {
      preload: path.join(__dirname, 'preload.cjs'),
      contextIsolation: true,
      nodeIntegration: false,
    },
  });

  // Privacy mode (hide overlay from screen capture) is opt-in; the user toggles it from the overlay.
  win.setContentProtection(false);
  win.setAlwaysOnTop(true, 'screen-saver');
  win.loadURL(getWindowUrl('overlay'));

  win.on('closed', () => {
    overlayWin = null;
  });
  return win;
}

// The overlay is always-on-top at the 'screen-saver' level, and Windows ignores relative
// levels, so a second topmost window can end up behind it. While settings is open we drop
// the overlay out of the topmost band and keep settings topmost instead.
function restoreOverlayTop(): void {
  if (overlayWin && !overlayWin.isDestroyed()) overlayWin.setAlwaysOnTop(true, 'screen-saver');
}

function raiseDashboard(win: BrowserWindow): void {
  if (overlayWin && !overlayWin.isDestroyed()) overlayWin.setAlwaysOnTop(false);
  if (win.isMinimized()) win.restore();
  win.show();
  win.setAlwaysOnTop(true, 'screen-saver');
  win.moveTop();
  win.focus();
}

function createDashboardWindow(): BrowserWindow {
  if (dashboardWin && !dashboardWin.isDestroyed()) {
    raiseDashboard(dashboardWin);
    return dashboardWin;
  }
  const win = new BrowserWindow({
    width: 1120,
    height: 780,
    minWidth: 900,
    minHeight: 640,
    title: 'Veloce — 主控台與設定',
    backgroundColor: '#0b0e14',
    webPreferences: {
      preload: path.join(__dirname, 'preload.cjs'),
      contextIsolation: true,
      nodeIntegration: false,
    },
  });
  win.setMenuBarVisibility(false);
  win.loadURL(getWindowUrl('dashboard'));
  win.on('minimize', () => {
    win.setAlwaysOnTop(false);
    restoreOverlayTop();
  });
  win.on('closed', () => {
    restoreOverlayTop();
    dashboardWin = null;
    // Closing the home window while no session is running quits the app.
    if (!overlayWin || overlayWin.isDestroyed() || !overlayWin.isVisible()) app.quit();
  });
  win.once('ready-to-show', () => raiseDashboard(win));
  dashboardWin = win;
  raiseDashboard(win);
  return win;
}

function registerShortcuts(): void {
  const broadcast = (action: string) => {
    if (overlayWin && !overlayWin.isDestroyed()) {
      overlayWin.webContents.send('shortcut:action', action);
    }
    if (dashboardWin && !dashboardWin.isDestroyed()) {
      dashboardWin.webContents.send('shortcut:action', action);
    }
  };

  globalShortcut.register('CommandOrControl+Shift+H', () => {
    if (!overlayWin || overlayWin.isDestroyed()) {
      overlayWin = createOverlayWindow();
      overlayWin.show();
      return;
    }
    if (overlayWin.isVisible()) {
      overlayWin.hide();
    } else {
      overlayWin.show();
    }
  });
  globalShortcut.register('CommandOrControl+Shift+Space', () =>
    broadcast('trigger_copilot'),
  );
  globalShortcut.register('CommandOrControl+Shift+D', () =>
    broadcast('toggle_outgoing_dubbing'),
  );
  globalShortcut.register('CommandOrControl+Shift+L', () =>
    broadcast('toggle_incoming_dubbing'),
  );
  globalShortcut.register('CommandOrControl+Shift+P', () =>
    broadcast('toggle_click_through'),
  );
  globalShortcut.register('CommandOrControl+Shift+S', () =>
    broadcast('toggle_subtitle_mode'),
  );
}

function registerIpc(): void {
  ipcMain.handle('engine:get-ws-url', async () => {
    if (!engineWsUrl) {
      engineWsUrl = await sidecar.start();
    }
    return engineWsUrl;
  });

  ipcMain.handle('usage:get', () => usageStore.get());
  ipcMain.handle('usage:add', (_e, items: UsageItem[]) => {
    const snap = usageStore.add(Array.isArray(items) ? items : []);
    if (dashboardWin && !dashboardWin.isDestroyed()) dashboardWin.webContents.send('usage:updated', snap);
    return snap;
  });
  ipcMain.handle('usage:new-session', () => {
    const snap = usageStore.newSession();
    if (dashboardWin && !dashboardWin.isDestroyed()) dashboardWin.webContents.send('usage:updated', snap);
    return snap;
  });
  ipcMain.handle('usage:reset', () => {
    const snap = usageStore.resetTotal();
    if (dashboardWin && !dashboardWin.isDestroyed()) dashboardWin.webContents.send('usage:updated', snap);
    return snap;
  });
  ipcMain.handle('usage:set-price', (_e, key: string, price: number | null) => {
    const snap = usageStore.setPrice(String(key), price);
    if (dashboardWin && !dashboardWin.isDestroyed()) dashboardWin.webContents.send('usage:updated', snap);
    return snap;
  });
  ipcMain.handle('usage:deepgram-balance', async () => {
    try {
      return { ok: true, message: await fetchDeepgramBalance(secretsStore.load().deepgram_api_key ?? '') };
    } catch (err) {
      return { ok: false, message: err instanceof Error ? err.message : String(err) };
    }
  });

  ipcMain.handle('config:load', () => currentConfig);
  ipcMain.handle('config:save', (_e, cfg: EngineConfig) => saveSplitConfig(cfg));

  ipcMain.handle('overlay:set-click-through', (_e, enabled: boolean) => {
    if (overlayWin && !overlayWin.isDestroyed()) {
      overlayWin.setIgnoreMouseEvents(enabled, { forward: true });
    }
  });

  ipcMain.handle('overlay:set-opacity', (_e, opacity: number) => {
    if (overlayWin && !overlayWin.isDestroyed()) {
      overlayWin.setOpacity(Math.min(1, Math.max(0.25, opacity)));
    }
  });

  ipcMain.handle('overlay:set-content-protection', (_e, enabled: boolean) => {
    if (overlayWin && !overlayWin.isDestroyed()) {
      overlayWin.setContentProtection(enabled);
    }
  });

  // Widen/narrow the panel window when the AI sidebar opens/closes so it never covers the transcript.
  let panelExtra = 0;
  ipcMain.handle('overlay:set-panel-open', (_e, open: boolean, extra: number) => {
    if (!overlayWin || overlayWin.isDestroyed() || overlayMode !== 'panel') return;
    const b = overlayWin.getBounds();
    const wa = screen.getDisplayMatching(b).workArea;
    if (open && panelExtra === 0) {
      const width = Math.min(b.width + extra, wa.width);
      const x = Math.max(wa.x, Math.min(b.x, wa.x + wa.width - width));
      panelExtra = width - b.width;
      overlayWin.setBounds({ ...b, x, width }, true);
    } else if (!open && panelExtra > 0) {
      const width = Math.max(360, b.width - panelExtra);
      panelExtra = 0;
      overlayWin.setBounds({ ...b, width }, true);
    }
  });

  ipcMain.handle('overlay:set-mode', (_e, mode: 'panel' | 'subtitle') => {
    if (!overlayWin || overlayWin.isDestroyed()) {
      overlayWin = createOverlayWindow();
    }
    if (!overlayWin.isVisible()) {
      overlayWin.show();
    }
    const display = screen.getDisplayMatching(overlayWin.getBounds());
    const workArea = display.workArea;

    if (mode === 'subtitle') {
      if (overlayMode === 'panel') {
        savedPanelBounds = overlayWin.getBounds();
      }
      const width = Math.min(Math.round(workArea.width * 0.84), 1240);
      const height = 190;
      const x = workArea.x + Math.round((workArea.width - width) / 2);
      const y = workArea.y + workArea.height - height - 20;
      overlayWin.setMinimumSize(480, 120);
      overlayWin.setBounds({ x, y, width, height }, true);
      overlayWin.setAlwaysOnTop(true, 'screen-saver');
      overlayMode = 'subtitle';
    } else {
      overlayWin.setMinimumSize(360, 320);
      const fallbackBounds = {
        x: workArea.x + Math.max(20, workArea.width - 500),
        y: workArea.y + 70,
        width: 470,
        height: 600,
      };
      overlayWin.setBounds(savedPanelBounds ?? fallbackBounds, true);
      overlayWin.setAlwaysOnTop(true, 'screen-saver');
      overlayMode = 'panel';
    }

    if (!overlayWin.isDestroyed()) {
      overlayWin.webContents.send('overlay:mode-changed', overlayMode);
    }
    return overlayMode;
  });

  ipcMain.handle('overlay:minimize', () => {
    if (overlayWin && !overlayWin.isDestroyed()) overlayWin.minimize();
  });

  ipcMain.handle('app:quit', () => {
    app.quit();
  });

  ipcMain.handle('overlay:toggle', () => {
    if (!overlayWin || overlayWin.isDestroyed()) {
      overlayWin = createOverlayWindow();
      overlayWin.show();
    } else if (overlayWin.isVisible()) {
      overlayWin.hide();
    } else {
      overlayWin.show();
    }
  });

  // Plans (pre-planned meetings / interviews)
  ipcMain.handle('plans:list', () => storage.listPlans());
  ipcMain.handle('plans:save', (_e, plan: Parameters<LocalStorage['savePlan']>[0]) =>
    storage.savePlan(plan),
  );
  ipcMain.handle('plans:delete', (_e, planId: string) => storage.deletePlan(planId));
  ipcMain.handle('plans:mark-started', (_e, p: { planId: string; meetingId: string }) =>
    storage.markPlanStarted(p.planId, p.meetingId),
  );

  // Home window -> overlay: shrink the home window and start the session with the plan's context.
  ipcMain.handle(
    'session:start-from-plan',
    (_e, p: { planId: string | null; mode: 'panel' | 'subtitle' }) => {
      if (!overlayWin || overlayWin.isDestroyed()) overlayWin = createOverlayWindow();
      if (dashboardWin && !dashboardWin.isDestroyed()) dashboardWin.minimize();
      restoreOverlayTop();
      overlayWin.show();
      overlayWin.webContents.send('session:begin', p);
    },
  );

  // Overlay -> home window: session finished, bring the home window (with the record) back.
  ipcMain.handle('session:end-to-home', (_e, meetingId: string | null) => {
    if (overlayWin && !overlayWin.isDestroyed()) overlayWin.hide();
    const win = createDashboardWindow();
    const send = () => win.webContents.send('nav:go', { tab: 'history', meetingId });
    if (win.webContents.isLoading()) win.webContents.once('did-finish-load', send);
    else send();
  });

  ipcMain.handle('dashboard:open', () => {
    createDashboardWindow();
  });

  ipcMain.handle('shell:open-external', (_e, url: string) => {
    return shell.openExternal(url);
  });

  // RAG
  ipcMain.handle('rag:pick-and-ingest', async () => {
    const parent = dashboardWin ?? overlayWin ?? undefined;
    const picked = await dialog.showOpenDialog(parent as BrowserWindow, {
      title: '匯入個人履歷、JD 或會議參考文件',
      properties: ['openFile', 'multiSelections'],
      filters: [{ name: '文件', extensions: ['txt', 'md', 'pdf'] }],
    });
    if (picked.canceled || picked.filePaths.length === 0) return [];
    const results = [];
    for (const fp of picked.filePaths) {
      const info = await storage.ingestFile(fp, {
        geminiApiKey: currentConfig.gemini_api_key,
        openaiApiKey: currentConfig.openai_api_key,
        openaiBaseUrl: currentConfig.openai_base_url,
      });
      results.push(info);
    }
    return results;
  });

  ipcMain.handle(
    'rag:ingest-text',
    async (_e, payload: { name: string; text: string }) => {
      return storage.ingestText(payload.name, payload.text, {
        geminiApiKey: currentConfig.gemini_api_key,
        openaiApiKey: currentConfig.openai_api_key,
        openaiBaseUrl: currentConfig.openai_base_url,
      });
    },
  );

  ipcMain.handle('rag:list', () => storage.listRagDocuments());
  ipcMain.handle('rag:delete', (_e, docId: string) => storage.deleteRagDocument(docId));
  ipcMain.handle(
    'rag:search',
    async (_e, payload: { query: string; topK?: number }) => {
      return storage.searchRag(payload.query, payload.topK ?? 4, {
        geminiApiKey: currentConfig.gemini_api_key,
        openaiApiKey: currentConfig.openai_api_key,
        openaiBaseUrl: currentConfig.openai_base_url,
      });
    },
  );

  // Meetings & Review
  ipcMain.handle('meetings:create', (_e, title?: string) =>
    storage.createMeeting(title),
  );
  ipcMain.handle('meetings:end', (_e, meetingId: string) =>
    storage.endMeeting(meetingId),
  );
  ipcMain.handle(
    'meetings:append-utterance',
    (_e, payload: { meetingId: string; entry: Parameters<LocalStorage['appendUtterance']>[1] }) =>
      storage.appendUtterance(payload.meetingId, payload.entry),
  );
  ipcMain.handle('meetings:delete-utterance', (_e, utteranceId: string) =>
    storage.deleteUtterance(utteranceId),
  );
  ipcMain.handle(
    'meetings:save-review',
    (
      _e,
      payload: {
        meetingId: string;
        report: Parameters<LocalStorage['saveMeetingReview']>[1];
      },
    ) => storage.saveMeetingReview(payload.meetingId, payload.report),
  );
  ipcMain.handle('meetings:list', () => storage.listMeetings());
  ipcMain.handle('meetings:details', (_e, meetingId: string) =>
    storage.getMeetingDetails(meetingId),
  );
  ipcMain.handle('meetings:delete', (_e, meetingId: string) =>
    storage.deleteMeeting(meetingId),
  );
  ipcMain.handle(
    'meetings:export-md',
    async (_e, meetingId: string, opts?: { labels: Record<string, string>; locale: string }) => {
    const md = storage.exportMeetingMarkdown(meetingId, opts?.labels, opts?.locale);
    if (!md) return null;
    const parent = dashboardWin ?? overlayWin ?? undefined;
    const saved = await dialog.showSaveDialog(parent as BrowserWindow, {
      title: opts?.labels?.['匯出會議筆記與復盤報告'] ?? '匯出會議筆記與復盤報告',
      defaultPath: `meeting-review-${meetingId.slice(0, 8)}.md`,
      filters: [{ name: 'Markdown', extensions: ['md'] }],
    });
    if (saved.canceled || !saved.filePath) return null;
    fs.writeFileSync(saved.filePath, md, 'utf8');
    return saved.filePath;
  },
  );
}

// The installed app keeps its data in its own "Veloce" folder, separate from any development profile.
if (app.isPackaged) {
  app.setPath('userData', path.join(app.getPath('appData'), 'Veloce'));
}

// Only one Veloce at a time (two engines would fight over the audio devices and the data files).
const gotInstanceLock = app.requestSingleInstanceLock();
if (!gotInstanceLock) {
  app.quit();
}

app.whenReady().then(async () => {
  if (!gotInstanceLock) return;
  const userDataDir = app.getPath('userData');
  secretsStore = new SecretsStore(userDataDir);
  storage = new LocalStorage(userDataDir);
  usageStore = new UsageStore(userDataDir);
  await storage.init();
  currentConfig = loadMergedConfig();

  try {
    engineWsUrl = await sidecar.start();
    console.log('Rust engine ready at', engineWsUrl);
  } catch (err) {
    console.error('Failed to launch Rust engine:', err);
  }

  registerIpc();
  registerShortcuts();

  // The overlay stays hidden until a session starts; the home window is the main entry point.
  overlayWin = createOverlayWindow();
  createDashboardWindow();
});

app.on('will-quit', () => {
  usageStore?.flush();
  globalShortcut.unregisterAll();
  sidecar.stop();
});

app.on('window-all-closed', () => {
  if (process.platform !== 'darwin') {
    app.quit();
  }
});
