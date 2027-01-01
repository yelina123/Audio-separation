//! FFmpeg / ffprobe 检测、媒体信息解析、命令构建与执行。
//! 核心模型：把每个声道展开为一条独立音轨（ChannelTrack），拆分与重排均以声道为单位。

use crate::model::{
    layout_for_channel_count, AudioCodecMode, AudioTrack, ChannelTrack, MediaInfo, OutputKind,
    SplitFormat, VideoStream,
};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::thread;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 从系统 PATH 中找到的 FFmpeg 工具链。
#[derive(Debug, Clone)]
pub struct Toolchain {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub version: String,
}

pub const FFMPEG_INSTALL_GUIDE: &str = "\
未在系统 PATH 中检测到 FFmpeg（需要 ffmpeg.exe 与 ffprobe.exe）。\n\
请自行安装并重启本程序：\n\
  方式一（推荐）：winget install --id Gyan.FFmpeg -E\n\
  方式二：choco install ffmpeg\n\
  方式三：访问 https://www.gyan.dev/ffmpeg/builds/ 下载 ffmpeg-release-essentials.zip，\n\
          解压后将 bin 文件夹加入系统环境变量 PATH。\n\
安装后可在 CMD 中执行 ffmpeg -version 与 ffprobe -version 验证。";

fn apply_no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

fn find_in_path(bin: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let exe_suffix = if cfg!(windows) { ".exe" } else { "" };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(format!("{bin}{exe_suffix}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn probe_version(bin: &Path) -> Result<String, String> {
    let mut cmd = Command::new(bin);
    cmd.arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_no_window(&mut cmd);
    let output = cmd.output().map_err(|e| format!("无法运行 {}: {e}", bin.display()))?;
    if !output.status.success() {
        return Err(format!("{} 运行失败（退出码 {:?}）", bin.display(), output.status.code()));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text.lines().next().unwrap_or("FFmpeg").trim().to_string())
}

/// 检测 PATH 中可用的 FFmpeg 与 ffprobe。
pub fn detect_toolchain() -> Result<Toolchain, String> {
    let ffmpeg = find_in_path("ffmpeg").ok_or_else(|| FFMPEG_INSTALL_GUIDE.to_string())?;
    let ffprobe = find_in_path("ffprobe").ok_or_else(|| {
        format!("已找到 ffmpeg，但未在 PATH 中找到 ffprobe。\n{FFMPEG_INSTALL_GUIDE}")
    })?;
    let version = probe_version(&ffmpeg)?;
    probe_version(&ffprobe)?;
    Ok(Toolchain {
        ffmpeg,
        ffprobe,
        version,
    })
}

fn json_str(v: &serde_json::Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != "N/A")
}

fn json_u64(v: &serde_json::Value, key: &str) -> Option<u64> {
    v.get(key).and_then(|x| x.as_u64()).or_else(|| {
        json_str(v, key).and_then(|s| s.parse::<u64>().ok())
    })
}

fn json_f64(v: &serde_json::Value, key: &str) -> Option<f64> {
    v.get(key)
        .and_then(|x| x.as_f64())
        .or_else(|| json_str(v, key).and_then(|s| s.parse::<f64>().ok()))
}

/// 将一条原始音频流按声道展开为多条「声道音轨」。
pub fn expand_channel_tracks(track: &AudioTrack) -> Vec<ChannelTrack> {
    let tags = track.channel_tags();
    (0..track.channels.max(1))
        .map(|c| {
            let tag = tags.get(c as usize).map(|s| s.as_str()).unwrap_or("c0");
            ChannelTrack::from_audio_track(track, c, tag)
        })
        .collect()
}

/// 调用 ffprobe 解析媒体信息，并把每个声道展开为独立音轨。
pub fn probe_media(ffprobe: &Path, input: &Path) -> Result<MediaInfo, String> {
    let mut cmd = Command::new(ffprobe);
    cmd.args([
        "-v", "error",
        "-print_format", "json",
        "-show_format",
        "-show_streams",
    ])
    .arg(input)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    apply_no_window(&mut cmd);

    let output = cmd
        .output()
        .map_err(|e| format!("无法运行 ffprobe：{e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!("ffprobe 解析失败：{}", if stderr.is_empty() { "未知错误".into() } else { stderr }));
    }
    let root: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("ffprobe 输出解析失败：{e}"))?;

    let format = root.get("format").cloned().unwrap_or(serde_json::Value::Null);
    let mut info = MediaInfo {
        path: input.to_path_buf(),
        format_name: json_str(&format, "format_name").unwrap_or_default(),
        duration_secs: json_f64(&format, "duration").unwrap_or(0.0),
        size_bytes: json_u64(&format, "size").unwrap_or(0),
        ..Default::default()
    };

    if let Some(streams) = root.get("streams").and_then(|s| s.as_array()) {
        for s in streams {
            let index = json_u64(s, "index").unwrap_or(0) as usize;
            match json_str(s, "codec_type").as_deref() {
                Some("video") => {
                    info.video_streams.push(VideoStream {
                        index,
                        codec: json_str(s, "codec_name").unwrap_or_else(|| "video".into()),
                        width: json_u64(s, "width").map(|v| v as u32),
                        height: json_u64(s, "height").map(|v| v as u32),
                    });
                }
                Some("audio") => {
                    let channels = json_u64(s, "channels").unwrap_or(2) as u32;
                    let tags = s.get("tags").cloned().unwrap_or(serde_json::Value::Null);
                    let track = AudioTrack {
                        index,
                        codec: json_str(s, "codec_name").unwrap_or_else(|| "audio".into()),
                        channels,
                        channel_layout: json_str(s, "channel_layout").unwrap_or_default(),
                        sample_rate: json_str(s, "sample_rate").unwrap_or_default(),
                        bit_rate: json_u64(s, "bit_rate"),
                        language: json_str(&tags, "language"),
                        title: json_str(&tags, "title"),
                        duration_secs: json_f64(s, "duration").unwrap_or(info.duration_secs),
                    };
                    info.channel_tracks.extend(expand_channel_tracks(&track));
                    info.audio_streams.push(track);
                }
                _ => {}
            }
        }
    }
    Ok(info)
}

fn common_prefix() -> Vec<String> {
    vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-loglevel".into(),
        "warning".into(),
        "-stats_period".into(),
        "0.5".into(),
        "-progress".into(),
        "pipe:1".into(),
        "-y".into(),
    ]
}

/// 生成「单独导出某一条声道音轨」的 FFmpeg 参数（pan 精确取出单个声道）。
pub fn build_split_args(
    input: &Path,
    channel: &ChannelTrack,
    output: &Path,
    format: SplitFormat,
) -> Vec<String> {
    let filter = format!(
        "[0:{}]pan=mono|c0=c{}[ch]",
        channel.stream_index, channel.channel_index
    );
    let mut args = common_prefix();
    args.push("-i".into());
    args.push(input.to_string_lossy().into_owned());
    args.extend(["-filter_complex".into(), filter, "-map".into(), "[ch]".into()]);
    args.extend(["-vn".into(), "-sn".into(), "-dn".into()]);
    args.extend(format.codec_args());
    args.extend(["-map_metadata".into(), "0".into()]);
    args.push(output.to_string_lossy().into_owned());
    args
}

/// 生成「按当前顺序合并声道音轨并重新封装」的 FFmpeg 参数。
/// 列表第 1 条 = 目标布局的第 1 声道（立体声时为左声道 L），第 2 条 = 右声道 R，依此类推。
pub fn build_merge_args(
    input: &Path,
    order: &[ChannelTrack],
    video_stream: Option<usize>,
    output: &Path,
    kind: OutputKind,
    codec: AudioCodecMode,
) -> Result<Vec<String>, String> {
    if order.is_empty() {
        return Err("至少需要保留一条声道音轨。".into());
    }
    let (layout, _) = layout_for_channel_count(order.len())
        .ok_or_else(|| "声道音轨数量需为 1～8 条（对应 mono 到 7.1），请移除多余声道。".to_string())?;
    validate_container(kind, codec)?;

    let mut parts: Vec<String> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    for (i, ct) in order.iter().enumerate() {
        parts.push(format!(
            "[0:{}]pan=mono|c0=c{}[c{i}]",
            ct.stream_index, ct.channel_index
        ));
        labels.push(format!("[c{i}]"));
    }
    parts.push(format!(
        "{}amerge=inputs={},aformat=channel_layouts={layout}[aout]",
        labels.join(""),
        labels.len()
    ));

    let mut args = common_prefix();
    args.push("-i".into());
    args.push(input.to_string_lossy().into_owned());
    args.extend(["-filter_complex".into(), parts.join(";")]);
    if let Some(v) = video_stream {
        args.extend(["-map".into(), format!("0:{v}"), "-c:v".into(), "copy".into()]);
        args.push("-shortest".into());
    } else {
        args.push("-vn".into());
    }
    args.extend(["-map".into(), "[aout]".into()]);
    args.extend(codec.args());
    args.extend(["-map_metadata".into(), "0".into(), "-map_chapters".into(), "0".into()]);
    if kind.faststart() {
        args.extend(["-movflags".into(), "+faststart".into()]);
    }
    args.push(output.to_string_lossy().into_owned());
    Ok(args)
}

fn validate_container(kind: OutputKind, codec: AudioCodecMode) -> Result<(), String> {
    if matches!(kind, OutputKind::VideoMp4 | OutputKind::VideoMov)
        && matches!(codec, AudioCodecMode::Flac | AudioCodecMode::PcmS16Le)
    {
        return Err("MP4/MOV 容器不支持 FLAC 或 PCM 音频编码，请改用 AAC，或选择 MKV 容器。".into());
    }
    Ok(())
}

fn parse_progress(line: &str) -> Option<f64> {
    if let Some(rest) = line.strip_prefix("out_time=") {
        let parts: Vec<&str> = rest.trim().split(':').collect();
        if parts.len() == 3 {
            let h: f64 = parts[0].parse().ok()?;
            let m: f64 = parts[1].parse().ok()?;
            let s: f64 = parts[2].parse().ok()?;
            return Some(h * 3600.0 + m * 60.0 + s);
        }
    }
    for key in ["out_time_us=", "out_time_ms="] {
        if let Some(rest) = line.strip_prefix(key) {
            if let Ok(us) = rest.trim().parse::<f64>() {
                return Some(us / 1_000_000.0);
            }
        }
    }
    None
}

/// 执行一次 FFmpeg 命令，返回进度（秒）与日志行。
pub fn run_ffmpeg<F, L>(
    ffmpeg: &Path,
    args: &[String],
    mut on_progress: F,
    mut on_log: L,
) -> Result<(), String>
where
    F: FnMut(f64),
    L: FnMut(String),
{
    let mut cmd = Command::new(ffmpeg);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_no_window(&mut cmd);

    let mut child = cmd.spawn().map_err(|e| format!("启动 FFmpeg 失败：{e}"))?;
    let stdout = child.stdout.take().expect("stdout piped");
    let stderr = child.stderr.take().expect("stderr piped");

    let (log_tx, log_rx) = mpsc::channel::<String>();
    let stderr_thread = thread::spawn(move || {
        for line in BufReader::new(stderr).lines().flatten() {
            if log_tx.send(line).is_err() {
                break;
            }
        }
    });

    for line in BufReader::new(stdout).lines().flatten() {
        while let Ok(log_line) = log_rx.try_recv() {
            on_log(log_line);
        }
        if let Some(seconds) = parse_progress(&line) {
            on_progress(seconds);
        }
    }
    while let Ok(log_line) = log_rx.try_recv() {
        on_log(log_line);
    }
    let status = child.wait().map_err(|e| format!("等待 FFmpeg 结束失败：{e}"))?;
    let _ = stderr_thread.join();
    while let Ok(log_line) = log_rx.try_recv() {
        on_log(log_line);
    }

    if status.success() {
        Ok(())
    } else {
        Err(format!("FFmpeg 执行失败（退出码 {:?}）", status.code()))
    }
}

/// 后台任务事件。
#[derive(Debug, Clone)]
pub enum JobEvent {
    Log(String),
    Progress(f64),
    Finished(Result<String, String>),
}

/// 后台任务描述。
#[derive(Debug, Clone)]
pub enum Job {
    SplitSingle {
        channel: ChannelTrack,
        output: PathBuf,
        format: SplitFormat,
    },
    SplitAll {
        channels: Vec<ChannelTrack>,
        out_dir: PathBuf,
        format: SplitFormat,
    },
    Merge {
        order: Vec<ChannelTrack>,
        video_stream: Option<usize>,
        output: PathBuf,
        kind: OutputKind,
        codec: AudioCodecMode,
    },
}

/// 清理用于文件名的非法字符。
pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "output".to_string()
    } else {
        trimmed.to_string()
    }
}

/// 生成单条声道音轨的默认文件名，如 `movie_stream1_FL.wav`。
pub fn default_split_filename(input: &Path, channel: &ChannelTrack, format: SplitFormat) -> String {
    let stem = sanitize_filename(
        &input
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "media".into()),
    );
    let tag = sanitize_filename(&channel.channel_tag);
    format!(
        "{stem}_stream{}_{tag}.{}",
        channel.stream_index + 1,
        format.extension()
    )
}

/// 生成合并后导出的默认文件名。
pub fn default_output_filename(input: &Path, suffix: &str, kind: OutputKind) -> String {
    let stem = sanitize_filename(
        &input
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "media".into()),
    );
    format!("{stem}_{suffix}.{}", kind.extension())
}

fn run_single_ffmpeg(
    ffmpeg: &Path,
    args: &[String],
    total_duration: f64,
    step_offset: f64,
    step_weight: f64,
    tx: &Sender<JobEvent>,
) -> Result<(), String> {
    let command_line = format!("ffmpeg {}", args.join(" "));
    let _ = tx.send(JobEvent::Log(command_line));
    run_ffmpeg(
        ffmpeg,
        args,
        |seconds| {
            let ratio = if total_duration > 0.0 {
                (seconds / total_duration).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let _ = tx.send(JobEvent::Progress((step_offset + ratio * step_weight).clamp(0.0, 1.0)));
        },
        |line| {
            let _ = tx.send(JobEvent::Log(line));
        },
    )
}

/// 在工作线程中执行任务并将事件发回界面。
pub fn run_job(job: Job, toolchain: Toolchain, input: PathBuf, duration: f64, tx: Sender<JobEvent>) {
    let result = match job {
        Job::SplitSingle {
            channel,
            output,
            format,
        } => {
            let args = build_split_args(&input, &channel, &output, format);
            let dur = if channel.duration_secs > 0.0 { channel.duration_secs } else { duration };
            run_single_ffmpeg(&toolchain.ffmpeg, &args, dur, 0.0, 1.0, &tx)
                .map(|()| format!("已导出声道音轨：{}", output.display()))
        }
        Job::SplitAll {
            channels,
            out_dir,
            format,
        } => {
            let total = channels.len() as f64;
            let mut outcome = Ok(());
            for (i, channel) in channels.iter().enumerate() {
                let filename = default_split_filename(&input, channel, format);
                let output = out_dir.join(&filename);
                let _ = tx.send(JobEvent::Log(format!(
                    "[{}/{}] 正在导出 {} → {}",
                    i + 1,
                    channels.len(),
                    channel.title_line(),
                    filename
                )));
                let args = build_split_args(&input, channel, &output, format);
                let dur = if channel.duration_secs > 0.0 { channel.duration_secs } else { duration };
                if let Err(e) = run_single_ffmpeg(
                    &toolchain.ffmpeg,
                    &args,
                    dur,
                    i as f64 / total,
                    1.0 / total,
                    &tx,
                ) {
                    outcome = Err(e);
                    break;
                }
            }
            outcome.map(|_| format!("全部 {} 条声道音轨已导出至：{}", channels.len(), out_dir.display()))
        }
        Job::Merge {
            order,
            video_stream,
            output,
            kind,
            codec,
        } => match build_merge_args(&input, &order, video_stream, &output, kind, codec) {
            Ok(args) => run_single_ffmpeg(&toolchain.ffmpeg, &args, duration, 0.0, 1.0, &tx)
                .map(|()| format!("声道音轨重排并封装完成：{}", output.display())),
            Err(e) => Err(e),
        },
    };
    let _ = tx.send(JobEvent::Finished(result));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tracks() -> Vec<AudioTrack> {
        vec![
            AudioTrack {
                index: 1,
                codec: "aac".into(),
                channels: 2,
                channel_layout: "stereo".into(),
                sample_rate: "48000".into(),
                bit_rate: Some(192000),
                language: Some("zho".into()),
                title: None,
                duration_secs: 10.0,
            },
            AudioTrack {
                index: 2,
                codec: "pcm_s16le".into(),
                channels: 1,
                channel_layout: "mono".into(),
                sample_rate: "44100".into(),
                bit_rate: None,
                language: None,
                title: Some("Commentary".into()),
                duration_secs: 10.0,
            },
        ]
    }

    #[test]
    fn stereo_expands_into_two_channel_tracks() {
        let tracks = sample_tracks();
        let channels = expand_channel_tracks(&tracks[0]);
        assert_eq!(channels.len(), 2);
        assert_eq!(channels[0].channel_tag, "FL");
        assert_eq!(channels[1].channel_tag, "FR");
        assert_eq!(channels[0].id, "1:0");
        assert_eq!(channels[1].id, "1:1");
        assert_eq!(expand_channel_tracks(&tracks[1]).len(), 1);
    }

    #[test]
    fn split_args_extract_single_channel() {
        let channels = expand_channel_tracks(&sample_tracks()[0]);
        let args = build_split_args(Path::new("in.mkv"), &channels[1], Path::new("out.wav"), SplitFormat::Wav16);
        let graph = args.windows(2).find(|w| w[0] == "-filter_complex").unwrap()[1].clone();
        assert_eq!(graph, "[0:1]pan=mono|c0=c1[ch]");
        assert!(args.contains(&"[ch]".to_string()));
        assert!(args.contains(&"pcm_s16le".to_string()));
        assert_eq!(args.last().unwrap(), "out.wav");
    }

    #[test]
    fn merge_args_swap_left_right() {
        let channels = expand_channel_tracks(&sample_tracks()[0]);
        let order = vec![channels[1].clone(), channels[0].clone()]; // 右 → 左，左 → 右
        let args = build_merge_args(
            Path::new("in.mkv"),
            &order,
            Some(0),
            Path::new("out.mp4"),
            OutputKind::VideoMp4,
            AudioCodecMode::Aac,
        )
        .unwrap();
        let graph = args.windows(2).find(|w| w[0] == "-filter_complex").unwrap()[1].clone();
        assert_eq!(
            graph,
            "[0:1]pan=mono|c0=c1[c0];[0:1]pan=mono|c0=c0[c1];[c0][c1]amerge=inputs=2,aformat=channel_layouts=stereo[aout]"
        );
        let map_values: Vec<String> = args
            .windows(2)
            .filter(|w| w[0] == "-map")
            .map(|w| w[1].clone())
            .collect();
        assert_eq!(map_values, vec!["0:0", "[aout]"]);
        assert!(args.contains(&"+faststart".to_string()));
    }

    #[test]
    fn merge_args_single_channel_uses_mono() {
        let channels = expand_channel_tracks(&sample_tracks()[0]);
        let args = build_merge_args(
            Path::new("in.mkv"),
            &channels[0..1],
            None,
            Path::new("out.wav"),
            OutputKind::Audio(SplitFormat::Wav16),
            AudioCodecMode::PcmS16Le,
        )
        .unwrap();
        assert!(args.join(" ").contains("aformat=channel_layouts=mono[aout]"));
    }

    #[test]
    fn merge_args_rejects_too_many_channels() {
        let channels = expand_channel_tracks(&sample_tracks()[0]);
        let order = vec![channels[0].clone(); 9];
        assert!(build_merge_args(
            Path::new("in.mkv"),
            &order,
            None,
            Path::new("out.wav"),
            OutputKind::Audio(SplitFormat::Wav16),
            AudioCodecMode::PcmS16Le,
        )
        .is_err());
    }

    #[test]
    fn container_validation_rejects_pcm_in_mp4() {
        let channels = expand_channel_tracks(&sample_tracks()[0]);
        assert!(build_merge_args(
            Path::new("in.mkv"),
            &channels,
            Some(0),
            Path::new("out.mp4"),
            OutputKind::VideoMp4,
            AudioCodecMode::PcmS16Le,
        )
        .is_err());
    }

    #[test]
    fn progress_parser_reads_ffmpeg_output() {
        assert!((parse_progress("out_time=00:01:02.500000").unwrap() - 62.5).abs() < 1e-6);
        assert!((parse_progress("out_time_us=1500000").unwrap() - 1.5).abs() < 1e-6);
        assert_eq!(parse_progress("progress=continue"), None);
    }

    #[test]
    fn parse_ffprobe_json() {
        let json = r#"{
            "streams": [
                {"index": 0, "codec_type": "video", "codec_name": "hevc", "width": 1920, "height": 1080},
                {"index": 1, "codec_type": "audio", "codec_name": "aac", "channels": 2,
                 "channel_layout": "stereo", "sample_rate": "48000", "bit_rate": "192000",
                 "tags": {"language": "zho", "title": "原声"}},
                {"index": 2, "codec_type": "audio", "codec_name": "ac3", "channels": 6,
                 "channel_layout": "5.1", "sample_rate": "48000"}
            ],
            "format": {"format_name": "matroska,webm", "duration": "125.25", "size": "12345678"}
        }"#;
        let root: serde_json::Value = serde_json::from_str(json).unwrap();
        let streams = root["streams"].as_array().unwrap();
        assert_eq!(json_f64(&root["format"], "duration"), Some(125.25));
        assert_eq!(json_str(&streams[1]["tags"].clone(), "title").as_deref(), Some("原声"));
        assert_eq!(json_u64(&streams[2], "channels"), Some(6));
    }
}
