# Veloce

[English](README.md) · **繁體中文** · [简体中文](README.zh-CN.md)

> 本機優先、**自備 API 金鑰（BYOK）** 的 Windows 雙向即時口譯工具：聽懂對方、替你發聲，會後幫你整理。

Veloce 用 Rust 寫的音訊引擎擷取系統聲音與麥克風，即時轉寫翻譯成雙語字幕；需要時再用 AI 語音把你的話翻成對方語言，透過虛擬麥克風送進會議。它不需要加入會議的機器人，任何會議軟體都能用。

> **你需要自備 API 金鑰。** Veloce 沒有帳號系統，也沒有自己的伺服器。你向想使用的 AI 服務商申請金鑰（很多服務商提供免費額度或試用金，實際條件請看各家最新說明），貼進 Veloce 即可，用量由該服務商直接向你計費。金鑰以 Windows 系統加密保存在你的電腦上。

## 特色

- **雙向口譯**：對方的話翻成你的語言顯示成字幕或在耳機播放；你的話翻成對方語言，以 AI 語音送進會議（需 VB-CABLE）。
- **Rust 音訊引擎**：WASAPI process loopback 擷取時會排除本程式自己的聲音，避免回音；內建 VAD 斷句與多講者分辨。
- **服務商可自由混搭**：語音辨識可選 Gemini Live、Deepgram Nova-3、AssemblyAI Streaming、OpenAI Whisper（Deepgram 與 AssemblyAI 支援自訂詞彙表）；LLM 可選 Gemini、OpenAI、Groq 或本機 Ollama；TTS 可選 Gemini、Cartesia、OpenAI。
- **即時草稿與定稿**：先以淡色顯示即時草稿，句子結束後再帶前後文重新翻譯並取代草稿。支援自訂詞彙表與「聽成 A|B」替換規則。
- **資料留在本機**：會議紀錄與知識庫存在本機 SQLite，API 金鑰以 Windows 系統加密保存。除了你選用的 AI 服務商，不會傳到任何伺服器。
- **個人知識庫（RAG）**：匯入履歷、簡報或專案文件，回覆建議會參考這些內容。
- **會議與面試規劃**：主頁可預先規劃議程、背景資料與參考文件。
- **會後整理**：會議模式產出摘要、決議、待辦與結構化紀錄；面試模式另外提供**你自己**發言的文法與用語建議。報告與 Markdown 匯出會使用介面語言。
- **API 用量統計**：在本機統計各服務的語音時間與文字量，可自填單價估算費用；Deepgram 可查詢剩餘餘額。數字僅為本機估算，不是官方帳單。
- **多國介面語言**：繁體中文、简体中文、English、日本語、한국어、Español。

## 下載

從 [Releases 頁面](https://github.com/ekids9702122935/veloce-interpreter/releases) 下載最新版：

- `Veloce-Setup-x.y.z.exe`：安裝程式（只安裝給目前使用者，不需要系統管理員權限，可自選安裝資料夾）。
- `Veloce-x.y.z-x64.zip`：免安裝版，解壓縮後執行 `Veloce.exe` 即可。

使用安裝程式**不需要**安裝 Node.js 或 Rust，那些只有從原始碼建置時才需要。你仍然需要自備 API 金鑰（見下方教學）。

**關於 Windows SmartScreen 警告：** 安裝程式目前還沒有程式碼簽章，Windows 可能顯示「Windows 已保護您的電腦」。如果你是從本專案的 Releases 頁面下載的，請點「**其他資訊 → 仍要執行**」。程式碼簽章需要付費憑證或簽章服務（例如商用 OV／EV 憑證、Microsoft Trusted Signing，或開源專案可申請的 SignPath），之後可能會加入。

安裝版的資料（設定、加密後的金鑰、會議紀錄）存放在 `%APPDATA%\Veloce`，解除安裝不會刪除。

## 新手教學

### 1. 你需要準備

- Windows 10/11 x64。
- Node.js 20+（[nodejs.org](https://nodejs.org)）。
- Rust 與 `x86_64-pc-windows-gnu` toolchain（[rustup.rs](https://rustup.rs)）。因為目前是從原始碼執行，所以需要。
- 至少一組服務商金鑰（見步驟 3），建議組合見下方。
- 選用：[VB-CABLE](https://vb-audio.com/Cable/)，只有「替你發聲」功能需要。請自行從官網下載安裝，本專案不附帶。

### 2. 從原始碼安裝與啟動（不想自己編譯請用上面的安裝程式）

```bash
git clone https://github.com/ekids9702122935/veloce-interpreter.git
cd veloce-interpreter
npm --prefix app install
npm run dev      # 編譯引擎並啟動開發模式
```

`npm run build` 可做正式版建置。第一次啟動時如果還沒設定任何金鑰，設定視窗會自動開啟。

### 3. 取得 API 金鑰

不需要全部申請，選擇建議組合或你已經有的就好。

| 服務商 | 用途 | 申請位置 |
| --- | --- | --- |
| Google Gemini | 翻譯、AI 回覆、報告（也可用於語音） | [aistudio.google.com/apikey](https://aistudio.google.com/apikey) |
| AssemblyAI | 語音辨識（我們測試中準確度最好） | [assemblyai.com/dashboard](https://www.assemblyai.com/dashboard/signup) |
| Deepgram | 語音辨識（低延遲） | [console.deepgram.com](https://console.deepgram.com/signup) |
| Groq | 快速、便宜的 LLM 替代方案 | [console.groq.com/keys](https://console.groq.com/keys) |

金鑰等同密碼：不要貼在聊天室、Issue 或截圖裡。如果外洩，請到該服務商後台刪除並重新建立。

### 4. 貼上金鑰並選擇服務商

1. 開啟設定視窗（懸浮窗上的齒輪按鈕），進入「**API 與模型設定**」。
2. 把各個金鑰貼到對應欄位，按旁邊的「**測試**」按鈕，出現綠色訊息就代表可用。
3. 在下拉選單選擇語音辨識服務商，翻譯（LLM）服務商維持 **Gemini**。

**建議組合：** 語音辨識用 AssemblyAI Streaming，翻譯用 Gemini。如果只有 Gemini 金鑰，可以先用 Gemini Live，但長時間講話時辨識穩定度較差。

### 5. 設定音訊來源

在「**音訊與 VB-CABLE 精靈**」分頁選擇要擷取聲音的喇叭；如果也想讓自己被口譯，再選擇你的麥克風。只有想讓 AI 語音以麥克風的形式送進會議軟體時，才需要 VB-CABLE。

### 6. 規劃（選用）並開始

- 在「**主頁 · 規劃**」分頁可建立會議或面試規劃（標題、參與者、議程、背景資料、參考文件），內容會帶入 AI 的上下文。
- 按「**以浮動面板開始**」或「**以字幕模式開始**」；不想規劃就按「**立即開始**」。也可以直接按懸浮窗上的 ▶。
- **面板模式**顯示雙語逐字稿與 AI 面板（回應 / 重點 / 提問）。**字幕模式**只在畫面下方顯示譯文；未完成的句子會留在畫面上，定稿出現後再停留一段時間讓你讀完。

### 7. 會議進行中

- 淡色斜體字是**草稿**，句子結束後會被定稿翻譯取代。
- 快捷鍵：`Ctrl+Shift+S` 面板／字幕切換、`Ctrl+Shift+H` 顯示／隱藏懸浮窗、`Ctrl+Shift+Space` AI 回答建議、`Ctrl+Space` 展開／收合 AI 面板、`Ctrl+Enter` 回應最新問題、`Ctrl+Shift+D` 開關代為發聲、`Ctrl+Shift+L` 開關耳機口譯。
- 用懸浮窗上的情境切換選擇「**會議**」或「**面試練習**」。

### 8. 詞彙表：修正人名與專有名詞

在「API 與模型設定」找到詞彙表輸入框。每行一項（一般詞彙也可以用逗號分隔）：

```
Veloce
Q3 路線圖
Ruruki=Rorelief|Ruraleaf|Robert Lee
```

- 一般詞彙會以提示方式送給 Deepgram／AssemblyAI，也會告訴翻譯模型這是正確拼法。
- `正確寫法=聽成1|聽成2` 會在辨識之後，把聽錯的寫法替換成正確寫法（不分大小寫；拉丁字母以完整單字比對）。

### 9. 會後整理

開啟「**會議紀錄與口說復盤**」，選一場會議後按「**生成會議紀錄**」（會議模式）或「**生成面試復盤**」（面試模式）。可以匯出成 Markdown。面試復盤只會分析你自己麥克風的發言。

### 10. 用量統計

在「API 與模型設定」最上方的「**API 用量統計**」，會顯示各服務商在本次會議與累計的語音時間與文字量。填入單價可估算費用，不填就只顯示用量。「重置統計」會清空累計。只有 Deepgram 提供餘額查詢，其他服務商請到各自後台查看。

### 11. 用母語說話，讓會議對方聽到翻譯（代發聲）

Veloce 可以把你的聲音變成翻譯後的語音，當作麥克風送進 Zoom、Meet 或 Teams：你的麥克風 → 語音辨識 → 翻譯 → 串流語音合成 → **虛擬麥克風** → 會議軟體。

1. **安裝虛擬音訊線（免費）。** 因授權因素 Veloce 不隨附也不重新散布。最簡單的是 [VB-CABLE](https://vb-audio.com/Cable/)（捐贈軟體）：解壓縮後以系統管理員身分執行 `VBCABLE_Setup_x64.exe`，再重新啟動 Windows。Voicemeeter 或任何開源虛擬音訊驅動也可以。
2. 打開 **音訊與 VB-CABLE 精靈** 分頁。「代發聲」卡片會帶你偵測裝置、選擇它（例如 `CABLE Input`），並播放測試音，Veloce 會在虛擬線的另一端驗證有沒有收到。
3. 在 Zoom / Meet / Teams 把**麥克風**選成對應的錄音端（例如 `CABLE Output`），喇叭維持你的耳機。強烈建議戴耳機。
4. 開啟**代發聲**。對方會聽到合成的翻譯語音；你的原聲預設靜音（也可選擇壓低或混合）。可選功能：耳機自我監聽、按住說話、備援語音供應商、**立即打斷**按鈕。
5. 預設在開始時用目標語言告知對方正在使用 AI 口譯一次。請保持開啟，或自己口頭說明。

語音合成使用 Gemini 或 Cartesia 串流（OpenAI 的 `gpt-4o-mini-tts` 將於 2027-01-06 下線）。卡片裡的延遲儀表會顯示從你說完一句到聽到第一個翻譯聲音的時間。若語音合成完全失敗，會暫時放行你的原聲，而不是讓對方聽到沉默。

## 疑難排解

- **金鑰測試失敗／「拒絕此 API Key」**：重新複製金鑰（不要有空白），並確認選的是對應的服務商。AssemblyAI 會在連線後才回報金鑰錯誤。
- **Deepgram 餘額顯示 403**：這把金鑰沒有帳務權限。請另建一把 Admin 或 Owner 角色的金鑰，或直接在 Deepgram 後台看餘額。語音辨識仍可正常使用。
- **完全沒有字幕**：檢查音訊分頁選的擷取裝置、該輸出裝置是否真的有聲音，以及 Windows 的麥克風隱私設定。
- **翻譯出現得很慢**：試試用 AssemblyAI 或 Deepgram 取代 Gemini Live，詞彙表不要太長，網路速度也有影響。
- **同一句出現兩次或漏字**：請更新到最新版；如果仍然發生，記下時間與使用的服務商後開 Issue（不要附上金鑰）。
- **「替你發聲」沒有聲音**：安裝 VB-CABLE，並在會議軟體中把麥克風選成它。
- **啟動時引擎錯誤**：確認已安裝 Node.js 與 Rust 的 `x86_64-pc-windows-gnu` toolchain，再重新執行 `npm run dev`。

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
