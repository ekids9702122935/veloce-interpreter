import React from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  Circle,
  ExternalLink,
  Mic,
  RefreshCw,
  Square,
} from 'lucide-react';
import { useAppStore } from '../store/useAppStore';
import { t as tr, useLang } from '../i18n';
import '../i18n/dubbingStrings';
import { consentFor, scriptFor } from './voiceScripts';

const VB_CABLE_URL = 'https://vb-audio.com/Cable/';

function Step({
  n,
  done,
  title,
  children,
}: {
  n: number;
  done: boolean;
  title: string;
  children: React.ReactNode;
}) {
  return (
    <div className="flex gap-3 rounded-xl border border-white/10 bg-slate-950/60 p-3.5">
      <div className="mt-0.5 shrink-0">
        {done ? (
          <CheckCircle2 className="h-5 w-5 text-emerald-400" />
        ) : (
          <Circle className="h-5 w-5 text-slate-500" />
        )}
      </div>
      <div className="min-w-0 flex-1 space-y-2 text-xs">
        <div className="font-semibold text-slate-100">
          {n}. {title}
        </div>
        {children}
      </div>
    </div>
  );
}

export function sampleSentence(lang: string): string {
  const l = lang.toLowerCase();
  if (l.startsWith('zh')) return '大家好，這是 Veloce 語音翻譯測試。';
  if (l.startsWith('ja')) return 'みなさん、こんにちは。これは Veloce の音声翻訳テストです。';
  if (l.startsWith('ko')) return '안녕하세요 여러분, Veloce 음성 번역 테스트입니다.';
  if (l.startsWith('es')) return 'Hola a todos, esta es una prueba de traducción de voz de Veloce.';
  if (l.startsWith('fr')) return 'Bonjour à tous, ceci est un test de traduction vocale de Veloce.';
  if (l.startsWith('de')) return 'Hallo zusammen, dies ist ein Veloce-Test für Sprachübersetzung.';
  return 'Hello everyone, this is a Veloce voice translation test.';
}

const btn =
  'inline-flex items-center gap-1.5 rounded-xl border border-white/15 bg-white/5 px-3 py-1.5 text-xs font-semibold hover:bg-white/10 disabled:opacity-50';

/** Guided setup + live controls for speaking your own language and being heard in another one. */
export function DubbingPanel() {
  useLang();
  const {
    config,
    outputs,
    updateConfig,
    refreshDevices,
    testVirtualMic,
    vmicTest,
    virtualMicStatus,
    dubbingLatency,
    latencyHistory,
    clearDubbing,
    speakTest,
    dubbingStatus,
    engineState,
  } = useAppStore();
  if (!config) return null;
  const clonedActive = config.use_cloned_voice && config.cloned_voice_id.trim() !== '';

  const candidates = outputs.filter((d) => d.is_virtual_cable);
  const effective = config.virtual_mic_device || candidates[0]?.name || null;
  const meetingMic = effective
    ? /input/i.test(effective)
      ? effective.replace(/Input/g, 'Output').replace(/input/g, 'output')
      : null
    : null;
  const tested = vmicTest?.ok === true;
  const avg =
    latencyHistory.length > 0
      ? Math.round(latencyHistory.reduce((a, b) => a + b, 0) / latencyHistory.length)
      : null;
  const sec = (ms: number | null | undefined) =>
    ms === null || ms === undefined ? '—' : `${(ms / 1000).toFixed(1)}s`;

  const testMessage = (): { tone: 'ok' | 'warn' | 'bad'; text: string } | null => {
    if (!vmicTest || vmicTest.pending) return null;
    switch (vmicTest.code) {
      case 'ok':
        return {
          tone: 'ok',
          text: tr('驗證成功：測試音已經從「{0}」收到，會議軟體選這個麥克風就能聽到你。', [vmicTest.pairedInput ?? '']),
        };
      case 'silent':
        return {
          tone: 'bad',
          text: tr('測試音沒有從「{0}」收到。請確認第 2 步選的是正確的寫入端，或重新安裝後重新啟動電腦再試。', [vmicTest.pairedInput ?? '']),
        };
      case 'no_pair':
        return {
          tone: 'warn',
          text: tr('測試音已送出，但這個裝置無法自動驗證。請在會議軟體選好麥克風後，看音量條有沒有跳動。'),
        };
      case 'no_device':
        return { tone: 'bad', text: tr('找不到虛擬麥克風裝置，請先完成第 1 步。') };
      case 'session_running':
        return { tone: 'warn', text: tr('翻譯進行中，裝置已被佔用。請先結束翻譯再測試。') };
      case 'timeout':
        return { tone: 'bad', text: tr('沒有收到測試結果（逾時）。') };
      default:
        return { tone: 'bad', text: tr('測試失敗：{0}', [vmicTest.detail ?? vmicTest.code]) };
    }
  };
  const msg = testMessage();
  const toneClass = (tone: 'ok' | 'warn' | 'bad') =>
    tone === 'ok'
      ? 'bg-emerald-500/10 text-emerald-200'
      : tone === 'warn'
        ? 'bg-amber-500/10 text-amber-200'
        : 'bg-rose-500/10 text-rose-200';

  return (
    <div className="space-y-4 rounded-2xl border border-cyan-500/25 bg-cyan-500/5 p-5">
      <div>
        <h2 className="flex items-center gap-2 text-sm font-bold">
          <Mic className="h-4 w-4 text-cyan-300" />
          {tr('代發聲：用母語說話，讓會議對方聽到翻譯後的聲音')}
        </h2>
        <p className="mt-1 text-[11px] text-slate-400">
          {tr('流程：你的麥克風 → 語音辨識 → 翻譯 → 語音合成 → 虛擬麥克風 → Zoom / Meet / Teams。Veloce 不內建驅動，請依下列步驟自行安裝（免費）。')}
        </p>
      </div>

      <Step n={1} done={candidates.length > 0} title={tr('安裝虛擬麥克風驅動')}>
        {candidates.length > 0 ? (
          <div className="text-emerald-300">
            {tr('已偵測到：')}
            {candidates.map((d) => d.name).join('、')}
          </div>
        ) : (
          <>
            <ol className="list-decimal space-y-1 pl-4 text-slate-300">
              <li>{tr('打開 VB-CABLE 官網，下載「VB-CABLE Driver Pack」（免費，捐贈軟體）。')}</li>
              <li>{tr('解壓縮後，對 VBCABLE_Setup_x64.exe 按右鍵「以系統管理員身分執行」，按 Install Driver。')}</li>
              <li>{tr('安裝完成後建議重新啟動電腦，再回來按「重新掃描裝置」。')}</li>
            </ol>
            <div className="text-[11px] text-slate-400">
              {tr('因授權因素 Veloce 不隨附也不重新散布 VB-CABLE。其他虛擬音訊裝置（Voicemeeter、開源驅動等）也可以，裝好後在第 2 步選擇即可。')}
            </div>
          </>
        )}
        <div className="flex flex-wrap gap-2">
          {candidates.length === 0 && (
            <button
              className={btn + ' bg-amber-500/20'}
              onClick={() => void window.api.openExternalUrl(VB_CABLE_URL)}
            >
              {tr('前往 VB-CABLE 官網')}
              <ExternalLink className="h-3.5 w-3.5" />
            </button>
          )}
          <button className={btn} onClick={refreshDevices}>
            <RefreshCw className="h-3.5 w-3.5" />
            {tr('重新掃描裝置')}
          </button>
        </div>
      </Step>

      <Step n={2} done={Boolean(effective)} title={tr('選擇寫入的虛擬麥克風裝置')}>
        <select
          value={config.virtual_mic_device ?? ''}
          onChange={(e) => void updateConfig({ virtual_mic_device: e.target.value || null })}
          className="w-full rounded-xl border border-white/15 bg-slate-950 px-3 py-2 text-xs"
        >
          <option value="">
            {candidates[0]
              ? tr('自動選擇：{0}', [candidates[0].name])
              : tr('自動偵測（目前沒有找到虛擬裝置）')}
          </option>
          {outputs.map((d) => (
            <option key={d.name} value={d.name}>
              {d.name} {d.is_virtual_cable ? tr('★虛擬線') : ''}
            </option>
          ))}
        </select>
        <div className="text-[11px] text-slate-400">
          {tr('這裡要選虛擬線的「Input（播放端）」，例如 CABLE Input。不要選你的耳機或喇叭。')}
        </div>
      </Step>

      <Step n={3} done={tested} title={tr('測試：播放測試音並驗證')}>
        <button
          className={btn + ' bg-cyan-600/40'}
          disabled={!effective || vmicTest?.pending}
          onClick={testVirtualMic}
        >
          {vmicTest?.pending ? tr('測試中…') : tr('播放測試音並驗證')}
        </button>
        {msg && <div className={`rounded-lg p-2.5 ${toneClass(msg.tone)}`}>{msg.text}</div>}
        {virtualMicStatus && !virtualMicStatus.active && engineState === 'running' && (
          <div className="flex items-start gap-1.5 rounded-lg bg-rose-500/10 p-2.5 text-rose-200">
            <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            {virtualMicStatus.code === 'not_found'
              ? tr('這次翻譯啟動時沒有找到虛擬麥克風，代發聲無法使用。')
              : tr('虛擬麥克風啟動失敗：{0}', [virtualMicStatus.detail ?? ''])}
          </div>
        )}
      </Step>

      <Step n={4} done={false} title={tr('在會議軟體選擇麥克風')}>
        <div className="text-slate-300">
          {tr('把會議軟體的「麥克風」改成：')}{' '}
          <b className="text-cyan-200">{meetingMic ?? tr('與上面寫入端成對的虛擬麥克風（Output／錄音端）')}</b>
        </div>
        <ul className="list-disc space-y-0.5 pl-4 text-[11px] text-slate-400">
          <li>{tr('Zoom：設定 → 音訊 → 麥克風')}</li>
          <li>{tr('Google Meet：設定（齒輪）→ 音訊 → 麥克風')}</li>
          <li>{tr('Teams：設定 → 裝置 → 麥克風')}</li>
          <li>{tr('「喇叭」維持你的耳機。強烈建議戴耳機，避免對方的聲音被你的麥克風收進去。')}</li>
          <li>{tr('關閉會議軟體的「自動調整麥克風音量」，以免音量忽大忽小。')}</li>
        </ul>
      </Step>

      <Step n={5} done={config.outgoing_dubbing_enabled} title={tr('開啟代發聲')}>
        <label className="flex cursor-pointer items-center justify-between gap-2">
          <span className="text-slate-200">{tr('把我說的話翻譯後用語音送進會議')}</span>
          <input
            type="checkbox"
            checked={config.outgoing_dubbing_enabled}
            onChange={(e) => void updateConfig({ outgoing_dubbing_enabled: e.target.checked })}
            className="h-4 w-4 accent-cyan-500"
          />
        </label>
        <div className="text-[11px] text-slate-400">
          {tr('目前翻譯成：{0}。開啟後，對方只會聽到合成的翻譯語音；關閉時你的原聲會直接通過。', [config.outgoing_target_lang])}
        </div>
        <div className="flex flex-wrap gap-2">
          <button
            className={btn}
            onClick={() => speakTest('outgoing', sampleSentence(config.outgoing_target_lang))}
          >
            {tr('試說一句測試語音')}
          </button>
          <button className={btn} onClick={clearDubbing}>
            <Square className="h-3.5 w-3.5" />
            {tr('立即打斷（清除待播語音）')}
          </button>
        </div>
        {dubbingStatus && dubbingStatus.direction === 'outgoing' && (
          <div className="text-[11px] text-slate-400">
            {tr('狀態：')}
            <b>{dubbingStatus.state}</b> {dubbingStatus.text ? `(${dubbingStatus.text})` : ''}
          </div>
        )}
      </Step>

      <div className="grid grid-cols-1 gap-3 rounded-xl border border-white/10 bg-slate-950/60 p-3.5 text-xs md:grid-cols-2">
        <div className="space-y-2.5">
          <div className="font-semibold text-slate-100">{tr('代發聲細部設定')}</div>
          <label className="block">
            <div className="mb-1 text-slate-300">{tr('我的原聲怎麼處理')}</div>
            <select
              value={config.outgoing_original_mode}
              onChange={(e) =>
                void updateConfig({ outgoing_original_mode: e.target.value as 'replace' | 'duck' | 'mix' })
              }
              className="w-full rounded-lg border border-white/15 bg-slate-950 px-2.5 py-1.5"
            >
              <option value="replace">{tr('只送翻譯語音（原聲靜音，推薦）')}</option>
              <option value="duck">{tr('原聲壓低墊底（約 -20dB）＋翻譯語音')}</option>
              <option value="mix">{tr('原聲與翻譯語音一起送')}</option>
            </select>
          </label>
          <label className="flex cursor-pointer items-center justify-between gap-2">
            <span>{tr('耳機也聽到我的翻譯語音（自我監聽）')}</span>
            <input
              type="checkbox"
              checked={config.self_monitor_enabled}
              onChange={(e) => void updateConfig({ self_monitor_enabled: e.target.checked })}
              className="accent-cyan-500"
            />
          </label>
          {config.self_monitor_enabled && (
            <label className="flex items-center gap-2">
              <span className="shrink-0 text-slate-400">{tr('音量')}</span>
              <input
                type="range"
                min={0}
                max={1.5}
                step={0.1}
                value={config.self_monitor_volume}
                onChange={(e) => void updateConfig({ self_monitor_volume: Number(e.target.value) })}
                className="w-full accent-cyan-500"
              />
            </label>
          )}
          <label className="flex cursor-pointer items-start justify-between gap-2">
            <div>
              <div>{tr('開始時自動告知對方這是 AI 口譯')}</div>
              <div className="text-[10px] text-slate-500">
                {tr('每次翻譯開始時用目標語言念一句提示，讓其他與會者知道他們聽到的是 AI 翻譯語音。')}
              </div>
            </div>
            <input
              type="checkbox"
              checked={config.disclosure_enabled || clonedActive}
              disabled={clonedActive}
              onChange={(e) => void updateConfig({ disclosure_enabled: e.target.checked })}
              className="mt-0.5 accent-cyan-500"
            />
          </label>
          {clonedActive && (
            <div className="text-[10px] text-amber-300">
              {tr('使用複製聲音時，AI 口譯告知無法關閉。')}
            </div>
          )}
          {(config.disclosure_enabled || clonedActive) && (
            <input
              key={config.disclosure_text}
              defaultValue={config.disclosure_text}
              placeholder={tr('自訂告知內容（留空使用內建句子，請用目標語言寫）')}
              onBlur={(e) => {
                if (e.target.value !== config.disclosure_text) {
                  void updateConfig({ disclosure_text: e.target.value });
                }
              }}
              className="w-full rounded-lg border border-white/15 bg-slate-950 px-2.5 py-1.5"
            />
          )}
        </div>

        <div className="space-y-2.5">
          <div className="font-semibold text-slate-100">{tr('穩定性與備援')}</div>
          <label className="block">
            <div className="mb-1 text-slate-300">{tr('語音合成備援供應商')}</div>
            <select
              value={config.tts_fallback_provider}
              onChange={(e) =>
                void updateConfig({
                  tts_fallback_provider: e.target.value as '' | 'gemini' | 'cartesia' | 'elevenlabs' | 'openai',
                })
              }
              className="w-full rounded-lg border border-white/15 bg-slate-950 px-2.5 py-1.5"
            >
              <option value="">{tr('不使用備援')}</option>
              <option value="gemini">Gemini</option>
              <option value="cartesia">Cartesia</option>
              <option value="elevenlabs">ElevenLabs</option>
              <option value="openai">OpenAI</option>
            </select>
          </label>
          <label className="flex cursor-pointer items-start justify-between gap-2">
            <div>
              <div>{tr('語音合成失敗時改放我的原聲')}</div>
              <div className="text-[10px] text-slate-500">
                {tr('主要與備援供應商都失敗時，暫時讓你的原聲通過約 12 秒，避免對方聽到沉默。')}
              </div>
            </div>
            <input
              type="checkbox"
              checked={config.dub_fallback_original}
              onChange={(e) => void updateConfig({ dub_fallback_original: e.target.checked })}
              className="mt-0.5 accent-cyan-500"
            />
          </label>
          <label className="block">
            <div className="mb-1 text-slate-300">{tr('語音積壓上限（超過會自動加速播放並丟棄過期句子）')}</div>
            <select
              value={config.dub_max_backlog_ms}
              onChange={(e) => void updateConfig({ dub_max_backlog_ms: Number(e.target.value) })}
              className="w-full rounded-lg border border-white/15 bg-slate-950 px-2.5 py-1.5"
            >
              <option value={4000}>{tr('4 秒（最即時）')}</option>
              <option value={6000}>{tr('6 秒（預設）')}</option>
              <option value={10000}>{tr('10 秒（寧可完整）')}</option>
            </select>
          </label>
          <label className="flex cursor-pointer items-center justify-between gap-2">
            <span>{tr('按住說話 (Push-to-Talk)：只翻譯按住期間說的話')}</span>
            <input
              type="checkbox"
              checked={config.ptt_mode}
              onChange={(e) => void updateConfig({ ptt_mode: e.target.checked })}
              className="accent-cyan-500"
            />
          </label>
          {config.tts_provider === 'openai' && (
            <div className="flex items-start gap-1.5 rounded-lg bg-amber-500/10 p-2 text-[11px] text-amber-200">
              <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              {tr('OpenAI 的 gpt-4o-mini-tts 預計 2027-01-06 下線，建議改用 Gemini 或 Cartesia 做語音合成。')}
            </div>
          )}
        </div>
      </div>

      <VoiceCloneCard />

      <div className="rounded-xl border border-white/10 bg-slate-950/60 p-3.5 text-xs">
        <div className="mb-2 font-semibold text-slate-100">{tr('延遲儀表（我說完 → 對方聽到）')}</div>
        {dubbingLatency ? (
          <div className="grid grid-cols-2 gap-2 md:grid-cols-4">
            <Metric label={tr('最近一句')} value={sec(dubbingLatency.speechToAudioMs)} />
            <Metric label={tr('近 10 句平均')} value={sec(avg)} />
            <Metric label={tr('語音合成首音')} value={sec(dubbingLatency.ttsFirstAudioMs)} />
            <Metric label={tr('待播積壓')} value={sec(dubbingLatency.backlogMs)} />
          </div>
        ) : (
          <div className="text-slate-500">{tr('開始翻譯並說話後，這裡會顯示每一句的延遲。')}</div>
        )}
        {dubbingLatency && (
          <div className="mt-1.5 text-[10px] text-slate-500">
            {tr('語音合成供應商：{0}', [dubbingLatency.provider])}
          </div>
        )}
      </div>
    </div>
  );
}

function Metric({ label, value }: { label: string; value: string }) {
  return (
    <div className="rounded-lg bg-slate-900 p-2.5">
      <div className="text-[10px] text-slate-400">{label}</div>
      <div className="text-base font-bold text-cyan-200">{value}</div>
    </div>
  );
}

const PROVIDERS = {
  cartesia: { label: 'Cartesia', minSec: 10, goodSec: 30 },
  elevenlabs: { label: 'ElevenLabs', minSec: 30, goodSec: 90 },
} as const;
type CloneProvider = keyof typeof PROVIDERS;

/** Clone the user's own voice so the meeting hears the translation in it. Own voice only, with consent. */
function VoiceCloneCard() {
  const {
    config,
    updateConfig,
    voiceRecording,
    voiceClone,
    startVoiceRecord,
    cancelVoiceRecord,
    finishVoiceRecord,
    deleteClonedVoice,
    forgetClonedVoice,
  } = useAppStore();
  const [agreed, setAgreed] = React.useState(false);
  const [provider, setProvider] = React.useState<CloneProvider>('cartesia');
  const [idx, setIdx] = React.useState(0); // 0 = consent statement, 1.. = prompt sentences
  React.useEffect(() => {
    if (voiceRecording.active) setIdx(0);
  }, [voiceRecording.active]);
  if (!config) return null;

  const hasVoice = config.cloned_voice_id.trim() !== '';
  const owner: CloneProvider = config.cloned_voice_provider === 'elevenlabs' ? 'elevenlabs' : 'cartesia';
  const spec = PROVIDERS[provider];
  const sentences = scriptFor(config.user_lang);
  const statement = consentFor(config.user_lang);
  const total = sentences.length + 1;
  const current = idx === 0 ? statement : sentences[Math.min(idx - 1, sentences.length - 1)];
  const secs = voiceRecording.seconds;
  const enoughSeconds = secs >= spec.minSec;
  const goodSeconds = secs >= spec.goodSec;
  const key = provider === 'elevenlabs' ? config.elevenlabs_api_key : config.cartesia_api_key;
  const noKey = key.trim() === '';

  const resultText = (): { bad: boolean; text: string } | null => {
    if (!voiceClone || voiceClone.pending) return null;
    switch (voiceClone.code) {
      case 'ok':
        return voiceClone.action === 'clone'
          ? { bad: false, text: tr('聲音已建立，之後對方聽到的翻譯會是你的聲音。') }
          : { bad: false, text: tr('已在服務商刪除這個聲音，Veloce 也已移除紀錄。') };
      case 'no_consent':
        return { bad: true, text: tr('需要勾選同意聲明才能建立聲音。') };
      case 'too_short':
        return { bad: true, text: tr('錄音太短，請再錄一次，並多念幾句。') };
      case 'no_key':
        return { bad: true, text: tr('請先在設定填入這個服務商的 API 金鑰。') };
      case 'needs_verification':
        return {
          bad: true,
          text: tr('聲音已建立，但 ElevenLabs 要求先完成驗證才能使用。請到 ElevenLabs 網站完成驗證，或在這裡刪除它。'),
        };
      default:
        return { bad: true, text: tr('失敗：{0}', [voiceClone.detail ?? voiceClone.code]) };
    }
  };
  const result = resultText();

  return (
    <div className="space-y-2.5 rounded-xl border border-white/10 bg-slate-950/60 p-3.5 text-xs">
      <div className="font-semibold text-slate-100">{tr('我的聲音（聲音複製，選用）')}</div>
      <div className="text-[11px] text-slate-400">
        {tr('複製你自己的聲音，讓對方聽到的翻譯是你的聲音。只能複製你自己的聲音；錄音直接上傳給你選的服務商，Veloce 只保存聲音 ID，不會把錄音存到硬碟。使用時請遵守該服務商的服務條款與當地法規。')}
      </div>

      {hasVoice || voiceClone?.code === 'needs_verification' ? (
        <>
          <div className="flex items-center justify-between gap-2">
            <span className="text-slate-200">
              {tr('已建立聲音：{0}（ID 結尾 {1}）', [PROVIDERS[owner].label, config.cloned_voice_id.slice(-6)])}
            </span>
            <label className="flex cursor-pointer items-center gap-2">
              <span>{tr('代發聲使用我的聲音')}</span>
              <input
                type="checkbox"
                checked={config.use_cloned_voice}
                onChange={(e) =>
                  void updateConfig({
                    use_cloned_voice: e.target.checked,
                    ...(e.target.checked ? { disclosure_enabled: true } : {}),
                  })
                }
                className="accent-cyan-500"
              />
            </label>
          </div>
          {config.use_cloned_voice && config.tts_provider !== owner && (
            <div className="flex items-center justify-between gap-2 rounded-lg bg-amber-500/10 p-2 text-amber-200">
              <span>{tr('複製的聲音只有在語音合成供應商是 {0} 時才會生效。', [PROVIDERS[owner].label])}</span>
              <button className={btn} onClick={() => void updateConfig({ tts_provider: owner })}>
                {tr('改用 {0}', [PROVIDERS[owner].label])}
              </button>
            </div>
          )}
          <div className="flex flex-wrap gap-2">
            <button
              className={btn + ' text-rose-200'}
              disabled={voiceClone?.pending}
              onClick={() => {
                if (window.confirm(tr('要刪除你的複製聲音嗎？會同時在服務商刪除，無法復原。'))) {
                  deleteClonedVoice();
                }
              }}
            >
              {voiceClone?.pending ? tr('處理中…') : tr('刪除我的複製聲音')}
            </button>
            {voiceClone?.action === 'delete' && voiceClone.code === 'error' && (
              <button className={btn} onClick={() => void forgetClonedVoice()}>
                {tr('只移除本機紀錄')}
              </button>
            )}
          </div>
        </>
      ) : (
        <>
          <div className="grid grid-cols-1 gap-2 md:grid-cols-2">
            {(Object.keys(PROVIDERS) as CloneProvider[]).map((p) => (
              <label
                key={p}
                className={`flex cursor-pointer items-start gap-2 rounded-lg border p-2.5 ${
                  provider === p ? 'border-cyan-400/60 bg-cyan-500/10' : 'border-white/10'
                } ${voiceRecording.active ? 'opacity-60' : ''}`}
              >
                <input
                  type="radio"
                  name="clone-provider"
                  checked={provider === p}
                  disabled={voiceRecording.active}
                  onChange={() => setProvider(p)}
                  className="mt-0.5 accent-cyan-500"
                />
                <span>
                  <b>{PROVIDERS[p].label}</b>
                  <span className="block text-[10px] text-slate-400">
                    {p === 'cartesia'
                      ? tr('約 30 秒就夠，上傳快；需要 Cartesia 帳號。')
                      : tr('建議錄 1 到 2 分鐘，音色更像；需要付費方案的 ElevenLabs 帳號。')}
                  </span>
                </span>
              </label>
            ))}
          </div>
          <label className="flex cursor-pointer items-start gap-2">
            <input
              type="checkbox"
              checked={agreed}
              disabled={voiceRecording.active}
              onChange={(e) => setAgreed(e.target.checked)}
              className="mt-0.5 accent-cyan-500"
            />
            <span>{tr('這是我自己的聲音，我同意用它建立 AI 語音，只用於我自己的會議翻譯。')}</span>
          </label>
          {noKey && (
            <div className="text-amber-300">{tr('請先在設定填入這個服務商的 API 金鑰。')}</div>
          )}
          {!voiceRecording.active && (
            <ul className="list-disc space-y-0.5 pl-4 text-[11px] text-slate-400">
              <li>{tr('找安靜的地方，麥克風離嘴巴約一個拳頭，用平常開會的語氣與速度。')}</li>
              <li>{tr('按「開始錄音」後，畫面會依序給你要念的句子，照著念就好，不用自己想。')}</li>
              <li>{tr('念錯可以接著念下一句，不必重來；咳嗽或停頓太久時換一句再念。')}</li>
            </ul>
          )}
          {voiceRecording.active ? (
            <div className="space-y-2.5">
              <div className="rounded-lg border border-cyan-400/40 bg-slate-900 p-3">
                <div className="mb-1.5 flex items-center justify-between text-[10px] text-slate-400">
                  <span>
                    {idx === 0
                      ? tr('第 1 步：先念出這段同意聲明')
                      : tr('第 {0} / {1} 句', [idx, sentences.length])}
                  </span>
                  <span>{tr('錄音中… {0} 秒', [secs.toFixed(0)])}</span>
                </div>
                <div className="text-base leading-relaxed text-slate-50">{current}</div>
                <div className="mt-2.5 flex flex-wrap gap-2">
                  <button className={btn} disabled={idx === 0} onClick={() => setIdx((i) => Math.max(0, i - 1))}>
                    {tr('上一句')}
                  </button>
                  <button
                    className={btn + ' bg-cyan-600/40'}
                    onClick={() => setIdx((i) => (i >= total - 1 ? 1 : i + 1))}
                  >
                    {idx >= total - 1 ? tr('從頭再念一輪') : tr('下一句')}
                  </button>
                </div>
              </div>
              <div>
                <div className="relative h-2.5 overflow-hidden rounded-full bg-slate-800">
                  <div
                    className={`h-full transition-all ${goodSeconds ? 'bg-emerald-400' : enoughSeconds ? 'bg-amber-400' : 'bg-rose-400'}`}
                    style={{ width: `${Math.min(100, (secs / spec.goodSec) * 100)}%` }}
                  />
                </div>
                <div className="mt-1 flex justify-between text-[10px] text-slate-400">
                  <span>{tr('至少 {0} 秒才能建立', [spec.minSec])}</span>
                  <span>{goodSeconds ? tr('時間足夠了，可以完成') : tr('建議 {0} 秒以上', [spec.goodSec])}</span>
                </div>
                <div className="mt-1.5 h-1.5 overflow-hidden rounded-full bg-slate-800">
                  <div
                    className="h-full bg-sky-400 transition-all duration-100"
                    style={{ width: `${Math.min(100, voiceRecording.level * 400)}%` }}
                  />
                </div>
              </div>
              <div className="flex gap-2">
                <button
                  className={btn + ' bg-emerald-600/40'}
                  disabled={!enoughSeconds}
                  onClick={() => finishVoiceRecord(agreed, config.user_lang, provider)}
                >
                  {tr('完成並建立聲音')}
                </button>
                <button className={btn} onClick={cancelVoiceRecord}>
                  {tr('取消（不上傳）')}
                </button>
              </div>
            </div>
          ) : (
            <button
              className={btn + ' bg-cyan-600/40'}
              disabled={!agreed || noKey || voiceClone?.pending}
              onClick={startVoiceRecord}
            >
              {voiceClone?.pending ? tr('上傳中…') : tr('開始錄音')}
            </button>
          )}
        </>
      )}
      {result && (
        <div className={`rounded-lg p-2.5 ${result.bad ? 'bg-rose-500/10 text-rose-200' : 'bg-emerald-500/10 text-emerald-200'}`}>
          {result.text}
        </div>
      )}
    </div>
  );
}
