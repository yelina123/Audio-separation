//! 数据模型与导出选项定义。
//! 核心概念：把**每一个声道**当作一条独立音轨（立体声 = 2 条音轨，5.1 = 6 条音轨）。

use std::path::PathBuf;

/// 媒体文件信息（由 ffprobe 解析得到）。
#[derive(Debug, Clone, Default)]
pub struct MediaInfo {
    pub path: PathBuf,
    pub format_name: String,
    pub duration_secs: f64,
    pub size_bytes: u64,
    pub video_streams: Vec<VideoStream>,
    /// 容器中的原始音频流（仅用于展示来源）。
    pub audio_streams: Vec<AudioTrack>,
    /// 展开后的声道音轨：每条音频流的每个声道对应一条。
    pub channel_tracks: Vec<ChannelTrack>,
}

/// 视频流信息。
#[derive(Debug, Clone)]
pub struct VideoStream {
    pub index: usize,
    pub codec: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

impl VideoStream {
    pub fn label(&self) -> String {
        let size = match (self.width, self.height) {
            (Some(w), Some(h)) => format!(" · {w}×{h}"),
            _ => String::new(),
        };
        format!("视频 #{} · {}{}", self.index + 1, self.codec, size)
    }
}

/// 容器中的一条原始音频流（可能包含多个声道）。
#[derive(Debug, Clone)]
pub struct AudioTrack {
    /// 容器内的绝对流索引，用于 `-map 0:<index>`。
    pub index: usize,
    pub codec: String,
    pub channels: u32,
    pub channel_layout: String,
    pub sample_rate: String,
    pub bit_rate: Option<u64>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub duration_secs: f64,
}

impl AudioTrack {
    pub fn title_line(&self) -> String {
        let mut parts = vec![format!("音频流 #{}", self.index + 1)];
        if let Some(t) = &self.title {
            if !t.trim().is_empty() {
                parts.push(t.clone());
            }
        }
        parts.join(" · ")
    }

    pub fn detail_line(&self) -> String {
        let mut parts = vec![
            self.codec.clone(),
            format!("{} ch ({})", self.channels, self.layout_short()),
        ];
        if !self.sample_rate.is_empty() {
            parts.push(format!("{} Hz", self.sample_rate));
        }
        if let Some(br) = self.bit_rate {
            if br > 0 {
                parts.push(format!("{} kbps", br / 1000));
            }
        }
        if let Some(lang) = &self.language {
            if !lang.trim().is_empty() && lang != "und" {
                parts.push(lang.clone());
            }
        }
        parts.join(" · ")
    }

    pub fn layout_short(&self) -> String {
        if self.channel_layout.is_empty() {
            match self.channels {
                1 => "mono".into(),
                2 => "stereo".into(),
                6 => "5.1".into(),
                _ => format!("{}ch", self.channels),
            }
        } else {
            self.channel_layout.clone()
        }
    }

    /// 各声道的短标签，顺序与 FFmpeg 内部声道索引一致：`FL`、`FR`、`FC`、`LFE` ...
    pub fn channel_tags(&self) -> Vec<String> {
        let known: &[&str] = match self.layout_key().as_str() {
            "mono" => &["C"],
            "stereo" => &["FL", "FR"],
            "2.1" => &["FL", "FR", "LFE"],
            "3.0" => &["FL", "FR", "FC"],
            "4.0" | "quad" => &["FL", "FR", "BL", "BR"],
            "5.0" => &["FL", "FR", "FC", "BL", "BR"],
            "5.1" => &["FL", "FR", "FC", "LFE", "BL", "BR"],
            "6.1" => &["FL", "FR", "FC", "LFE", "BL", "BR", "BC"],
            "7.1" => &["FL", "FR", "FC", "LFE", "BL", "BR", "SL", "SR"],
            _ => &[],
        };
        (0..self.channels.max(1))
            .map(|c| {
                known
                    .get(c as usize)
                    .map(|s| (*s).to_string())
                    .unwrap_or_else(|| format!("c{c}"))
            })
            .collect()
    }

    fn layout_key(&self) -> String {
        let l = self.channel_layout.to_ascii_lowercase();
        if l.is_empty() {
            match self.channels {
                1 => "mono".into(),
                2 => "stereo".into(),
                6 => "5.1".into(),
                _ => String::new(),
            }
        } else {
            l
        }
    }
}

/// 「声道即音轨」：单个声道被当作一条可独立导出、可重排的音轨。
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelTrack {
    /// 稳定标识：`"<绝对流索引>:<声道索引>"`。
    pub id: String,
    pub stream_index: usize,
    pub channel_index: u32,
    pub channel_tag: String,
    pub channel_display: String,
    pub source_title: String,
    pub source_detail: String,
    pub sample_rate: String,
    pub duration_secs: f64,
}

impl ChannelTrack {
    pub fn from_audio_track(track: &AudioTrack, channel_index: u32, channel_tag: &str) -> Self {
        Self {
            id: format!("{}:{}", track.index, channel_index),
            stream_index: track.index,
            channel_index,
            channel_tag: channel_tag.to_string(),
            channel_display: channel_display_name(channel_tag),
            source_title: track.title_line(),
            source_detail: track.detail_line(),
            sample_rate: track.sample_rate.clone(),
            duration_secs: track.duration_secs,
        }
    }

    /// 界面主标题，如「音频流 #1 · 左声道 (FL)」。
    pub fn title_line(&self) -> String {
        format!("{} · {}", self.source_title, self.channel_display)
    }

    /// 界面副标题，如「AAC · 2 ch (stereo) · 48000 Hz」。
    pub fn detail_line(&self) -> String {
        self.source_detail.clone()
    }
}

/// 将声道标签转为易读的中文名称。
pub fn channel_display_name(tag: &str) -> String {
    match tag {
        "FL" => "左声道 (FL)".into(),
        "FR" => "右声道 (FR)".into(),
        "FC" => "中置 (FC)".into(),
        "C" => "单声道 (C)".into(),
        "LFE" => "重低音 (LFE)".into(),
        "BL" => "后左 (BL)".into(),
        "BR" => "后右 (BR)".into(),
        "BC" => "后中 (BC)".into(),
        "SL" => "侧左 (SL)".into(),
        "SR" => "侧右 (SR)".into(),
        "FLC" => "前左中 (FLC)".into(),
        "FRC" => "前右中 (FRC)".into(),
        _ => format!("声道 {}", tag),
    }
}

/// 根据重排后的声道音轨数量，返回对应的 FFmpeg 声道布局与中文名称。
pub fn layout_for_channel_count(count: usize) -> Option<(&'static str, &'static str)> {
    match count {
        1 => Some(("mono", "单声道 (1 ch)")),
        2 => Some(("stereo", "立体声 (2 ch，第 1 条 = 左声道 L，第 2 条 = 右声道 R)")),
        3 => Some(("3.0", "3.0 (3 ch)")),
        4 => Some(("quad", "4.0 (4 ch)")),
        5 => Some(("5.0", "5.0 (5 ch)")),
        6 => Some(("5.1", "5.1 环绕声 (6 ch)")),
        7 => Some(("6.1", "6.1 (7 ch)")),
        8 => Some(("7.1", "7.1 (8 ch)")),
        _ => None,
    }
}

/// 拆分导出单声道音轨时使用的音频格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitFormat {
    Wav16,
    Wav24,
    Mp3,
    M4a,
    Flac,
    Ogg,
    Opus,
}

impl SplitFormat {
    pub const ALL: &'static [Self] = &[
        Self::Wav16,
        Self::Wav24,
        Self::Mp3,
        Self::M4a,
        Self::Flac,
        Self::Ogg,
        Self::Opus,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Wav16 => "WAV (PCM 16-bit，无损)",
            Self::Wav24 => "WAV (PCM 24-bit，无损)",
            Self::Mp3 => "MP3 (192 kbps)",
            Self::M4a => "M4A / AAC (192 kbps)",
            Self::Flac => "FLAC (无损压缩)",
            Self::Ogg => "OGG / Vorbis (192 kbps)",
            Self::Opus => "Opus (128 kbps)",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Wav16 | Self::Wav24 => "wav",
            Self::Mp3 => "mp3",
            Self::M4a => "m4a",
            Self::Flac => "flac",
            Self::Ogg => "ogg",
            Self::Opus => "opus",
        }
    }

    pub fn codec_args(self) -> Vec<String> {
        match self {
            Self::Wav16 => vec!["-c:a".into(), "pcm_s16le".into()],
            Self::Wav24 => vec!["-c:a".into(), "pcm_s24le".into()],
            Self::Mp3 => vec![
                "-c:a".into(), "libmp3lame".into(), "-b:a".into(), "192k".into(),
            ],
            Self::M4a => vec!["-c:a".into(), "aac".into(), "-b:a".into(), "192k".into()],
            Self::Flac => vec!["-c:a".into(), "flac".into()],
            Self::Ogg => vec![
                "-c:a".into(), "libvorbis".into(), "-b:a".into(), "192k".into(),
            ],
            Self::Opus => vec!["-c:a".into(), "libopus".into(), "-b:a".into(), "128k".into()],
        }
    }
}

/// 重排 / 合并后的导出目标容器。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputKind {
    VideoMp4,
    VideoMkv,
    VideoMov,
    Audio(SplitFormat),
}

impl OutputKind {
    pub const VIDEO: &'static [Self] = &[Self::VideoMp4, Self::VideoMkv, Self::VideoMov];
    pub const AUDIO_ONLY: &'static [Self] = &[
        Self::Audio(SplitFormat::M4a),
        Self::Audio(SplitFormat::Wav16),
        Self::Audio(SplitFormat::Mp3),
        Self::Audio(SplitFormat::Flac),
        Self::Audio(SplitFormat::Ogg),
        Self::Audio(SplitFormat::Opus),
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::VideoMp4 => "视频 MP4（保留原视频画面）",
            Self::VideoMkv => "视频 MKV（保留原视频画面）",
            Self::VideoMov => "视频 MOV（保留原视频画面）",
            Self::Audio(f) => match f {
                SplitFormat::Wav16 | SplitFormat::Wav24 => "仅音频 WAV",
                SplitFormat::Mp3 => "仅音频 MP3",
                SplitFormat::M4a => "仅音频 M4A (AAC)",
                SplitFormat::Flac => "仅音频 FLAC",
                SplitFormat::Ogg => "仅音频 OGG",
                SplitFormat::Opus => "仅音频 Opus",
            },
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::VideoMp4 => "mp4",
            Self::VideoMkv => "mkv",
            Self::VideoMov => "mov",
            Self::Audio(f) => f.extension(),
        }
    }

    pub fn is_video(self) -> bool {
        matches!(self, Self::VideoMp4 | Self::VideoMkv | Self::VideoMov)
    }

    pub fn faststart(self) -> bool {
        matches!(self, Self::VideoMp4 | Self::VideoMov)
    }
}

/// 合并声道并封装时使用的音频编码（经过滤镜处理，需重编码，不能 stream copy）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodecMode {
    Aac,
    Mp3,
    Flac,
    PcmS16Le,
    Vorbis,
    Opus,
}

impl AudioCodecMode {
    pub const ALL: &'static [Self] = &[
        Self::Aac,
        Self::Mp3,
        Self::Flac,
        Self::PcmS16Le,
        Self::Vorbis,
        Self::Opus,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Aac => "AAC 192 kbps",
            Self::Mp3 => "MP3 192 kbps",
            Self::Flac => "FLAC 无损",
            Self::PcmS16Le => "WAV / PCM 16-bit",
            Self::Vorbis => "Vorbis 192 kbps",
            Self::Opus => "Opus 128 kbps",
        }
    }

    pub fn args(self) -> Vec<String> {
        match self {
            Self::Aac => vec!["-c:a".into(), "aac".into(), "-b:a".into(), "192k".into()],
            Self::Mp3 => vec![
                "-c:a".into(), "libmp3lame".into(), "-b:a".into(), "192k".into(),
            ],
            Self::Flac => vec!["-c:a".into(), "flac".into()],
            Self::PcmS16Le => vec!["-c:a".into(), "pcm_s16le".into()],
            Self::Vorbis => vec![
                "-c:a".into(), "libvorbis".into(), "-b:a".into(), "192k".into(),
            ],
            Self::Opus => vec!["-c:a".into(), "libopus".into(), "-b:a".into(), "128k".into()],
        }
    }

    pub fn from_split_format(format: SplitFormat) -> Self {
        match format {
            SplitFormat::Wav16 | SplitFormat::Wav24 => Self::PcmS16Le,
            SplitFormat::Mp3 => Self::Mp3,
            SplitFormat::M4a => Self::Aac,
            SplitFormat::Flac => Self::Flac,
            SplitFormat::Ogg => Self::Vorbis,
            SplitFormat::Opus => Self::Opus,
        }
    }
}
