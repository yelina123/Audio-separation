//! 图形界面：把每个声道当作一条独立音轨，支持单独导出、重排与合并封装。

use eframe::egui;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use crate::ffmpeg::{
    self, default_output_filename, default_split_filename, sanitize_filename, Job, JobEvent,
    Toolchain,
};
use crate::model::{layout_for_channel_count, AudioCodecMode, ChannelTrack, MediaInfo, OutputKind, SplitFormat};

const MEDIA_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "mov", "avi", "webm", "flv", "wmv", "m4v", "ts", "mts", "m2ts", "mpg", "mpeg",
    "vob", "ogv", "3gp", "3g2", "rmvb", "asf", "f4v",
    "mp3", "wav", "flac", "m4a", "aac", "ogg", "opus", "wma", "aiff", "aif", "ac3", "dts", "amr",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Split,
    Merge,
}

pub struct AudioSeparationApp {
    toolchain: Result<Toolchain, String>,
    media: Option<MediaInfo>,
    load_error: Option<String>,
    tab: Tab,

    // 拆分与单独导出（每条声道音轨勾选）
    split_format: SplitFormat,
    selected_channels: Vec<String>,

    // 重排并合并声道音轨
    channel_order: Vec<ChannelTrack>,
    include_video: bool,
    video_stream: Option<usize>,

    // 通用导出设置
    output_dir: PathBuf,
    output_kind: OutputKind,
    codec_mode: AudioCodecMode,
    custom_output_name: String,

    // 后台任务与日志
    running: bool,
    progress: f64,
    logs: VecDeque<String>,
    status: Option<(bool, String)>,
    tx: Sender<JobEvent>,
    rx: Receiver<JobEvent>,
}

impl AudioSeparationApp {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let toolchain = ffmpeg::detect_toolchain();
        let missing_guide = toolchain.as_ref().err().cloned();
        let mut app = Self {
            toolchain,
            media: None,
            load_error: None,
            tab: Tab::Split,
            split_format: SplitFormat::Wav16,
            selected_channels: Vec::new(),
            channel_order: Vec::new(),
            include_video: true,
            video_stream: None,
            output_dir: default_output_dir(),
            output_kind: OutputKind::VideoMp4,
            codec_mode: AudioCodecMode::Aac,
            custom_output_name: String::new(),
            running: false,
            progress: 0.0,
            logs: VecDeque::new(),
            status: None,
            tx,
            rx,
        };
        app.push_log("音轨分离与声道编排工具已启动。每个声道会被当作一条独立音轨。");
        if let Some(msg) = missing_guide {
            app.push_log("未检测到 FFmpeg，请先安装并加入 PATH。");
            app.push_log(&msg);
        }
        app
    }

    fn push_log(&mut self, line: &str) {
        for part in line.lines() {
            let trimmed = part.trim_end();
            if !trimmed.is_empty() {
                self.logs.push_back(trimmed.to_string());
            }
        }
        while self.logs.len() > 240 {
            self.logs.pop_front();
        }
    }

    fn refresh_toolchain(&mut self) {
        self.toolchain = ffmpeg::detect_toolchain();
        match &self.toolchain {
            Ok(tc) => {
                let version = tc.version.clone();
                self.status = Some((true, format!("已检测到 FFmpeg：{version}")));
                self.push_log(&format!("FFmpeg 检测成功：{version}"));
            }
            Err(e) => {
                let msg = e.clone();
                self.status = Some((false, "仍未在 PATH 中检测到 FFmpeg。".into()));
                self.push_log(&msg);
            }
        }
    }

    fn pick_input_file(&mut self) {
        let dialog = rfd::FileDialog::new()
            .add_filter("常见视频与音频", MEDIA_EXTENSIONS)
            .add_filter("所有文件", &["*"]);
        if let Some(path) = dialog.pick_file() {
            self.load_file(path);
        }
    }

    fn pick_output_dir(&mut self) {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            self.output_dir = dir;
        }
    }

    fn load_file(&mut self, raw_path: PathBuf) {
        let path = normalize_path(&raw_path);
        let Ok(tc) = self.toolchain.clone() else {
            self.load_error = Some("请先在 PATH 中安装 FFmpeg 后再打开媒体文件。".into());
            return;
        };
        match ffmpeg::probe_media(&tc.ffprobe, &path) {
            Ok(info) => {
                if info.channel_tracks.is_empty() {
                    self.load_error = Some("未在该文件中检测到声道，请检查文件是否包含音轨。".into());
                    return;
                }
                self.load_error = None;
                self.selected_channels = info.channel_tracks.iter().map(|c| c.id.clone()).collect();
                self.channel_order = info.channel_tracks.clone();
                self.video_stream = info.video_streams.first().map(|v| v.index);
                self.include_video = self.video_stream.is_some();
                self.output_dir = path.parent().unwrap_or(&self.output_dir).to_path_buf();
                self.custom_output_name.clear();
                if self.video_stream.is_some() {
                    self.output_kind = OutputKind::VideoMp4;
                    self.codec_mode = AudioCodecMode::Aac;
                } else {
                    self.output_kind = OutputKind::Audio(SplitFormat::Wav16);
                    self.codec_mode = AudioCodecMode::PcmS16Le;
                }
                self.status = Some((
                    true,
                    format!(
                        "已加载：{}（{} 条原始音频流，展开为 {} 条声道音轨）",
                        path.display(),
                        info.audio_streams.len(),
                        info.channel_tracks.len()
                    ),
                ));
                self.push_log(&format!(
                    "已加载文件：{} | 时长 {:.2}s | 视频流 {} 条 | 音频流 {} 条 | 声道音轨 {} 条",
                    path.display(),
                    info.duration_secs,
                    info.video_streams.len(),
                    info.audio_streams.len(),
                    info.channel_tracks.len()
                ));
                for (i, c) in info.channel_tracks.iter().enumerate() {
                    self.push_log(&format!("  声道音轨 #{}: {} | {}", i + 1, c.title_line(), c.detail_line()));
                }
                self.media = Some(info);
            }
            Err(e) => {
                self.load_error = Some(e.clone());
                self.push_log(&format!("解析失败：{e}"));
            }
        }
    }

    fn effective_codec(&self) -> AudioCodecMode {
        match self.output_kind {
            OutputKind::Audio(f) => AudioCodecMode::from_split_format(f),
            _ => self.codec_mode,
        }
    }

    fn video_stream_for_output(&self) -> Option<usize> {
        if self.output_kind.is_video() && self.include_video {
            self.video_stream
        } else {
            None
        }
    }

    fn output_path(&self, suffix: &str) -> PathBuf {
        let Some(media) = &self.media else {
            return self.output_dir.join("output.wav");
        };
        let name = if self.custom_output_name.trim().is_empty() {
            default_output_filename(&media.path, suffix, self.output_kind)
        } else {
            let mut name = sanitize_filename(&self.custom_output_name);
            let ext = self.output_kind.extension();
            if !name.to_ascii_lowercase().ends_with(&format!(".{ext}")) {
                name.push('.');
                name.push_str(ext);
            }
            name
        };
        self.output_dir.join(name)
    }

    fn start_job(&mut self, job: Job) {
        if self.running {
            return;
        }
        let Ok(tc) = self.toolchain.clone() else {
            self.status = Some((false, "未检测到 FFmpeg，无法执行导出。".into()));
            return;
        };
        let Some(media) = &self.media else { return };
        let input = media.path.clone();
        let duration = media.duration_secs;
        self.running = true;
        self.progress = 0.0;
        self.status = None;
        self.push_log("--- 开始执行任务 ---");
        let tx = self.tx.clone();
        thread::spawn(move || {
            ffmpeg::run_job(job, tc, input, duration, tx);
        });
    }

    fn poll_events(&mut self, ctx: &egui::Context) {
        let mut changed = false;
        while let Ok(event) = self.rx.try_recv() {
            changed = true;
            match event {
                JobEvent::Log(line) => self.push_log(&line),
                JobEvent::Progress(p) => self.progress = p.clamp(0.0, 1.0),
                JobEvent::Finished(Ok(msg)) => {
                    self.running = false;
                    self.progress = 1.0;
                    self.status = Some((true, msg.clone()));
                    self.push_log(&msg);
                    self.push_log("--- 任务完成 ---");
                }
                JobEvent::Finished(Err(msg)) => {
                    self.running = false;
                    self.status = Some((false, msg.clone()));
                    self.push_log(&format!("错误：{msg}"));
                    self.push_log("--- 任务失败 ---");
                }
            }
        }
        if self.running || changed {
            ctx.request_repaint();
        }
    }

    fn draw_ffmpeg_banner(&mut self, ui: &mut egui::Ui) {
        let status = match &self.toolchain {
            Ok(tc) => Ok(tc.version.clone()),
            Err(e) => Err(e.clone()),
        };
        match status {
            Ok(version) => {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("FFmpeg 已就绪")
                            .strong()
                            .color(ui.visuals().selection.stroke.color),
                    );
                    dim_label(ui, version);
                    if ui.small_button("重新检测").clicked() {
                        self.refresh_toolchain();
                    }
                });
            }
            Err(guide) => {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(
                        egui::RichText::new("未检测到 FFmpeg，无法处理媒体文件")
                            .strong()
                            .color(ui.visuals().error_fg_color),
                    );
                    dim_label(ui, guide);
                    ui.horizontal(|ui| {
                        if ui.button("打开 FFmpeg 下载页").clicked() {
                            let _ = open::that("https://www.gyan.dev/ffmpeg/builds/");
                        }
                        if ui.button("复制 winget 安装命令").clicked() {
                            ui.ctx().copy_text("winget install --id Gyan.FFmpeg -E".to_string());
                        }
                        if ui.button("重新检测").clicked() {
                            self.refresh_toolchain();
                        }
                    });
                });
            }
        }
    }

    fn draw_file_card(&mut self, ui: &mut egui::Ui) {
        ui.heading("1. 选择媒体文件");
        ui.horizontal_wrapped(|ui| {
            if ui.button("选择视频 / 音频").clicked() {
                self.pick_input_file();
            }
            let has_media = self.media.is_some();
            if has_media && ui.button("重新解析").clicked() {
                let path = self.media.as_ref().unwrap().path.clone();
                self.load_file(path);
            }
            if has_media && ui.button("打开所在文件夹").clicked() {
                if let Some(dir) = self.media.as_ref().and_then(|m| m.path.parent()) {
                    let _ = open::that(dir);
                }
            }
            dim_label(ui, "（也可直接把文件拖入窗口）".to_string());
        });
        if let Some(err) = &self.load_error {
            ui.colored_label(ui.visuals().error_fg_color, err);
        }
        if let Some(info) = &self.media {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("文件：{}", info.path.display()));
                dim_label(ui, format!("| 时长：{:.2} 秒", info.duration_secs));
                dim_label(ui, format!("| 大小：{:.2} MB", info.size_bytes as f64 / 1024.0 / 1024.0));
                dim_label(ui, format!("| 格式：{}", info.format_name));
                dim_label(ui, format!("| 视频流：{} 条", info.video_streams.len()));
                dim_label(ui, format!("| 原始音频流：{} 条", info.audio_streams.len()));
                strong_label(ui, format!("| 声道音轨：{} 条", info.channel_tracks.len()));
                if let Some(v) = info.video_streams.first() {
                    dim_label(ui, format!("| {}", v.label()));
                }
            });
        }
    }

    fn draw_tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Split, "① 拆分声道音轨 / 单独导出");
            ui.selectable_value(&mut self.tab, Tab::Merge, "② 重排声道音轨 / 合并封装");
        });
        ui.separator();
        let Some(media) = self.media.clone() else {
            dim_label(ui, "请先选择一个包含音轨的视频或音频文件。");
            return;
        };
        match self.tab {
            Tab::Split => self.draw_split_tab(ui, &media),
            Tab::Merge => self.draw_merge_tab(ui, &media),
        }
    }

    fn draw_split_tab(&mut self, ui: &mut egui::Ui, media: &MediaInfo) {
        ui.horizontal(|ui| {
            let fmt_label = self.split_format.label();
            egui::ComboBox::from_label("导出格式")
                .selected_text(fmt_label)
                .show_ui(ui, |ui| {
                    for &fmt in SplitFormat::ALL {
                        ui.selectable_value(&mut self.split_format, fmt, fmt.label());
                    }
                });
            ui.separator();
            if ui.add_enabled(!self.running, egui::Button::new("全部单独导出")).clicked() {
                let channels: Vec<ChannelTrack> = media
                    .channel_tracks
                    .iter()
                    .filter(|c| self.selected_channels.contains(&c.id))
                    .cloned()
                    .collect();
                if channels.is_empty() {
                    self.status = Some((false, "请至少勾选一条声道音轨。".into()));
                } else {
                    self.start_job(Job::SplitAll {
                        channels,
                        out_dir: self.output_dir.clone(),
                        format: self.split_format,
                    });
                }
            }
        });
        dim_label(ui, "每个声道即一条独立音轨：立体声会拆出 2 个单声道文件（FL、FR），5.1 拆出 6 个。");

        egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
            for (pos, channel) in media.channel_tracks.iter().enumerate() {
                let mut selected = self.selected_channels.contains(&channel.id);
                let mut custom_path: Option<PathBuf> = None;
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut selected, "").changed() {
                        if selected {
                            self.selected_channels.push(channel.id.clone());
                        } else {
                            self.selected_channels.retain(|id| id != &channel.id);
                        }
                    }
                    strong_label(ui, format!("音轨 #{}", pos + 1));
                    strong_label(ui, channel.title_line());
                    dim_label(ui, channel.detail_line());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(!self.running, egui::Button::new("另存为...")).clicked() {
                            let filename = default_split_filename(&media.path, channel, self.split_format);
                            let ext = self.split_format.extension();
                            custom_path = rfd::FileDialog::new()
                                .set_directory(&self.output_dir)
                                .set_file_name(&filename)
                                .add_filter("音频", &[ext])
                                .save_file();
                        }
                        if ui.add_enabled(!self.running, egui::Button::new("单独导出")).clicked() {
                            let output = self.output_dir.join(default_split_filename(&media.path, channel, self.split_format));
                            self.start_job(Job::SplitSingle {
                                channel: channel.clone(),
                                output,
                                format: self.split_format,
                            });
                        }
                    });
                });
                if let Some(path) = custom_path {
                    self.start_job(Job::SplitSingle {
                        channel: channel.clone(),
                        output: path,
                        format: self.split_format,
                    });
                }
            }
        });
    }

    fn draw_merge_tab(&mut self, ui: &mut egui::Ui, media: &MediaInfo) {
        dim_label(ui, "列表顺序即输出声道顺序：第 1 条 = 左声道 L，第 2 条 = 右声道 R；用 ↑/↓ 调整即可交换左右。");
        let layout_info = layout_for_channel_count(self.channel_order.len());
        match layout_info {
            Some((_, desc)) => {
                ui.label(egui::RichText::new(format!("合并后布局：{}", desc)).strong());
            }
            None => {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    "当前声道音轨数量需为 1～8 条（对应 mono 到 7.1），请移除多余声道。",
                );
            }
        }

        if media.video_streams.is_empty() {
            dim_label(ui, "当前文件不含视频流，导出视频选项不可用。");
        } else if self.output_kind.is_video() {
            ui.checkbox(&mut self.include_video, "保留原始视频画面（视频流原样复制）");
        }

        ui.horizontal_wrapped(|ui| {
            dim_label(ui, "快捷操作：".to_string());
            if ui.small_button("反转顺序（交换左右）").clicked() {
                self.channel_order.reverse();
                self.status = Some((true, "已反转声道音轨顺序。".into()));
            }
            if ui.small_button("恢复原始顺序").clicked() {
                self.channel_order = media.channel_tracks.clone();
            }
            if ui.small_button("仅保留第 1 条（单声道）").clicked() {
                if let Some(first) = self.channel_order.first().cloned() {
                    self.channel_order = vec![first];
                }
            }
            if ui.small_button("恢复全部声道").clicked() {
                self.channel_order = media.channel_tracks.clone();
            }
            ui.separator();
            if ui.add_enabled(!self.running, egui::Button::new("按此顺序合并并导出")).clicked() {
                if self.channel_order.is_empty() {
                    self.status = Some((false, "至少需要保留一条声道音轨。".into()));
                } else {
                    let output = self.output_path("channels-reordered");
                    self.start_job(Job::Merge {
                        order: self.channel_order.clone(),
                        video_stream: self.video_stream_for_output(),
                        output,
                        kind: self.output_kind,
                        codec: self.effective_codec(),
                    });
                }
            }
        });

        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            let position_names: &[&str] = match self.channel_order.len() {
                1 => &["C (单声道)"],
                2 => &["L (左声道)", "R (右声道)"],
                6 => &["FL (前左)", "FR (前右)", "FC (中置)", "LFE (重低音)", "BL (后左)", "BR (后右)"],
                _ => &[],
            };
            for pos in 0..self.channel_order.len() {
                let channel = self.channel_order[pos].clone();
                let mut keep = true;
                let mut move_up = false;
                let mut move_down = false;
                ui.horizontal(|ui| {
                    let position_label = position_names
                        .get(pos)
                        .copied()
                        .unwrap_or("");
                    if position_label.is_empty() {
                        strong_label(ui, format!("输出声道 #{}", pos + 1));
                    } else {
                        strong_label(ui, format!("输出声道 #{} = {}", pos + 1, position_label));
                    }
                    if ui.add_enabled(!self.running && pos > 0, egui::Button::new("↑")).clicked() {
                        move_up = true;
                    }
                    if ui.add_enabled(!self.running && pos + 1 < self.channel_order.len(), egui::Button::new("↓")).clicked() {
                        move_down = true;
                    }
                    strong_label(ui, channel.title_line());
                    dim_label(ui, channel.channel_display.clone());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(!self.running, egui::Button::new("移除")).clicked() {
                            keep = false;
                        }
                    });
                });
                if !keep {
                    self.channel_order.remove(pos);
                    break;
                }
                if move_up {
                    self.channel_order.swap(pos, pos - 1);
                    break;
                }
                if move_down {
                    self.channel_order.swap(pos, pos + 1);
                    break;
                }
            }
            if self.channel_order.is_empty() {
                dim_label(ui, "已移除所有声道音轨，请点击「恢复全部声道」。");
            }
        });
    }

    fn draw_export_settings(&mut self, ui: &mut egui::Ui) {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.heading("2. 导出设置");
            let has_video = self.media.as_ref().map(|m| !m.video_streams.is_empty()).unwrap_or(false);
            ui.horizontal_wrapped(|ui| {
                ui.label("输出目录：");
                ui.add(egui::Label::new(self.output_dir.to_string_lossy().to_string()).truncate());
                if ui.small_button("浏览...").clicked() {
                    self.pick_output_dir();
                }
                if ui.small_button("打开目录").clicked() {
                    let _ = open::that(&self.output_dir);
                }
            });
            let selected_kind = self.output_kind.label();
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_label("输出为")
                    .selected_text(selected_kind)
                    .show_ui(ui, |ui| {
                        for &kind in OutputKind::VIDEO.iter().chain(OutputKind::AUDIO_ONLY.iter()) {
                            let enabled = !kind.is_video() || has_video;
                            if ui.add_enabled(
                                enabled,
                                egui::Button::selectable(self.output_kind == kind, kind.label()),
                            ).clicked() {
                                self.output_kind = kind;
                            }
                        }
                    });
                if self.output_kind.is_video() {
                    let selected_codec = self.codec_mode.label();
                    egui::ComboBox::from_label("音频编码")
                        .selected_text(selected_codec)
                        .show_ui(ui, |ui| {
                            for &codec in AudioCodecMode::ALL {
                                ui.selectable_value(&mut self.codec_mode, codec, codec.label());
                            }
                        });
                } else if let OutputKind::Audio(fmt) = self.output_kind {
                    dim_label(ui, format!("编码：{}", AudioCodecMode::from_split_format(fmt).label()));
                }
            });
            ui.horizontal(|ui| {
                ui.label("自定义文件名：");
                ui.add(
                    egui::TextEdit::singleline(&mut self.custom_output_name)
                        .hint_text("留空则自动生成")
                        .desired_width(320.0),
                );
                dim_label(ui, "（仅合并封装生效）");
            });
        });
    }

    fn draw_log_panel(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("执行进度与日志");
            if self.running {
                dim_label(ui, "处理中，请稍候...");
            }
            if ui.small_button("清空日志").clicked() {
                self.logs.clear();
            }
        });
        ui.add(egui::ProgressBar::new(self.progress as f32).show_percentage().animate(self.running));
        if let Some((ok, msg)) = &self.status {
            let color = if *ok { ui.visuals().selection.stroke.color } else { ui.visuals().error_fg_color };
            ui.label(egui::RichText::new(msg.clone()).color(color));
        }
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .max_height(150.0)
            .show(ui, |ui| {
                for line in &self.logs {
                    ui.label(egui::RichText::new(line.clone()).monospace().small());
                }
            });
    }
}

impl eframe::App for AudioSeparationApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events(ctx);

        // 支持拖拽文件到窗口。
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if let Some(path) = dropped.first() {
            if !self.running {
                self.load_file(path.clone());
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("音轨分离与声道编排工具");
            dim_label(ui, "把每个声道当作一条独立音轨：拆分、单独导出、重排顺序，再合并封装回视频或音频。");
            self.draw_ffmpeg_banner(ui);
            ui.separator();
            self.draw_file_card(ui);
            ui.separator();
            self.draw_tabs(ui);
            ui.separator();
            self.draw_export_settings(ui);
            self.draw_log_panel(ui);
        });
    }
}

fn dim_label(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.label(egui::RichText::new(text.into()).weak());
}

fn strong_label(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.label(egui::RichText::new(text.into()).strong());
}

fn default_output_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(home) = std::env::var_os("USERPROFILE") {
            let home_path = PathBuf::from(home);
            let desktop = home_path.join("Desktop");
            if desktop.is_dir() {
                return desktop;
            }
            return home_path;
        }
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn normalize_path(path: &Path) -> PathBuf {
    // Windows 拖放文件路径有时带有 \\?\ 前缀，去掉以兼容 FFmpeg 参数。
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(stripped) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
    }
    #[cfg(not(windows))]
    let _ = path;
    path.to_path_buf()
}
