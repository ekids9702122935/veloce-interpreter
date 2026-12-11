# Third-party notices

Veloce 使用下列開源套件，各套件依其授權條款提供。這份清單只列出直接依賴；發佈正式版之前，建議用 `cargo about` 與 `license-checker` 產生包含間接依賴的完整清單。

## App (npm, runtime)

| Package | License |
|---|---|
| electron | MIT（內含 Chromium，其授權隨 Electron 附帶於 `LICENSES.chromium.html`） |
| react, react-dom | MIT |
| zustand | MIT |
| sql.js | MIT |
| pdf-parse | MIT |
| lucide-react | ISC |

建置工具（vite、tailwindcss、typescript、esbuild 等）都採用 MIT/ISC/Apache-2.0 等寬鬆授權。其中 `caniuse-lite` 是 CC-BY-4.0，只在建置時使用。

## Engine (Rust crates)

| Crate | License |
|---|---|
| tokio, tokio-tungstenite, tracing, tracing-subscriber, wasapi | MIT |
| futures-util, reqwest, serde, serde_json, anyhow, base64, uuid, chrono, rtrb, rubato | MIT OR Apache-2.0 |
| cpal | Apache-2.0 |

## 外部軟體與服務（未隨附）

- **VB-CABLE**（VB-Audio Software）為捐贈軟體，本專案不重新散布，請使用者自行從官網下載。
- Gemini、OpenAI、Deepgram、Groq、Cartesia、ElevenLabs 等 AI 服務由使用者自行申請金鑰，並受各服務條款約束。
- Gemini TTS 的預設聲音名稱（Kore、Puck、Charon、Aoede）屬於 Google 的服務設定。
