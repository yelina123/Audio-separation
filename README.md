# Audio-separation

面向 Windows 的图形化音轨处理工具，基于 Rust + egui，通过调用系统 `PATH` 中的 **FFmpeg / ffprobe** 完成处理。

## 功能特性

- **常见视频 / 音频格式**：通过点击选择或直接拖入窗口，由 ffprobe 自动识别所有音视频流（MP4、MKV、MOV、AVI、WebM、TS、MP3、WAV、FLAC、M4A、AAC、OGG、Opus 等，取决于本机 FFmpeg 支持的编解码器）。
- **逐条拆分音轨并单独导出**：列出每条音轨的流编号、编码、声道数、声道布局、采样率、码率、语言与标题；可勾选批量导出或单条「单独导出 / 另存为」，支持 WAV(16/24-bit)、MP3、M4A/AAC、FLAC、OGG、Opus 及原样复制。
- **音轨顺序重排**：通过 ↑/↓ 调整输出文件中的音轨排列，可移除或恢复音轨，并重新封装为 MP4 / MKV / MOV 或纯音频文件；视频流默认原样复制（不重编码）。
- **声道 L/R 编排**：为立体声（L/R）、单声道、5.1 环绕声的每个输出通道指定「来源音轨 + 来源通道」，使用 FFmpeg `pan` + `amerge` 精确取通道；提供「交换左右声道」「两条音轨 → 左/右声道」「双单声道合成立体声」快捷预设，另支持多轨混音（`amix` + 限幅）。
- **重新封装回音频或视频**：可保留原视频画面并输出 MP4 / MKV / MOV，或仅输出音频；支持原样复制、AAC、MP3、FLAC、PCM、Vorbis、Opus 等编码。
- **FFmpeg 环境检测**：启动时自动在 `PATH` 中查找 `ffmpeg.exe` 与 `ffprobe.exe`；若未检测到，界面会给出安装指引与下载链接，不会尝试下载或捆绑第三方二进制。
- **进度与日志**：显示 FFmpeg 实时进度、实际执行命令及错误日志，便于排查。

## 环境要求

- Windows 10 / 11（x64）
- 已安装 FFmpeg，且 `ffmpeg.exe` 与 `ffprobe.exe` 位于系统 `PATH` 中

### 安装 FFmpeg（任选一种）

```powershell
# 方式一：winget（推荐）
winget install --id Gyan.FFmpeg -E

# 方式二：Chocolatey
choco install ffmpeg
```

或手动下载 [gyan.dev FFmpeg builds](https://www.gyan.dev/ffmpeg/builds/) 的 `ffmpeg-release-essentials.zip`，解压后将 `bin` 目录加入系统环境变量 `PATH`（需重启已打开的程序）。验证：

```powershell
ffmpeg -version
ffprobe -version
```

## 使用方式

1. 双击运行 `audio-separation.exe`（或从源码构建）。
2. 若顶部显示「FFmpeg 已就绪」，点击「选择视频 / 音频」或直接把文件拖入窗口。
3. 根据需求切换三个页签：
   - **① 拆分与单独导出**：选择导出格式，单条导出或勾选后「全部单独导出」。
   - **② 音轨重排与封装**：用 ↑/↓ 调整顺序，设置输出容器与音频编码，点击「按此顺序重新封装」。
   - **③ 声道 L/R 编排**：选择目标布局与各通道来源（或使用快捷预设），点击「按声道编排导出」。
4. 在「导出设置」中指定输出目录、容器/编码与可选文件名，产物默认保存在源文件所在目录。

命令行快速检测 FFmpeg：

```powershell
.\audio-separation.exe --check
```

## 从源码构建

需要 Rust 工具链（[rustup](https://rustup.rs/)）：

```powershell
cargo build --release
```

生成的可执行文件位于 `target\release\audio-separation.exe`。运行单元测试：

```powershell
cargo test
```

## 实现说明

- 所有音轨以容器内的**绝对流索引**定位（`-map 0:<index>`），避免同类型流编号歧义。
- 声道映射使用 `pan=mono|c0=c<n>` 精确选取源通道，再由 `amerge` 合成目标布局，最后用 `aformat` 保证声道布局一致；混音模式使用 `amix=...:normalize=0` 加 `alimiter` 防止削波。
- FFmpeg 进程通过 `-progress pipe:1` 输出进度，stderr 作为日志展示；在 Windows 上以 `CREATE_NO_WINDOW` 启动，避免弹出黑色控制台窗口。

## 许可证

MIT
