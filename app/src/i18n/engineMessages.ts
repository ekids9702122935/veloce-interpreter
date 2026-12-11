import { registerDictionary } from './index';

// Messages that originate in the Rust engine or the Electron main process, plus the Markdown export headings.
// The zh-TW text is the key (same convention as the rest of the UI); `{0}`, `{1}` are filled from message params.
// zh-CN is derived automatically from the zh-TW text.
const ROWS: [string, string, string, string, string][] = [
  ['無法啟動音訊引擎: {0}', 'Could not start the audio engine: {0}', 'オーディオエンジンを起動できません: {0}', '오디오 엔진을 시작할 수 없습니다: {0}', 'No se pudo iniciar el motor de audio: {0}'],
  ['找不到 VB-CABLE 裝置: {0}', 'VB-CABLE device not found: {0}', 'VB-CABLE デバイスが見つかりません: {0}', 'VB-CABLE 장치를 찾을 수 없습니다: {0}', 'No se encontró el dispositivo VB-CABLE: {0}'],
  ['耳機播音失敗: {0}', 'Headphone playback failed: {0}', 'ヘッドホン再生に失敗しました: {0}', '헤드폰 재생 실패: {0}', 'Falló la reproducción en los auriculares: {0}'],
  ['AssemblyAI 連線失敗：{0}', 'AssemblyAI connection failed: {0}', 'AssemblyAI 接続に失敗しました: {0}', 'AssemblyAI 연결 실패: {0}', 'Falló la conexión con AssemblyAI: {0}'],
  ['Deepgram 連線失敗：{0}', 'Deepgram connection failed: {0}', 'Deepgram 接続に失敗しました: {0}', 'Deepgram 연결 실패: {0}', 'Falló la conexión con Deepgram: {0}'],
  ['Gemini Live 串流連線失敗，已自動切換為高速分段模式 ({0})', 'Gemini Live streaming failed; switched automatically to fast segment mode ({0})', 'Gemini Live ストリーミングに失敗したため、高速セグメントモードに自動切替しました ({0})', 'Gemini Live 스트리밍 연결 실패, 고속 분할 모드로 자동 전환했습니다 ({0})', 'Falló el streaming de Gemini Live; se cambió automáticamente al modo por segmentos rápido ({0})'],
  ['AI 辨識提示: {0}', 'Recognition notice: {0}', 'AI 認識の通知: {0}', 'AI 인식 알림: {0}', 'Aviso de reconocimiento: {0}'],
  ['AssemblyAI 請求失敗（網路或連線問題）: {0}', 'AssemblyAI request failed (network or connection problem): {0}', 'AssemblyAI リクエストに失敗しました（ネットワークまたは接続の問題）: {0}', 'AssemblyAI 요청 실패 (네트워크 또는 연결 문제): {0}', 'Falló la solicitud a AssemblyAI (problema de red o conexión): {0}'],
  ['AssemblyAI 拒絕此 API Key（HTTP {0}）', 'AssemblyAI rejected this API key (HTTP {0})', 'AssemblyAI がこの API キーを拒否しました (HTTP {0})', 'AssemblyAI가 이 API 키를 거부했습니다 (HTTP {0})', 'AssemblyAI rechazó esta clave de API (HTTP {0})'],
  ['AssemblyAI 拒絕此 API Key（HTTP {0}），請確認金鑰是否正確', 'AssemblyAI rejected this API key (HTTP {0}). Please check the key is correct', 'AssemblyAI がこの API キーを拒否しました (HTTP {0})。キーが正しいか確認してください', 'AssemblyAI가 이 API 키를 거부했습니다 (HTTP {0}). 키가 올바른지 확인하세요', 'AssemblyAI rechazó esta clave de API (HTTP {0}). Comprueba que la clave sea correcta'],
  ['AssemblyAI 連線失敗: {0}', 'AssemblyAI connection failed: {0}', 'AssemblyAI 接続に失敗しました: {0}', 'AssemblyAI 연결 실패: {0}', 'Falló la conexión con AssemblyAI: {0}'],
  ['AssemblyAI 拒絕此 API Key，請確認金鑰是否正確（{0}）', 'AssemblyAI rejected this API key. Please check the key is correct ({0})', 'AssemblyAI がこの API キーを拒否しました。キーが正しいか確認してください ({0})', 'AssemblyAI가 이 API 키를 거부했습니다. 키가 올바른지 확인하세요 ({0})', 'AssemblyAI rechazó esta clave de API. Comprueba que sea correcta ({0})'],
  ['AssemblyAI 連線一直被中斷，請檢查網路或帳號額度', 'The AssemblyAI connection keeps dropping. Check your network or account quota', 'AssemblyAI 接続が繰り返し切断されます。ネットワークまたはアカウントの残高を確認してください', 'AssemblyAI 연결이 계속 끊깁니다. 네트워크 또는 계정 한도를 확인하세요', 'La conexión con AssemblyAI se corta continuamente. Revisa tu red o la cuota de la cuenta'],
  ['Deepgram 拒絕此 API Key（HTTP {0}），請確認金鑰是否正確', 'Deepgram rejected this API key (HTTP {0}). Please check the key is correct', 'Deepgram がこの API キーを拒否しました (HTTP {0})。キーが正しいか確認してください', 'Deepgram이 이 API 키를 거부했습니다 (HTTP {0}). 키가 올바른지 확인하세요', 'Deepgram rechazó esta clave de API (HTTP {0}). Comprueba que sea correcta'],
  ['Deepgram 連線失敗: {0}', 'Deepgram connection failed: {0}', 'Deepgram 接続に失敗しました: {0}', 'Deepgram 연결 실패: {0}', 'Falló la conexión con Deepgram: {0}'],
  ['Gemini 請求失敗（網路或連線問題）: {0}', 'Gemini request failed (network or connection problem): {0}', 'Gemini リクエストに失敗しました（ネットワークまたは接続の問題）: {0}', 'Gemini 요청 실패 (네트워크 또는 연결 문제): {0}', 'Falló la solicitud a Gemini (problema de red o conexión): {0}'],
  ['Gemini ({0}) 連線成功 ({1}ms)', 'Gemini ({0}) connected ({1}ms)', 'Gemini ({0}) 接続成功 ({1}ms)', 'Gemini ({0}) 연결 성공 ({1}ms)', 'Gemini ({0}) conectado ({1}ms)'],
  ['尚未設定 Deepgram API Key', 'No Deepgram API key is set', 'Deepgram API キーが未設定です', 'Deepgram API 키가 설정되지 않았습니다', 'No hay clave de API de Deepgram configurada'],
  ['Deepgram 拒絕此 API Key（401），請確認 Key 是否正確', 'Deepgram rejected this API key (401). Please check the key is correct', 'Deepgram がこの API キーを拒否しました (401)。キーが正しいか確認してください', 'Deepgram이 이 API 키를 거부했습니다 (401). 키가 올바른지 확인하세요', 'Deepgram rechazó esta clave de API (401). Comprueba que sea correcta'],
  [
    '此 API Key 沒有讀取專案／帳務的權限（403）。請到 Deepgram Console → API Keys 另外建立一把角色為 Admin 或 Owner 的 Key，貼到上方 Deepgram API Key 欄位再查詢；若不想換 Key，也可以直接在 Deepgram Console 首頁查看餘額。語音辨識本身用現有 Key 不受影響。',
    'This API key cannot read project/billing data (403). In the Deepgram Console → API Keys, create a separate key with the Admin or Owner role, paste it into the Deepgram API Key field above and try again. Or just check the balance on the Deepgram Console home page. Speech recognition itself keeps working with your current key.',
    'この API キーにはプロジェクト／請求情報を読む権限がありません (403)。Deepgram Console → API Keys で Admin または Owner ロールのキーを別途作成し、上の Deepgram API キー欄に貼り付けて再試行してください。Deepgram Console のホームで残高を直接確認することもできます。音声認識自体は現在のキーのまま問題なく動作します。',
    '이 API 키에는 프로젝트/결제 정보를 읽을 권한이 없습니다 (403). Deepgram Console → API Keys에서 Admin 또는 Owner 역할의 키를 새로 만들어 위의 Deepgram API 키 칸에 붙여넣은 뒤 다시 조회하세요. Deepgram Console 홈에서 잔액을 직접 확인해도 됩니다. 음성 인식 자체는 현재 키로 계속 동작합니다.',
    'Esta clave de API no puede leer datos del proyecto ni de facturación (403). En Deepgram Console → API Keys crea otra clave con rol Admin u Owner, pégala en el campo de clave de Deepgram de arriba y vuelve a consultar. También puedes ver el saldo en la página principal de Deepgram Console. El reconocimiento de voz sigue funcionando con tu clave actual.',
  ],
  ['Deepgram 回應 {0}', 'Deepgram responded {0}', 'Deepgram の応答: {0}', 'Deepgram 응답: {0}', 'Deepgram respondió {0}'],
  ['找不到 Deepgram 專案', 'No Deepgram project found', 'Deepgram プロジェクトが見つかりません', 'Deepgram 프로젝트를 찾을 수 없습니다', 'No se encontró ningún proyecto de Deepgram'],
  ['Deepgram 餘額查詢失敗 ({0})', 'Deepgram balance lookup failed ({0})', 'Deepgram の残高照会に失敗しました ({0})', 'Deepgram 잔액 조회 실패 ({0})', 'Falló la consulta de saldo de Deepgram ({0})'],
  ['沒有餘額資料（可能是隨用隨付帳戶）', 'No balance data (possibly a pay-as-you-go account)', '残高データがありません（従量課金アカウントの可能性があります）', '잔액 데이터가 없습니다 (종량제 계정일 수 있음)', 'Sin datos de saldo (posiblemente una cuenta de pago por uso)'],
  // Markdown export headings
  ['匯出會議筆記與復盤報告', 'Export meeting notes and review report', '会議ノートとレビューレポートをエクスポート', '회의 노트 및 리뷰 보고서 내보내기', 'Exportar notas de la reunión e informe'],
  ['- 開始時間:', '- Start time:', '- 開始時刻:', '- 시작 시간:', '- Hora de inicio:'],
  ['重點摘要（中文）', 'Key summary', '要点サマリー', '핵심 요약', 'Resumen clave'],
  ['Executive Summary (EN)', 'Executive Summary (EN)', 'Executive Summary (EN)', 'Executive Summary (EN)', 'Executive Summary (EN)'],
  ['Action Items', 'Action Items', 'アクションアイテム', '액션 아이템', 'Tareas pendientes'],
  ['口說復盤與職場英文改寫', 'Speaking review and professional rewrites', '発話レビューとビジネス表現への言い換え', '발화 리뷰 및 비즈니스 표현 다듬기', 'Revisión de expresión oral y reformulación profesional'],
  ['原句', 'Original', '原文', '원문', 'Original'],
  ['文法修正', 'Grammar fix', '文法修正', '문법 수정', 'Corrección gramatical'],
  ['道地職場表達', 'Natural workplace phrasing', '自然なビジネス表現', '자연스러운 비즈니스 표현', 'Expresión profesional natural'],
  ['解析', 'Explanation', '解説', '해설', 'Explicación'],
  ['雙軌逐字稿', 'Dual-track transcript', '二系統トランスクリプト', '이중 트랙 대본', 'Transcripción de doble pista'],
  ['對方 (講者 {0})', 'Other party (speaker {0})', '相手 (話者 {0})', '상대방 (화자 {0})', 'Otra parte (hablante {0})'],
  ['我方 (User)', 'Me (User)', '自分 (User)', '나 (User)', 'Yo (User)'],
  ['譯文', 'Translation', '訳文', '번역', 'Traducción'],
];

registerDictionary('en', Object.fromEntries(ROWS.map((r) => [r[0], r[1]])));
registerDictionary('ja', Object.fromEntries(ROWS.map((r) => [r[0], r[2]])));
registerDictionary('ko', Object.fromEntries(ROWS.map((r) => [r[0], r[3]])));
registerDictionary('es', Object.fromEntries(ROWS.map((r) => [r[0], r[4]])));

/** Keys the main process needs (translated here, in the UI language) to build the Markdown export. */
export const EXPORT_KEYS: string[] = [
  '匯出會議筆記與復盤報告',
  '- 開始時間:',
  '重點摘要（中文）',
  'Executive Summary (EN)',
  '討論重點',
  '決議事項',
  'Action Items',
  '待釐清事項',
  '結構化會議紀錄',
  '口說復盤與職場英文改寫',
  '原句',
  '文法修正',
  '道地職場表達',
  '解析',
  '雙軌逐字稿',
  '對方 (講者 {0})',
  '我方 (User)',
  '譯文',
];
