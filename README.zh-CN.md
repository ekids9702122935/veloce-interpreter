# Veloce

[English](README.md) · [繁體中文](README.zh-TW.md) · **简体中文**

> 本机优先、**自备 API 密钥（BYOK）** 的 Windows 双向实时口译工具：听懂对方、替你发声，会后帮你整理。

Veloce 用 Rust 写的音频引擎截取系统声音与麦克风，实时转写翻译成双语字幕；需要时再用 AI 语音把你的话翻成对方语言，通过虚拟麦克风送进会议。它不需要加入会议的机器人，任何会议软件都能用。

> **你需要自备 API 密钥。** Veloce 没有账号系统，也没有自己的服务器。你向想使用的 AI 服务商申请密钥（很多服务商提供免费额度或试用金，实际条件请看各家最新说明），贴进 Veloce 即可，用量由该服务商直接向你计费。密钥以 Windows 系统加密保存在你的电脑上。

## 特色

- **双向口译**：对方的话翻成你的语言显示成字幕或在耳机播放；你的话翻成对方语言，以 AI 语音送进会议（需 VB-CABLE）。
- **Rust 音频引擎**：WASAPI process loopback 截取时会排除本程序自己的声音，避免回音；内置 VAD 断句与多讲者分辨。
- **服务商可自由混搭**：语音辨识可选 Gemini Live、Deepgram Nova-3、AssemblyAI Streaming、OpenAI Whisper（Deepgram 与 AssemblyAI 支持自定义词汇表）；LLM 可选 Gemini、OpenAI、Groq 或本机 Ollama；TTS 可选 Gemini、Cartesia、OpenAI。
- **实时草稿与定稿**：先以淡色显示实时草稿，句子结束后再带前后文重新翻译并取代草稿。支持自定义词汇表与「听成 A|B」替换规则。
- **数据留在本机**：会议纪录与知识库存在本机 SQLite，API 密钥以 Windows 系统加密保存。除了你选用的 AI 服务商，不会传到任何服务器。
- **个人知识库（RAG）**：导入履历、演示文稿或项目文档，回复建议会参考这些内容。
- **会议与面试规划**：主页可预先规划议程、背景数据与参考文档。
- **会后整理**：会议模式产出摘要、决议、待办与结构化纪录；面试模式另外提供**你自己**发言的文法与用语建议。报告与 Markdown 导出会使用界面语言。
- **API 用量统计**：在本机统计各服务的语音时间与文字量，可自填单价估算费用；Deepgram 可查找剩余余额。数字仅为本机估算，不是官方帐单。
- **多国界面语言**：繁体中文、简体中文、English、日本语、한국어、Español。

## 下载

从 [Releases 页面](https://github.com/ekids9702122935/veloce-interpreter/releases) 下载最新版：

- `Veloce-Setup-x.y.z.exe`：安装程序（只安装给目前用户，不需要系统管理员权限，可自选安装文件夹）。
- `Veloce-x.y.z-x64.zip`：免安装版，解压缩后运行 `Veloce.exe` 即可。

使用安装程序**不需要**安装 Node.js 或 Rust，那些只有从源代码建置时才需要。你仍然需要自备 API 密钥（见下方教学）。

**关于 Windows SmartScreen 警告：** 安装程序目前还没有代码签章，Windows 可能显示「Windows 已保护您的电脑」。如果你是从本项目的 Releases 页面下载的，请点「**其他信息 → 仍要运行**」。代码签章需要付费凭证或签章服务（例如商用 OV／EV 凭证、Microsoft Trusted Signing，或开源项目可申请的 SignPath），之后可能会加入。

安装版的数据（设置、加密后的密钥、会议纪录）存放在 `%APPDATA%\Veloce`，卸载不会删除。

## 新手教学

### 1. 你需要准备

- Windows 10/11 x64。
- Node.js 20+（[nodejs.org](https://nodejs.org)）。
- Rust 与 `x86_64-pc-windows-gnu` toolchain（[rustup.rs](https://rustup.rs)）。因为目前是从源代码运行，所以需要。
- 至少一组服务商密钥（见步骤 3），建议组合见下方。
- 选用：[VB-CABLE](https://vb-audio.com/Cable/)，只有「替你发声」功能需要。请自行从官网下载安装，本项目不附带。

### 2. 从源码安装与启动（不想自己编译请用上面的安装程序）

```bash
git clone https://github.com/ekids9702122935/veloce-interpreter.git
cd veloce-interpreter
npm --prefix app install
npm run dev      # 编译引擎并启动开发模式
```

`npm run build` 可做正式版建置。第一次启动时如果还没设置任何密钥，设置窗口会自动打开。

### 3. 取得 API 密钥

不需要全部申请，选择建议组合或你已经有的就好。

| 服务商 | 用途 | 申请位置 |
| --- | --- | --- |
| Google Gemini | 翻译、AI 回复、报告（也可用于语音） | [aistudio.google.com/apikey](https://aistudio.google.com/apikey) |
| AssemblyAI | 语音辨识（我们测试中准确度最好） | [assemblyai.com/dashboard](https://www.assemblyai.com/dashboard/signup) |
| Deepgram | 语音辨识（低延迟） | [console.deepgram.com](https://console.deepgram.com/signup) |
| Groq | 快速、便宜的 LLM 替代方案 | [console.groq.com/keys](https://console.groq.com/keys) |

密钥等同密码：不要贴在聊天室、Issue 或截屏里。如果外泄，请到该服务商后台删除并重新创建。

### 4. 粘贴密钥并选择服务商

1. 打开设置窗口（悬浮窗上的齿轮按钮），进入「**API 与模型设置**」。
2. 把各个密钥贴到对应字段，按旁边的「**测试**」按钮，出现绿色消息就代表可用。
3. 在下拉菜单选择语音辨识服务商，翻译（LLM）服务商维持 **Gemini**。

**建议组合：** 语音辨识用 AssemblyAI Streaming，翻译用 Gemini。如果只有 Gemini 密钥，可以先用 Gemini Live，但长时间讲话时辨识稳定度较差。

### 5. 设置音频来源

在「**音频与 VB-CABLE 精灵**」分页选择要截取声音的喇叭；如果也想让自己被口译，再选择你的麦克风。只有想让 AI 语音以麦克风的形式送进会议软件时，才需要 VB-CABLE。

### 6. 规划（选用）并开始

- 在「**主页 · 规划**」分页可创建会议或面试规划（标题、参与者、议程、背景数据、参考文档），内容会带入 AI 的上下文。
- 按「**以浮动面板开始**」或「**以字幕模式开始**」；不想规划就按「**立即开始**」。也可以直接按悬浮窗上的 ▶。
- **面板模式**显示双语逐字稿与 AI 面板（回应 / 重点 / 提问）。**字幕模式**只在画面下方显示译文；未完成的句子会留在画面上，定稿出现后再停留一段时间让你读完。

### 7. 会议进行中

- 淡色斜体字是**草稿**，句子结束后会被定稿翻译取代。
- 快捷键：`Ctrl+Shift+S` 面板／字幕切换、`Ctrl+Shift+H` 显示／隐藏悬浮窗、`Ctrl+Shift+Space` AI 回答建议、`Ctrl+Space` 展开／收合 AI 面板、`Ctrl+Enter` 回应最新问题、`Ctrl+Shift+D` 开关代为发声、`Ctrl+Shift+L` 开关耳机口译。
- 用悬浮窗上的情境切换选择「**会议**」或「**面试练习**」。

### 8. 词汇表：修正人名与专有名词

在「API 与模型设置」找到词汇表输入框。每行一项（一般词汇也可以用逗号分隔）：

```
Veloce
Q3 路线图
Ruruki=Rorelief|Ruraleaf|Robert Lee
```

- 一般词汇会以提示方式送给 Deepgram／AssemblyAI，也会告诉翻译模型这是正确拼法。
- `正确写法=听成1|听成2` 会在辨识之后，把听错的写法替换成正确写法（不分大小写；拉丁字母以完整单字比对）。

### 9. 会后整理

打开「**会议纪录与口说复盘**」，选一场会议后按「**生成会议纪录**」（会议模式）或「**生成面试复盘**」（面试模式）。可以导出成 Markdown。面试复盘只会分析你自己麦克风的发言。

### 10. 用量统计

在「API 与模型设置」最上方的「**API 用量统计**」，会显示各服务商在本次会议与累计的语音时间与文字量。填入单价可估算费用，不填就只显示用量。「重置统计」会清空累计。只有 Deepgram 提供余额查找，其他服务商请到各自后台查看。

### 11. 用母语说话，让会议对方听到翻译（代发声）

Veloce 可以把你的声音变成翻译后的语音，当作麦克风送进 Zoom、Meet 或 Teams：你的麦克风 → 语音识别 → 翻译 → 流式语音合成 → **虚拟麦克风** → 会议软件。

1. **安装虚拟音频线（免费）。** 因授权原因 Veloce 不随附也不重新分发。最简单的是 [VB-CABLE](https://vb-audio.com/Cable/)（捐赠软件）：解压后以管理员身份运行 `VBCABLE_Setup_x64.exe`，然后重启 Windows。Voicemeeter 或任何开源虚拟音频驱动也可以。
2. 打开 **音频与 VB-CABLE 向导** 标签页。「代发声」卡片会带你检测设备、选择它（例如 `CABLE Input`），并播放测试音，Veloce 会在虚拟线的另一端验证是否收到。
3. 在 Zoom / Meet / Teams 把**麦克风**选为对应的录音端（例如 `CABLE Output`），扬声器保持你的耳机。强烈建议戴耳机。
4. 开启**代发声**。对方会听到合成的翻译语音；你的原声默认静音（也可选择压低或混合）。可选功能：耳机自我监听、按住说话、备用语音供应商、**立即打断**按钮。
5. 默认在开始时用目标语言告知对方正在使用 AI 口译一次。请保持开启，或自己口头说明。

语音合成使用 Gemini 或 Cartesia 流式（OpenAI 的 `gpt-4o-mini-tts` 将于 2027-01-06 下线）。卡片里的延迟仪表会显示从你说完一句到听到第一个翻译声音的时间。若语音合成完全失败，会暂时放行你的原声，而不是让对方听到沉默。

## 疑难排解

- **密钥测试失败／「拒绝此 API Key」**：重新拷贝密钥（不要有空白），并确认选的是对应的服务商。AssemblyAI 会在连接后才回报密钥错误。
- **Deepgram 余额显示 403**：这把密钥没有帐务权限。请另建一把 Admin 或 Owner 角色的密钥，或直接在 Deepgram 后台看余额。语音辨识仍可正常使用。
- **完全没有字幕**：检查音频分页选的截取设备、该输出设备是否真的有声音，以及 Windows 的麦克风隐私设置。
- **翻译出现得很慢**：试试用 AssemblyAI 或 Deepgram 取代 Gemini Live，词汇表不要太长，网络速度也有影响。
- **同一句出现两次或漏字**：请更新到最新版；如果仍然发生，记下时间与使用的服务商后开 Issue（不要附上密钥）。
- **「替你发声」没有声音**：安装 VB-CABLE，并在会议软件中把麦克风选成它。
- **启动时引擎错误**：确认已安装 Node.js 与 Rust 的 `x86_64-pc-windows-gnu` toolchain，再重新运行 `npm run dev`。

## 架构

```
app/      Electron + React（Vite、Tailwind、zustand）界面、本机保存、密钥管理
engine/   Rust 音频引擎：截取、DSP/VAD、服务商串接，通过本机 WebSocket 与 app 沟通
scripts/  建置与冒烟测试脚本
```

## 负责任的使用

- **告知与同意**：使用 AI 语音代为发言或录下逐字稿前，请先告知其他与会者。部分国家或地区录音须取得所有人同意。
- **隐私模式**：悬浮窗可设置为分享画面时不显示（预设关闭），用途是保护你的笔记与个人数据不被分享出去。请勿用于面试、考试或任何禁止外部协助的场合。
- **面试练习模式**是给你模拟面试、练习回答用的。
- 使用各 AI 服务时，请遵守该服务商的使用条款。

## 授权

本项目采用 [Apache License 2.0](LICENSE) 授权。第三方套件的授权请见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

本项目为独立开发，与任何商业会议翻译产品无关联，也未经其授权或背书。文中提及的产品名称与商标属于各自的所有者。
