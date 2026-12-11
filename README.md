# Veloce

**English** · [繁體中文](README.zh-TW.md) · [简体中文](README.zh-CN.md)

> A local-first, **bring-your-own-API-key (BYOK)** two-way live interpreter for Windows meetings: it understands the other side, speaks for you, and writes up the meeting afterwards.

Veloce uses a Rust audio engine to capture system sound and your microphone, transcribes and translates it live into bilingual subtitles, and can turn your words into the other party's language with AI speech through a virtual microphone. It does not join meetings as a bot, so it works with any meeting software.

> **You bring your own API keys.** Veloce has no account system and no server of its own. You create keys with the AI providers you want to use (many offer a free tier or trial credit; check each provider's current terms), paste them into Veloce, and usage is billed by those providers directly to you. Keys are stored encrypted on your PC.

## Features

- **Two-way interpreting**: the other party's speech becomes subtitles or is read to your headphones in your language; your speech can be translated and spoken into the meeting (needs VB-CABLE).
- **Rust audio engine**: WASAPI process loopback excludes Veloce's own sound to avoid echo; built-in VAD sentence splitting and multi-speaker separation.
- **Mix and match providers**: speech recognition via Gemini Live, Deepgram Nova-3, AssemblyAI Streaming or OpenAI Whisper (Deepgram and AssemblyAI use your custom glossary); LLM via Gemini, OpenAI, Groq or local Ollama; TTS via Gemini, Cartesia or OpenAI.
- **Live draft, then final**: a dimmed draft translation appears immediately; when the sentence ends it is re-translated with the previous sentences as context and replaces the draft. Custom glossary with "heard as A|B" replacement rules.
- **Local data**: meeting records and your knowledge base live in a local SQLite file; API keys are encrypted with Windows. Nothing is sent anywhere except to the providers you choose.
- **Personal knowledge base (RAG)**: import a résumé, slides or project docs so reply suggestions can use them.
- **Meeting and interview planning**: a home page for planning sessions with agenda, background and reference documents.
- **After-meeting reports**: meeting mode produces a summary, decisions, action items and structured minutes; interview mode adds grammar and wording feedback on **your own** speech. Reports and Markdown export follow the UI language.
- **API usage stats**: local tracking of audio time and text volume per provider with optional prices for cost estimates; Deepgram can show its remaining balance. These are local estimates, not official bills.
- **UI languages**: 繁體中文, 简体中文, English, 日本語, 한국어, Español.

## Download

Download the latest installer from the [Releases page](https://github.com/ekids9702122935/veloce-interpreter/releases):

- `Veloce-Setup-x.y.z.exe`: installer (per-user, no admin rights needed; you can choose the folder).
- `Veloce-x.y.z-x64.zip`: portable version, just unzip and run `Veloce.exe`.

You do **not** need Node.js or Rust to use the installer; they are only needed to build from source. You still need your own API keys (see below).

**About the Windows SmartScreen warning:** the installer is not code-signed yet, so Windows may show "Windows protected your PC". Click **More info → Run anyway** if you downloaded it from this repository's Releases page. Code signing requires a paid certificate or a signing service (for example a commercial OV/EV certificate, Microsoft's Trusted Signing, or SignPath for open-source projects), which this project may add later.

The installed app keeps its data (settings, encrypted keys, meeting records) in `%APPDATA%\Veloce`; uninstalling does not delete it.

## Beginner tutorial

### 1. What you need

- Windows 10/11 x64.
- Node.js 20+ ([nodejs.org](https://nodejs.org)).
- Rust with the `x86_64-pc-windows-gnu` toolchain ([rustup.rs](https://rustup.rs)). Only needed because you build from source.
- At least one provider key (see step 3). The recommended pair is below.
- Optional: [VB-CABLE](https://vb-audio.com/Cable/), only for the "speak for me" feature. Download it from the official site yourself; it is not bundled.

### 2. Install and run from source (skip this if you use the installer)

```bash
git clone https://github.com/ekids9702122935/veloce-interpreter.git
cd veloce-interpreter
npm --prefix app install
npm run dev      # builds the engine and starts development mode
```

`npm run build` makes a production build. On first launch, if no key is configured, the settings window opens by itself.

### 3. Get your API keys

You do not need all of these. Pick the recommended setup or whatever you already have.

| Provider | Used for | Where to get a key |
| --- | --- | --- |
| Google Gemini | Translation, AI replies, reports (and optional speech) | [aistudio.google.com/apikey](https://aistudio.google.com/apikey) |
| AssemblyAI | Speech recognition (best accuracy in our testing) | [assemblyai.com/dashboard](https://www.assemblyai.com/dashboard/signup) |
| Deepgram | Speech recognition (low latency) | [console.deepgram.com](https://console.deepgram.com/signup) |
| Groq | Fast, cheap LLM alternative | [console.groq.com/keys](https://console.groq.com/keys) |

Treat keys like passwords: never post them in chat, issues or screenshots. If one leaks, delete it in the provider's console and create a new one.

### 4. Paste keys and choose providers

1. Open the settings window (the gear button on the floating window) and go to **API & model settings**.
2. Paste each key into its field and press the matching **Test** button. A green message means it works.
3. Choose the speech-recognition provider from the dropdown and keep **Gemini** as the translation (LLM) provider.

**Recommended setup:** AssemblyAI Streaming for speech recognition + Gemini for translation. With only a Gemini key you can start with Gemini Live, but recognition quality on long speech is less steady.

### 5. Audio source

In the **Audio & VB-CABLE wizard** tab choose the speaker whose sound should be captured and, if you want to be interpreted too, your microphone. VB-CABLE is only needed if you want AI speech to flow into your meeting app as a microphone.

### 6. Plan (optional) and start

- On the **Home** tab you can create a meeting or interview plan (title, participants, agenda, background, reference documents). The content is added to the AI's context.
- Press **Start as floating panel** or **Start as subtitle mode**, or **Start now** to skip planning. You can also press the ▶ button on the floating window.
- **Panel mode** shows bilingual transcript plus the AI panel (Reply / Notes / Ask). **Subtitle mode** shows only translated lines at the bottom of the screen; unfinished sentences stay visible until their final translation has been shown for a readable time.

### 7. During the meeting

- Dimmed italic text is a **draft**; it is replaced by the final translation when the sentence ends.
- Shortcuts: `Ctrl+Shift+S` panel/subtitle switch, `Ctrl+Shift+H` show/hide window, `Ctrl+Shift+Space` AI reply suggestion, `Ctrl+Space` expand/collapse the AI panel, `Ctrl+Enter` reply to the latest question, `Ctrl+Shift+D` toggle speak-for-me, `Ctrl+Shift+L` toggle headphone interpreting.
- Use the mode switch on the floating window to choose **Meeting** or **Interview practice**.

### 8. Glossary: fix names and terms

In **API & model settings** find the glossary box. One entry per line (commas also separate plain terms):

```
Veloce
Q3 roadmap
Ruruki=Rorelief|Ruraleaf|Robert Lee
```

- A plain term is sent to Deepgram/AssemblyAI as a hint and to the translator as the correct spelling.
- `Correct=heard1|heard2` rewrites the misheard spellings to the correct one after recognition (case-insensitive, whole words for Latin text).

### 9. After the meeting

Open **Meeting history**, pick a meeting and press **Generate meeting minutes** (meeting mode) or **Generate interview review** (interview mode). You can export everything to Markdown. The interview review only analyses your own microphone lines.

### 10. Usage stats

At the top of **API & model settings**, **API usage statistics** shows audio time and text volume per provider for this session and cumulative. Fill in a unit price to see a cost estimate, or leave it empty to show amounts only. **Reset statistics** clears the totals. Only Deepgram offers a balance lookup; for other providers check their consoles.

### 11. Speak your language, let the meeting hear the translation (voice dubbing)

Veloce can turn your voice into translated speech and feed it to Zoom, Meet or Teams as a microphone: your mic → speech recognition → translation → streaming speech synthesis → a **virtual microphone** → the meeting app.

1. **Install a virtual audio cable (free).** Veloce does not ship or redistribute one, because of licensing. The easiest choice is [VB-CABLE](https://vb-audio.com/Cable/) (donationware): unzip it, run `VBCABLE_Setup_x64.exe` as administrator, and restart Windows. Voicemeeter or any open-source virtual audio driver also works.
2. Open the **Audio & VB-CABLE wizard** tab. The **voice dubbing** card walks you through detecting the device, choosing it (for example `CABLE Input`), and playing a test tone that Veloce verifies on the cable's other end.
3. In Zoom / Meet / Teams set the **microphone** to the matching capture side (for example `CABLE Output`) and keep the speaker on your headphones. Wearing headphones is strongly recommended.
4. Turn on **voice dubbing**. Others now hear the synthesized translation; your original voice is muted (or ducked / mixed, your choice). Optional: hear your own translated voice in your headphones, push-to-talk, a fallback speech provider, and an **Interrupt** button.
5. By default Veloce announces once at the start, in the target language, that an AI interpreter is being used. Keep this on, or say it yourself.

Text-to-speech uses Gemini or Cartesia streaming (OpenAI's `gpt-4o-mini-tts` retires on 2027-01-06). The latency meter in the card shows the time from the end of your sentence to the first translated sound. If speech synthesis fails entirely, your own voice is let through for a few seconds instead of silence.

#### Using your own voice (optional voice cloning)

In the voice dubbing card, **My voice** can clone your own voice with **Cartesia** (about 30 seconds of audio) or **ElevenLabs** (Instant Voice Clone, 1 to 2 minutes recommended, paid plan) so others hear the translation in your voice. Safeguards built in: you can only record yourself, you must tick a consent statement and read it aloud at the start of the recording, the recording goes straight from memory to the provider (nothing is saved to disk) and Veloce stores only the voice ID, the AI interpreter notice cannot be turned off while the cloned voice is in use, the cloned voice is never used for other people's speech, and **Delete my cloned voice** removes it at the provider as well. Cloning requires that provider's API key. While recording, the screen walks you through the consent statement and then a list of ready-made sentences to read aloud, so you never have to improvise. Follow the provider's terms of service and the laws where you and your participants are; never clone someone else's voice.

## Troubleshooting

- **A key test fails / "rejected this API key"**: re-copy the key without spaces and check you chose the matching provider. AssemblyAI reports a bad key right after connecting.
- **Deepgram balance shows 403**: the key lacks billing permission. Create a key with the Admin or Owner role, or just read the balance in the Deepgram console. Recognition still works.
- **No subtitles at all**: check the capture device in the audio tab, that audio is actually playing through the selected output, and the Windows microphone privacy setting.
- **Translation shows up late**: try AssemblyAI or Deepgram instead of Gemini Live, and keep the glossary short. Network speed matters too.
- **The same words appear twice or text is missing**: update to the latest version; if it persists, note the time and the provider and open an issue (do not include keys).
- **"Speak for me" is silent**: install VB-CABLE and select it as the microphone in your meeting app.
- **Engine error at startup**: make sure Node.js and the Rust `x86_64-pc-windows-gnu` toolchain are installed and run `npm run dev` again.

## Architecture

```
app/      Electron + React (Vite, Tailwind, zustand) UI, local storage, key management
engine/   Rust audio engine: capture, DSP/VAD, provider integrations, talks to the app over a local WebSocket
scripts/  build and smoke-test scripts
```

## Responsible use

- **Notice and consent**: tell other participants before using AI speech to speak for you or recording a transcript. Some jurisdictions require everyone's consent to record.
- **Privacy mode**: the floating window can be hidden from screen sharing (off by default) to protect your notes and personal data. Do not use Veloce in interviews, exams or any setting that forbids outside assistance.
- **Interview practice mode** is for rehearsing interviews and practicing answers.
- Follow each AI provider's terms of service.

## License

Apache License 2.0, see [LICENSE](LICENSE). Third-party licenses are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

This project is independent and is not affiliated with, authorized or endorsed by any commercial meeting-translation product. Product names and trademarks mentioned belong to their owners.
