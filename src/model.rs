//! 数据模型与导出选项定义。

use std::path::PathBuf;

/// 媒体文件信息（由 ffprobe 解析得到）。
#[derive(Debug, Clone, Default)]
pub struct MediaInfo {
    pub path: PathBuf,
    pub format_name: String,
    pub duration_secs: f64,
    pub size_bytes: u64,
    pub video_streams: Vec<VideoStream>,
    pub audio_tracks: Vec<AudioTrack>,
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

/// 单条音轨信息。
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
    /// 界面中显示的音轨简要描述。
    pub fn title_line(&self) -> String {
        let mut parts = vec![format!("音轨 #{}", self.index + 1)];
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

    /// 列出该音轨各通道的显示名称，如 `1: FL`、`2: FR`。
    pub fn channel_labels(&self) -> Vec<String> {
        let known: &[&str] = match self.layout_key().as_str() {
            "mono" => &["C"],
            "stereo" => &["FL", "FR"],
            "2.1" => &["FL", "FR", "LFE"],
            "3.0" => &["FL", "FR", "FC"],
            "4.0" => &["FL", "FR", "BL", "BR"],
            "5.0" => &["FL", "FR", "FC", "BL", "BR"],
            "5.1" => &["FL", "FR", "FC", "LFE", "BL", "BR"],
            "6.1" => &["FL", "FR", "FC", "LFE", "BL", "BR", "BC"],
            "7.1" => &["FL", "FR", "FC", "LFE", "BL", "BR", "SL", "SR"],
            _ => &[],
        };
        (0..self.channels.max(1))
            .map(|c| {
                let tag = known.get(c as usize).copied().unwrap_or("");
                if tag.is_empty() {
                    format!("通道 {} (c{})", c + 1, c)
                } else {
                    format!("通道 {} ({})", c + 1, tag)
                }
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

/// 拆分导出时使用的音频格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitFormat {
    Wav16,
    Wav24,
    Mp3,
    M4a,
    Flac,
    Ogg,
    Opus,
    Copy,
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
        Self::Copy,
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
            Self::Copy => "原样复制 (不重编码)",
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
            Self::Copy => "bin",
        }
    }

    /// 根据源音轨编码推断「原样复制」时的扩展名。
    pub fn extension_for_track(self, track: &AudioTrack) -> &'static str {
        if self != Self::Copy {
            return self.extension();
        }
        match track.codec.to_ascii_lowercase().as_str() {
            "aac" => "m4a",
            "mp3" => "mp3",
            "flac" => "flac",
            "opus" => "opus",
            "vorbis" => "ogg",
            "pcm_s16le" | "pcm_s24le" | "pcm_s32le" | "pcm_f32le" | "pcm_u8" | "alac" => "wav",
            "ac3" => "ac3",
            "eac3" => "eac3",
            "dts" => "dts",
            "truehd" => "thd",
            _ => "bin",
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
            Self::Copy => vec!["-c:a".into(), "copy".into()],
        }
    }
}

/// 重排 / 声道编排后的导出目标容器。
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
                SplitFormat::Copy => "仅音频（原样复制）",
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

/// 封装时使用的音频编码策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodecMode {
    Copy,
    Aac,
    Mp3,
    Flac,
    PcmS16Le,
    Vorbis,
    Opus,
}

impl AudioCodecMode {
    pub const ALL: &'static [Self] = &[
        Self::Copy,
        Self::Aac,
        Self::Mp3,
        Self::Flac,
        Self::PcmS16Le,
        Self::Vorbis,
        Self::Opus,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Copy => "原样复制 (copy)",
            Self::Aac => "AAC 192 kbps",
            Self::Mp3 => "MP3 192 kbps",
            Self::Flac => "FLAC 无损",
            Self::PcmS16Le => "WAV / PCM 16-bit",
            Self::Vorbis => "Vorbis 192 kbps",
            Self::Opus => "Opus 128 kbps",
        }
    }

    #[allow(dead_code)]
    pub fn codec_name(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::Aac => "aac",
            Self::Mp3 => "libmp3lame",
            Self::Flac => "flac",
            Self::PcmS16Le => "pcm_s16le",
            Self::Vorbis => "libvorbis",
            Self::Opus => "libopus",
        }
    }

    pub fn args(self) -> Vec<String> {
        match self {
            Self::Copy => vec!["-c:a".into(), "copy".into()],
            Self::Aac => vec![
                "-c:a".into(), "aac".into(), "-b:a".into(), "192k".into(),
            ],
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

    /// 仅音频导出格式对应的编码。
    pub fn from_split_format(format: SplitFormat) -> Self {
        match format {
            SplitFormat::Wav16 | SplitFormat::Wav24 => Self::PcmS16Le,
            SplitFormat::Mp3 => Self::Mp3,
            SplitFormat::M4a => Self::Aac,
            SplitFormat::Flac => Self::Flac,
            SplitFormat::Ogg => Self::Vorbis,
            SplitFormat::Opus => Self::Opus,
            SplitFormat::Copy => Self::Aac,
        }
    }
}

/// 声道编排的目标布局。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetLayout {
    Mono,
    Stereo,
    Surround51,
}

impl TargetLayout {
    pub const ALL: &'static [Self] = &[Self::Stereo, Self::Mono, Self::Surround51];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mono => "单声道 (1 ch)",
            Self::Stereo => "立体声 (2 ch)",
            Self::Surround51 => "5.1 环绕声 (6 ch)",
        }
    }

    pub fn ffmpeg_layout(self) -> &'static str {
        match self {
            Self::Mono => "mono",
            Self::Stereo => "stereo",
            Self::Surround51 => "5.1",
        }
    }

    pub fn channel_names(self) -> &'static [&'static str] {
        match self {
            Self::Mono => &["C"],
            Self::Stereo => &["L (左声道)", "R (右声道)"],
            Self::Surround51 => &["FL (前左)", "FR (前右)", "FC (中置)", "LFE (重低音)", "BL (后左)", "BR (后右)"],
        }
    }

    pub fn channel_count(self) -> usize {
        self.channel_names().len()
    }
}

/// 声道映射模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemapMode {
    /// 为每个输出通道指定来源音轨与来源通道。
    ChannelMap,
    /// 将选中的多条音轨混合为一路。
    MixAll,
}

/// 单个输出通道的来源。
#[derive(Debug, Clone)]
pub struct ChannelSlot {
    pub name: &'static str,
    /// 源音轨的绝对流索引。
    pub track_index: usize,
    /// 该音轨内的 0-based 通道索引。
    pub channel_index: u32,
}

/// 声道编排配置。
#[derive(Debug, Clone)]
pub struct RemapConfig {
    pub mode: RemapMode,
    pub layout: TargetLayout,
    pub slots: Vec<ChannelSlot>,
    /// MixAll 模式下参与混音的音轨索引。
    pub mix_tracks: Vec<usize>,
}

impl RemapConfig {
    pub fn new(layout: TargetLayout, tracks: &[AudioTrack]) -> Self {
        let slots = layout
            .channel_names()
            .iter()
            .enumerate()
            .map(|(i, &name)| {
                let track = tracks.first();
                // 立体声布局且只有一条音轨时，默认左/右取自该轨的第 0/1 通道。
                let channel_index = if layout == TargetLayout::Stereo && i == 1 {
                    track.map(|t| if t.channels > 1 { 1 } else { 0 }).unwrap_or(0)
                } else {
                    0
                };
                ChannelSlot {
                    name,
                    track_index: track.map(|t| t.index).unwrap_or(0),
                    channel_index,
                }
            })
            .collect();
        Self {
            mode: RemapMode::ChannelMap,
            layout,
            slots,
            mix_tracks: tracks.iter().map(|t| t.index).collect(),
        }
    }

    /// 重建槽位以匹配新的目标布局。
    pub fn set_layout(&mut self, layout: TargetLayout, tracks: &[AudioTrack]) {
        if self.layout == layout {
            return;
        }
        self.layout = layout;
        let fallback = Self::new(layout, tracks);
        self.slots = fallback.slots;
    }
}
