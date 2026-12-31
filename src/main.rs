#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod ffmpeg;
mod model;

use eframe::egui::{FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--check" || a == "-c") {
        // Release 版为 Windows GUI 子系统，需挂接父进程控制台才能看到输出。
        #[cfg(windows)]
        attach_parent_console();
        match ffmpeg::detect_toolchain() {
            Ok(tc) => {
                println!("FFmpeg 检测成功：{}", tc.version);
                println!("ffmpeg: {}", tc.ffmpeg.display());
                println!("ffprobe: {}", tc.ffprobe.display());
                return Ok(());
            }
            Err(msg) => {
                eprintln!("{msg}");
                std::process::exit(1);
            }
        }
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("Audio-separation — Windows 音轨拆分 / 重排 / 声道编排工具");
        println!("直接双击运行以打开图形界面。");
        println!("  --check   检测系统 PATH 中的 FFmpeg 与 ffprobe");
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1120.0, 780.0])
            .with_min_inner_size([880.0, 620.0])
            .with_title("音轨分离与声道编排工具"),
        ..Default::default()
    };
    eframe::run_native(
        "音轨分离与声道编排工具",
        options,
        Box::new(|cc| {
            configure_chinese_font(&cc.egui_ctx);
            Ok(Box::new(app::AudioSeparationApp::new()))
        }),
    )
}

#[cfg(windows)]
fn attach_parent_console() {
    unsafe extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

/// 优先加载 Windows 自带中文字体，确保界面中文正常显示。
fn configure_chinese_font(ctx: &egui::Context) {
    let candidates: &[&str] = if cfg!(windows) {
        &[
            "C:\\Windows\\Fonts\\msyh.ttc",
            "C:\\Windows\\Fonts\\msyhbd.ttc",
            "C:\\Windows\\Fonts\\simhei.ttf",
            "C:\\Windows\\Fonts\\simsun.ttc",
            "C:\\Windows\\Fonts\\Deng.ttf",
        ]
    } else {
        &[
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ]
    };

    let mut chosen: Option<Vec<u8>> = None;
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let font_bytes = extract_first_font_from_ttc(&bytes);
            chosen = Some(font_bytes);
            break;
        }
    }
    let Some(font_bytes) = chosen else { return };

    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("CJK".to_owned(), Arc::new(FontData::from_owned(font_bytes)));
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        if let Some(list) = fonts.families.get_mut(&family) {
            list.insert(0, "CJK".to_owned());
        }
    }
    ctx.set_fonts(fonts);
}

/// 从 TrueType Collection (.ttc) 中提取第一个字体，返回标准 sfnt 数据；非 TTC 则原样返回。
fn extract_first_font_from_ttc(bytes: &[u8]) -> Vec<u8> {
    if bytes.len() < 16 || &bytes[0..4] != b"ttcf" {
        return bytes.to_vec();
    }
    let num_fonts = u32::from_be_bytes(bytes[8..12].try_into().unwrap()) as usize;
    if num_fonts == 0 || bytes.len() < 12 + num_fonts * 4 {
        return bytes.to_vec();
    }
    let Ok(offset) = u32::from_be_bytes(bytes[12..16].try_into().unwrap()).try_into() else {
        return bytes.to_vec();
    };
    if offset + 12 > bytes.len() {
        return bytes.to_vec();
    }
    let num_tables = u16::from_be_bytes(bytes[offset + 4..offset + 6].try_into().unwrap()) as usize;
    let header_len = 12 + num_tables * 16;
    if offset + header_len > bytes.len() {
        return bytes.to_vec();
    }

    let mut out = Vec::with_capacity(header_len);
    out.extend_from_slice(&bytes[offset..offset + 12]);
    let mut data_offset = header_len;
    let mut records = Vec::with_capacity(num_tables);

    for i in 0..num_tables {
        let start = offset + 12 + i * 16;
        let mut rec = bytes[start..start + 16].to_vec();
        let Ok(tbl_off) = u32::from_be_bytes(rec[8..12].try_into().unwrap()).try_into() else {
            return bytes.to_vec();
        };
        let tbl_len = u32::from_be_bytes(rec[12..16].try_into().unwrap()) as usize;
        if tbl_off + tbl_len > bytes.len() {
            return bytes.to_vec();
        }
        rec[8..12].copy_from_slice(&(data_offset as u32).to_be_bytes());
        records.push((rec, tbl_off, tbl_len));
        data_offset += (tbl_len + 3) & !3;
    }
    for (rec, _, _) in &records {
        out.extend_from_slice(rec);
    }
    for (_, tbl_off, tbl_len) in &records {
        out.extend_from_slice(&bytes[*tbl_off..*tbl_off + *tbl_len]);
        let padding = (4 - (*tbl_len % 4)) % 4;
        out.extend(std::iter::repeat(0u8).take(padding));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_ttc_returns_original() {
        let data = b"hello world".to_vec();
        assert_eq!(extract_first_font_from_ttc(&data), data);
    }

    #[test]
    fn ttc_extracts_first_font() {
        // 构造一个最小 TTC：1 个字体、1 个表（'name'）。
        let mut sfnt = Vec::new();
        sfnt.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // sfntVersion
        sfnt.extend_from_slice(&1u16.to_be_bytes()); // numTables
        sfnt.extend_from_slice(&0u16.to_be_bytes());
        sfnt.extend_from_slice(&0u16.to_be_bytes());
        sfnt.extend_from_slice(&0u16.to_be_bytes());
        sfnt.extend_from_slice(b"name");
        sfnt.extend_from_slice(&0u32.to_be_bytes()); // checksum
        sfnt.extend_from_slice(&44u32.to_be_bytes()); // table offset (absolute in TTC)
        sfnt.extend_from_slice(&4u32.to_be_bytes()); // table length
        sfnt.extend_from_slice(b"DATA");

        let mut ttc = Vec::new();
        ttc.extend_from_slice(b"ttcf");
        ttc.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // version
        ttc.extend_from_slice(&1u32.to_be_bytes()); // numFonts
        ttc.extend_from_slice(&16u32.to_be_bytes()); // offset of first font
        ttc.extend_from_slice(&sfnt);

        let extracted = extract_first_font_from_ttc(&ttc);
        assert_eq!(&extracted[0..4], &0x0001_0000u32.to_be_bytes());
        assert_eq!(&extracted[28..32], b"DATA");
    }
}
