// Lists the Gemini models your API key can use and checks Veloce's configured model names.
// Usage (PowerShell):  $env:GEMINI_API_KEY = "<your key>"; node scripts/list-gemini-models.mjs
// The key is read from the environment only and is sent in a header, never printed.
const key = (process.env.GEMINI_API_KEY || '').trim();
if (!key) {
  console.error('請先設定環境變數 GEMINI_API_KEY（只在這個終端機視窗有效）。');
  process.exit(1);
}

const wanted = {
  '即時語音辨識 (Live)': ['gemini-2.5-flash-native-audio-preview-12-2025', 'gemini-2.5-flash-native-audio-preview-09-2025', 'gemini-2.0-flash-live-001'],
  '翻譯 (LLM)': ['gemini-2.5-flash', 'gemini-2.0-flash', 'gemini-2.5-flash-lite'],
  '語音合成 (TTS)': ['gemini-2.5-flash-preview-tts', 'gemini-3.1-flash-tts-preview'],
};

const models = [];
let pageToken = '';
do {
  const url = 'https://generativelanguage.googleapis.com/v1beta/models?pageSize=200' + (pageToken ? `&pageToken=${encodeURIComponent(pageToken)}` : '');
  let res;
  try {
    res = await fetch(url, { headers: { 'x-goog-api-key': key } });
  } catch (e) {
    console.error('連線失敗（網路/代理/防火牆）:', e.cause?.code || e.message);
    process.exit(2);
  }
  if (!res.ok) {
    console.error(`HTTP ${res.status}:`, (await res.text()).slice(0, 300).replaceAll(key, '***'));
    process.exit(3);
  }
  const data = await res.json();
  models.push(...(data.models || []));
  pageToken = data.nextPageToken || '';
} while (pageToken);

const name = (m) => m.name.replace(/^models\//, '');
const by = (method) => models.filter((m) => (m.supportedGenerationMethods || []).includes(method)).map(name).sort();
console.log(`連線成功，共 ${models.length} 個模型\n`);
console.log('可用於一般翻譯 (generateContent):\n  ' + by('generateContent').join('\n  '));
console.log('\n可用於 Live 即時語音 (bidiGenerateContent):\n  ' + by('bidiGenerateContent').join('\n  '));
console.log('\n--- Veloce 預設模型檢查 ---');
const have = new Set(models.map(name));
for (const [label, list] of Object.entries(wanted)) {
  for (const n of list) console.log(`${have.has(n) ? '✓ 可用' : '✗ 不存在'}  ${label}: ${n}`);
}
