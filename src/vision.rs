use crate::config::CaptureConfig;
use crate::kb::KnowledgeBase;
use crate::state::{BoardCellZone, BoardState, UnitInstance};
use base64::Engine;
use image::{DynamicImage, GenericImageView, RgbaImage};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Copy)]
pub struct NormRect(pub f32, pub f32, pub f32, pub f32);

impl NormRect {
    pub fn crop(&self, img: &DynamicImage) -> DynamicImage {
        let (w, h) = img.dimensions();
        let x1 = ((self.0 * w as f32) as u32).min(w.saturating_sub(2));
        let y1 = ((self.1 * h as f32) as u32).min(h.saturating_sub(2));
        let x2 = ((self.2 * w as f32) as u32).clamp(x1 + 1, w);
        let y2 = ((self.3 * h as f32) as u32).clamp(y1 + 1, h);
        img.crop_imm(x1, y1, x2 - x1, y2 - y1)
    }
}

pub const ROI_STAGE: NormRect = NormRect(0.405, 0.005, 0.488, 0.050);
pub const ROI_GOLD: NormRect = NormRect(0.440, 0.872, 0.515, 0.925);
pub const ROI_LEVEL: NormRect = NormRect(0.140, 0.872, 0.215, 0.925);
pub const ROI_HP: NormRect = NormRect(0.910, 0.165, 0.992, 0.230);
pub const ROI_TRAITS: NormRect = NormRect(0.005, 0.180, 0.115, 0.760);
pub const ROI_SHOP_SLOTS: [NormRect; 5] = [
    NormRect(0.248, 0.926, 0.352, 0.992),
    NormRect(0.354, 0.926, 0.458, 0.992),
    NormRect(0.460, 0.926, 0.564, 0.992),
    NormRect(0.566, 0.926, 0.670, 0.992),
    NormRect(0.672, 0.926, 0.776, 0.992),
];
/// 右侧参战伤害统计面板中的 2D 官方头像列区域（按 Tab 或看对手按 A 展开）
pub const ROI_COMBAT_RECAP_AVATARS: NormRect = NormRect(0.895, 0.210, 0.948, 0.780);

pub struct VisionPipeline;

impl VisionPipeline {
    /// 抓取游戏窗口或指定显示器画面
    pub fn capture_frame(cfg: &CaptureConfig) -> Result<DynamicImage, String> {
        if !cfg.window_keyword.trim().is_empty()
            && let Ok(windows) = xcap::Window::all()
        {
            let kw = cfg.window_keyword.to_lowercase();
            for win in windows {
                let title = win.title().unwrap_or_default().to_lowercase();
                if title.contains(&kw)
                    && let Ok(rgba) = win.capture_image()
                {
                    return Ok(DynamicImage::ImageRgba8(rgba));
                }
            }
        }
        let monitors = xcap::Monitor::all().map_err(|e| format!("枚举显示器失败: {e}"))?;
        if monitors.is_empty() {
            return Err("未检测到可用显示器".into());
        }
        let idx = cfg.monitor_index.min(monitors.len() - 1);
        let rgba = monitors[idx]
            .capture_image()
            .map_err(|e| format!("屏幕捕获失败(请检查录屏权限): {e}"))?;
        Ok(DynamicImage::ImageRgba8(rgba))
    }

    pub fn encode_jpeg_base64(img: &DynamicImage) -> Option<String> {
        let resized = if img.width() > 1280 {
            img.resize(1280, 720, image::imageops::FilterType::Triangle)
        } else {
            img.clone()
        };
        let mut buf = std::io::Cursor::new(Vec::new());
        resized.write_to(&mut buf, image::ImageFormat::Jpeg).ok()?;
        Some(base64::engine::general_purpose::STANDARD.encode(buf.into_inner()))
    }

    /// 从主视角截图提取经济、等级、商店、羁绊以及右侧参战栏 2D 头像阵容
    pub fn extract_main_board(base_dir: &Path, kb: &KnowledgeBase, img: &DynamicImage, board: &mut BoardState) -> String {
        let mut notes = Vec::new();

        if let Some(st) = Self::ocr_crop(base_dir, &ROI_STAGE.crop(img))
            && let Some(parsed) = parse_stage_str(&st)
        {
            board.stage = parsed;
        }
        if let Some(gt) = Self::ocr_crop(base_dir, &ROI_GOLD.crop(img))
            && let Some(g) = parse_first_int(&gt)
        {
            board.gold = g.clamp(0, 300);
        }
        if let Some(lt) = Self::ocr_crop(base_dir, &ROI_LEVEL.crop(img))
            && let Some(lvl) = parse_first_int(&lt)
            && (2..=10).contains(&lvl)
        {
            board.level = lvl as u8;
        }
        if let Some(ht) = Self::ocr_crop(base_dir, &ROI_HP.crop(img))
            && let Some(hp) = parse_first_int(&ht)
            && (1..=100).contains(&hp)
        {
            board.hp = hp;
        }

        // 商店 5 个槽位识别 + 知识库模糊纠偏
        let mut detected_shop = Vec::new();
        for slot in &ROI_SHOP_SLOTS {
            if let Some(raw_txt) = Self::ocr_crop(base_dir, &slot.crop(img))
                && let Some(cname) = kb.match_champion_name(&raw_txt)
            {
                if let Some(ch) = kb.get_champion(&cname)
                    && ch.cost == 7
                    && !board.unlocked_7_costs.contains(&cname)
                {
                    board.unlocked_7_costs.push(cname.clone());
                }
                detected_shop.push(cname);
            }
        }
        if !detected_shop.is_empty() {
            notes.push(format!("商店识别: {}", detected_shop.join("/")));
            board.shop_cards = detected_shop;
        }

        // 左侧羁绊栏识别 + 独占 7 费羁绊 100% 反推在场棋子
        if let Some(tr_txt) = Self::ocr_crop(base_dir, &ROI_TRAITS.crop(img)) {
            let mut found_traits = BTreeMap::new();
            for t in &kb.traits {
                if tr_txt.contains(&t.name) {
                    found_traits.insert(t.name.clone(), 1);
                }
            }
            if !found_traits.is_empty() {
                board.active_traits = found_traits;
            }
        }

        // 右侧伤害统计栏 2D 头像免训练本地哈希扫描
        let recap_units = Self::scan_avatar_column(kb, &ROI_COMBAT_RECAP_AVATARS.crop(img));
        if !recap_units.is_empty() {
            notes.push(format!("参战头像匹配: {}", recap_units.join("/")));
            board.ally_units = recap_units
                .into_iter()
                .map(|name| {
                    let range = kb.get_champion(&name).map(|c| c.range).unwrap_or(1);
                    let zone = if range <= 2 {
                        BoardCellZone::FrontLeft
                    } else {
                        BoardCellZone::BackLeft
                    };
                    UnitInstance::new(name, 2, zone)
                })
                .collect();
        }

        if notes.is_empty() {
            "画面已截取（未从当前窗口检出云顶 HUD 文字，沿用面板当前参数做推演）".into()
        } else {
            notes.join(" | ")
        }
    }

    /// 巡视对手视角抓帧 (Alt+2, 0 Token 消耗)：同步提取对手高费卡与对手参战阵容供胜负推演！
    pub fn extract_opponent_scout(
        base_dir: &Path,
        kb: &KnowledgeBase,
        img: &DynamicImage,
        board: &mut BoardState,
    ) -> BTreeMap<String, i32> {
        let mut high_costs = BTreeMap::new();

        // 1. 扫描右侧对手伤害统计栏 2D 头像
        let recap_units = Self::scan_avatar_column(kb, &ROI_COMBAT_RECAP_AVATARS.crop(img));
        if !recap_units.is_empty() {
            let mut enemy_instances = Vec::new();
            for name in recap_units {
                if let Some(ch) = kb.get_champion(&name) {
                    if ch.cost >= 5 {
                        *high_costs.entry(name.clone()).or_insert(0) += 1;
                    }
                    let zone = if ch.range <= 2 {
                        BoardCellZone::FrontLeft
                    } else {
                        BoardCellZone::BackRight
                    };
                    enemy_instances.push(UnitInstance::new(name, 2, zone));
                }
            }
            if !enemy_instances.is_empty() {
                board.enemy_units = enemy_instances;
            }
        }

        // 2. 扫描画面中央是否有右键点开的英雄详情卡名字或独占羁绊
        let center_crop = NormRect(0.15, 0.12, 0.85, 0.85).crop(img);
        if let Some(txt) = Self::ocr_crop(base_dir, &center_crop) {
            for seg in txt.lines() {
                if let Some(cname) = kb.match_champion_name(seg)
                    && let Some(ch) = kb.get_champion(&cname)
                    && ch.cost >= 5
                {
                    let copies = if seg.contains("★★") || seg.contains("2星") { 3 } else { 1 };
                    let entry = high_costs.entry(cname).or_insert(0);
                    *entry = (*entry).max(copies);
                }
            }
        }
        high_costs
    }

    /// 在右侧参战栏纵列上滑动切取正方形小头像，与本地预存的 92 张官方头像 dHash 比对
    fn scan_avatar_column(kb: &KnowledgeBase, col_img: &DynamicImage) -> Vec<String> {
        let (w, h) = col_img.dimensions();
        if w < 18 || h < 40 {
            return Vec::new();
        }
        let box_size = w.min(64);
        let step = (box_size * 3 / 4).max(12);
        let mut found = Vec::new();
        let mut y = 0;
        while y + box_size <= h {
            let sub = col_img.crop_imm(0, y, box_size, box_size);
            if let Some((name, conf)) = kb.match_avatar_crop(&sub)
                && conf >= 0.48
                && !found.contains(&name)
            {
                found.push(name);
            }
            y += step;
        }
        found
    }

    pub fn ocr_crop(base_dir: &Path, crop: &DynamicImage) -> Option<String> {
        os_native_ocr(base_dir, &crop.to_rgba8())
    }
}

fn parse_stage_str(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    for i in 0..bytes.len().saturating_sub(2) {
        if (b'1'..=b'8').contains(&bytes[i])
            && bytes[i + 1] == b'-'
            && (b'1'..=b'7').contains(&bytes[i + 2])
        {
            return Some(format!("{}-{}", bytes[i] as char, bytes[i + 2] as char));
        }
    }
    None
}

fn parse_first_int(s: &str) -> Option<i32> {
    let mut num = String::new();
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            num.push(ch);
        } else if !num.is_empty() {
            break;
        }
    }
    num.parse::<i32>().ok()
}

// ======================= Windows 10/11 系统原生零体积 WinRT 中文 OCR =======================
#[cfg(target_os = "windows")]
fn os_native_ocr(_base_dir: &Path, rgba: &RgbaImage) -> Option<String> {
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    use windows::core::HSTRING;

    let lang = Language::CreateLanguage(&HSTRING::from("zh-Hans")).ok()?;
    let engine = OcrEngine::TryCreateFromLanguage(&lang)
        .or_else(|_| OcrEngine::TryCreateFromUserProfileLanguages())
        .ok()?;

    let writer = DataWriter::new().ok()?;
    writer.WriteBytes(rgba.as_raw()).ok()?;
    let buffer = writer.DetachBuffer().ok()?;

    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Rgba8,
        rgba.width() as i32,
        rgba.height() as i32,
        BitmapAlphaMode::Straight,
    )
    .ok()?;

    let result = engine.RecognizeAsync(&bitmap).ok()?.join().ok()?;
    let txt = result.Text().ok()?.to_string();
    let trimmed = txt.trim().to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

// ======================= macOS 系统原生零体积 Apple Vision 中文 OCR =======================
#[cfg(target_os = "macos")]
fn os_native_ocr(base_dir: &Path, rgba: &RgbaImage) -> Option<String> {
    use std::fs;
    use std::process::Command;

    let bin_dir = base_dir.join("data").join("bin");
    let helper_bin = bin_dir.join("mac_vision_ocr");

    // 首次使用时用系统自带 swiftc 自动编译一个 40KB 的原生 Apple Vision 框架识别助手并永久缓存
    if !helper_bin.exists() {
        let _ = fs::create_dir_all(&bin_dir);
        let swift_src = bin_dir.join("mac_vision_ocr.swift");
        let code = r#"
import Foundation
import Vision
import AppKit

guard CommandLine.arguments.count > 1 else { exit(0) }
let path = CommandLine.arguments[1]
guard let img = NSImage(contentsOfFile: path),
      let cgImg = img.cgImage(forProposedRect: nil, context: nil, hints: nil) else { exit(0) }
let req = VNRecognizeTextRequest()
req.recognitionLevel = .fast
req.recognitionLanguages = ["zh-Hans", "en-US"]
let handler = VNImageRequestHandler(cgImage: cgImg, options: [:])
try? handler.perform([req])
for obs in req.results ?? [] {
    if let top = obs.topCandidates(1).first {
        print(top.string)
    }
}
"#;
        if fs::write(&swift_src, code).is_ok() {
            let _ = Command::new("swiftc")
                .args(["-O", swift_src.to_str()?, "-o", helper_bin.to_str()?])
                .output();
        }
    }

    if !helper_bin.exists() {
        return None;
    }

    let tmp_img = bin_dir.join("ocr_slice_tmp.png");
    DynamicImage::ImageRgba8(rgba.clone()).save(&tmp_img).ok()?;
    let out = Command::new(&helper_bin).arg(&tmp_img).output().ok()?;
    let txt = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!txt.is_empty()).then_some(txt)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn os_native_ocr(_base_dir: &Path, _rgba: &RgbaImage) -> Option<String> {
    None
}
