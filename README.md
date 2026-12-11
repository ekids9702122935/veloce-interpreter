# Veloce

> 本機優先、自帶金鑰（BYOK）的 Windows 雙向即時口譯工具：聽懂對方、替你發聲，會後幫你整理。
> A local-first, bring-your-own-key, two-way live interpreter for Windows meetings.

Veloce 用 Rust 寫的音訊引擎擷取系統聲音與麥克風，即時轉寫翻譯成雙語字幕；需要時再用 AI 語音把你的話翻成對方語言，透過虛擬麥克風送進會議。它不需要加入會議的機器人，任何會議軟體都能用。

## 特色

- **雙向口譯**：對方的話翻成你的語言顯示成字幕或在耳機播放；你的話翻成對方語言，以 AI 語音送進會議（需 VB-CABLE）。
- **Rust 音訊引擎**：WASAPI process loopback 擷取時會排除本程式自己的聲音，避免回音；內建 VAD 斷句與多講者分辨。
- **服務商可自由混搭**：語音辨識可選 Gemini Live、Deepgram Nova-3、AssemblyAI Streaming、OpenAI Whisper（Deepgram 與 AssemblyAI 支援自訂詞彙表）；LLM 可選 Gemini、OpenAI、Groq 或本機 Ollama；TTS 可選 Gemini、Cartesia、OpenAI。
- **資料留在本機**：會議紀錄與知識庫存在本機 SQLite，API 金鑰以 Windows 系統加密保存。除了你選用的 AI 服務商，不會傳到任何伺服器。
- **個人知識庫（RAG）**：匯入履歷、簡報或專案文件，回覆建議會參考這些內容。
- **即時草稿與定稿**：先以淡色顯示即時草稿，句子結束後再帶前後文重新翻譯並取代草稿。支援自訂詞彙表與「聽成 A|B」替換規則。
- **會後整理**：會議模式產出摘要、決議、待辦與結構化紀錄；面試模式另外提供你自己發言的文法與用語建議。報告與 Markdown 匯出會使用介面語言。
- **API 用量統計**：在本機統計各服務的語音時間與文字量，可自填單價估算費用；Deepgram 可查詢剩餘餘額。數字僅為本機估算，不是官方帳單。
- **多國介面語言**：繁體中文、簡體中文、English、日本語、한국어、Español。

## 系統需求

- Windows 10/11 x64
- Node.js 20+、Rust（`x86_64-pc-windows-gnu` toolchain）
- 至少一組 AI 服務商的 API 金鑰（例如 Gemini）
- 選用：[VB-CABLE](https://vb-audio.com/Cable/)（只有「替你發聲」功能需要，請自行從官網下載安裝，本專案不附帶）

## 快速開始

```bash
npm --prefix app install
npm run dev      # 編譯引擎並啟動開發模式
npm run build    # 正式版建置
```

啟動後在主控台填入 API 金鑰，按懸浮窗左上角的 ▶ 開始。

## 架構

```
app/      Electron + React（Vite、Tailwind、zustand）介面、本機儲存、金鑰管理
engine/   Rust 音訊引擎：擷取、DSP/VAD、服務商串接，透過本機 WebSocket 與 app 溝通
scripts/  建置與冒煙測試腳本
```

## 負責任的使用

- **告知與同意**：使用 AI 語音代為發言或錄下逐字稿前，請先告知其他與會者。部分國家或地區錄音須取得所有人同意。
- **隱私模式**：懸浮窗可設定為分享畫面時不顯示（預設關閉），用途是保護你的筆記與個人資料不被分享出去。請勿用於面試、考試或任何禁止外部協助的場合。
- **面試練習模式**是給你模擬面試、練習回答用的。
- 使用各 AI 服務時，請遵守該服務商的使用條款。

## 授權

本專案採用 [Apache License 2.0](LICENSE) 授權。第三方套件的授權請見 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

本專案為獨立開發，與任何商業會議翻譯產品無關聯，也未經其授權或背書。文中提及的產品名稱與商標屬於各自的所有者。
