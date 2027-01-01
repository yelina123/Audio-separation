# Audio-separation

面向 Windows 的图形化音轨处理工具，基于 Rust + egui，通过调用系统 `PATH` 中的 **FFmpeg / ffprobe** 完成处理。

**核心概念：把每一个声道当作一条独立音轨。** 例如一个左右双声道的视频，会被拆成「左声道音轨」和「右声道音轨」两条音轨；5.1 则是 6 条音轨。每条都能单独导出、任意重排，再按新顺序合并封装。

## 功能特性

- **常见视频 / 音频格式**：点击选择或直接拖入窗口，由 ffprobe 自动识别音视频流（MP4、MKV、MOV、AVI、WebM、TS、MP3、WAV、FLAC、M4A、AAC、OGG、Opus 等，取决于本机 FFmpeg 支持的编解码器）。
- **声道即音轨 · 拆分与单独导出**：把每条音频流按声道展开为独立音轨，标注来源流与声道名（FL/FR/FC/LFE...）；可勾选批量导出或单条「单独导出 / 另存为」为单声道文件，支持 WAV(16/24-bit)、MP3、M4A/AAC、FLAC、OGG、Opus。
- **声道音轨重排**：用 ↑/↓ 调整列表顺序，第 1 条即输出左声道 L、第 2 条即输出右声道 R；提供「反转顺序（交换左右）」「恢复原始顺序」「仅保留第 1 条（单声道）」等快捷操作，再按新顺序合并封装回 MP4 / MKV / MOV 或纯音频文件。
- **自动匹配输出布局**：根据保留的声道音轨数量自动选择目标布局（1 条 = mono，2 条 = stereo，6 条 = 5.1，最多 8 条 = 7.1）。
- **保留视频画面**：输出视频时视频流原样复制（`-c:v copy`），只重编码音频。
- **FFmpeg 环境检测**：启动时在 `PATH` 中查找 `ffmpeg.exe` 与 `ffprobe.exe`；若未检测到，界面给出安装指引与下载链接，不捆绑第三方二进制。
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

## 使用示例

假设一个视频有左右两个声道（左=440 Hz，右=880 Hz）：

1. 打开视频后，声道音轨列表显示 **2 条**：音轨 #1 = 左声道 (FL)，音轨 #2 = 右声道 (FR)。
2. 在「① 拆分声道音轨 / 单独导出」中导出，得到 `video_stream1_FL.wav` 与 `video_stream1_FR.wav` 两个单声道文件。
3. 切到「② 重排声道音轨 / 合并封装」，点击「反转顺序（交换左右）」，列表变为音轨 #1 = FR、音轨 #2 = FL，再点击「按此顺序合并并导出」。
4. 输出的视频里左声道变成 880 Hz、右声道变成 440 Hz，画面保持不变。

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

- 每条音频流通过 ffprobe 的 `channels` 与 `channel_layout` 展开为 `ChannelTrack`，以「绝对流索引:声道索引」作为稳定标识。
- 提取单个声道使用 `pan=mono|c0=c<n>`；合并时使用 `pan` + `amerge=inputs=N` + `aformat=channel_layouts=<布局>`，保证输出声道顺序与列表完全一致。
- 因为经过滤镜处理，声道拆分与合并均需重编码音频（不能 `-c:a copy`）；视频流仍为原样复制。
- FFmpeg 进程通过 `-progress pipe:1` 输出进度，stderr 作为日志展示；在 Windows 上以 `CREATE_NO_WINDOW` 启动，避免弹出黑色控制台窗口。

## 许可证

MIT
