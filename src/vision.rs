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
pub const ROI_OPPONENT_BANNER: NormRect = NormRect(0.500, 0.005, 0.675, 0.052);
pub const ROI_GOLD: NormRect = NormRect(0.440, 0.872, 0.515, 0.925);
pub const ROI_LEVEL: NormRect = NormRect(0.140, 0.872, 0.215, 0.925);
pub const ROI_HP: NormRect = NormRect(0.910, 0.165, 0.992, 0.230);
pub const ROI_PLAYER_SIDEBAR: NormRect = NormRect(0.892, 0.160, 0.995, 0.820);
pub const ROI_TRAITS: NormRect = NormRect(0.005, 0.180, 0.115, 0.760);
pub const ROI_SHOP_SLOTS: [NormRect; 5] = [
    NormRect(0.248, 0.926, 0.352, 0.992),
    NormRect(0.354, 0.926, 0.458, 0.992),
    NormRect(0.460, 0.926, 0.564, 0.992),
    NormRect(0.566, 0.926, 0.670, 0.992),
    NormRect(0.672, 0.926, 0.776, 0.992),
];
/// 右侧参战伤害统计面板中的我方与敌方 2D 官方头像列区域
pub const ROI_COMBAT_RECAP_AVATARS: NormRect = NormRect(0.895, 0.210, 0.948, 0.780);
pub const ROI_ENEMY_RECAP_AVATARS: NormRect = NormRect(0.942, 0.210, 0.992, 0.780);
/// 海克斯强化符文三选一中央弹窗标题区域
pub const ROI_AUGMENT_CARDS: NormRect = NormRect(0.160, 0.220, 0.840, 0.480);

#[derive(Debug, Clone, Default)]
pub struct MainVisionExtract {
    pub summary_note: String,
    pub sidebar_players: Vec<(String, i32)>,
    pub current_fought_opponent: Option<String>,
    pub pvp_enemy_units: Vec<UnitInstance>,
    pub pvp_enemy_counts: BTreeMap<String, i32>,
    pub detected_augment_choices: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ScoutVisionExtract {
    pub detected_counts: BTreeMap<String, i32>,
    pub opponent_name: Option<String>,
    /// 若单帧检出 WeGame 全场战况面板，一次性返回多家 (对手名, 参战单位, 持牌统计)
    pub wegame_batch_opponents: Vec<(String, Vec<UnitInstance>, BTreeMap<String, i32>)>,
}

pub struct VisionPipeline;

impl VisionPipeline {
    /// 仅当检测到匹配关键字的真实游戏窗口运行时才捕获画面（专供后台 3 秒静默观察哨，未开游戏时 0 截屏打扰）
    pub fn capture_game_window_only(cfg: &CaptureConfig) -> Option<DynamicImage> {
        let kw = cfg.window_keyword.trim().to_lowercase();
        if kw.is_empty() {
            return None;
        }
        let windows = xcap::Window::all().ok()?;
        for win in windows {
            let title = win.title().unwrap_or_default().to_lowercase();
            if title.contains(&kw)
                && let Ok(rgba) = win.capture_image()
            {
                return Some(DynamicImage::ImageRgba8(rgba));
            }
        }
        None
    }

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

    /// 从主视角截图提取经济、等级、商店、羁绊、右侧存活玩家名单与当前交手对手
    pub fn extract_main_board(
        base_dir: &Path,
        kb: &KnowledgeBase,
        img: &DynamicImage,
        board: &mut BoardState,
    ) -> MainVisionExtract {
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

        // 顶部对战横幅：提取本轮正在交手的对手昵称
        let current_fought_opponent = Self::ocr_crop(base_dir, &ROI_OPPONENT_BANNER.crop(img))
            .and_then(|raw| parse_opponent_banner_name(&raw));

        // 右侧玩家列表：提取大厅存活对手及各自剩余生命值
        let sidebar_players = Self::ocr_crop(base_dir, &ROI_PLAYER_SIDEBAR.crop(img))
            .map(|raw| parse_sidebar_players(&raw, board.hp))
            .unwrap_or_default();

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
            notes.push(format!("商店: {}", detected_shop.join("/")));
            board.shop_cards = detected_shop;
        }

        // 左侧羁绊栏识别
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
            notes.push(format!("参战阵容: {}", recap_units.join("/")));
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

        // 右侧敌方交战伤害栏 2D 头像被动扫描（无需按 Alt+2，PVP 打架时自动建档对手阵容！）
        let mut pvp_enemy_units = Vec::new();
        let mut pvp_enemy_counts = BTreeMap::new();
        if current_fought_opponent.is_some() {
            let enemy_recap = Self::scan_avatar_column(kb, &ROI_ENEMY_RECAP_AVATARS.crop(img));
            for ename in enemy_recap {
                if let Some(ch) = kb.get_champion(&ename) {
                    let est = if ch.cost <= 3 { 3 } else { 1 };
                    *pvp_enemy_counts.entry(ename.clone()).or_insert(0) += est;
                    let zone = if ch.range <= 2 {
                        BoardCellZone::FrontLeft
                    } else {
                        BoardCellZone::BackRight
                    };
                    pvp_enemy_units.push(UnitInstance::new(ename, 2, zone));
                }
            }
        }

        // 海克斯强化符文三选一界面嗅探
        let detected_augment_choices = Self::detect_augment_choices(base_dir, kb, img);
        if !detected_augment_choices.is_empty() {
            notes.push(format!("检出海克斯选择: {}", detected_augment_choices.join("/")));
        }

        if !sidebar_players.is_empty() {
            notes.push(format!("存活对手识别: {}人", sidebar_players.len()));
        }

        let summary_note = if notes.is_empty() {
            "画面已截取（未检出云顶局内 HUD 文字，已按当前缓存状态推演）".into()
        } else {
            notes.join(" | ")
        };

        MainVisionExtract {
            summary_note,
            sidebar_players,
            current_fought_opponent,
            pvp_enemy_units,
            pvp_enemy_counts,
            detected_augment_choices,
        }
    }

    /// 巡视对手视角抓帧 (Alt+2, 0 Token 消耗)：同步提取对手全费级(1~7费)持牌与阵容画像！
    pub fn extract_opponent_scout(
        base_dir: &Path,
        kb: &KnowledgeBase,
        img: &DynamicImage,
        board: &mut BoardState,
    ) -> ScoutVisionExtract {
        let mut counts = BTreeMap::new();

        let opponent_name = Self::ocr_crop(base_dir, &ROI_OPPONENT_BANNER.crop(img))
            .and_then(|raw| parse_opponent_banner_name(&raw));

        // 0. 方案二优先检测：画面左/右侧是否展开了 WeGame 官方全场战况矩阵面板（单图一键扫完多家 2D 头像）
        let wegame_batch_opponents = Self::extract_wegame_lobby_matrix(kb, img);
        if !wegame_batch_opponents.is_empty() {
            for (_, _, c_map) in &wegame_batch_opponents {
                for (k, &v) in c_map {
                    *counts.entry(k.clone()).or_insert(0) += v;
                }
            }
            return ScoutVisionExtract {
                detected_counts: counts,
                opponent_name,
                wegame_batch_opponents,
            };
        }

        // 1. 方案一连拍单家模式：扫描右侧对手伤害统计栏 2D 头像（覆盖 1~7 全费级棋子）
        let recap_units = Self::scan_avatar_column(kb, &ROI_COMBAT_RECAP_AVATARS.crop(img));
        if !recap_units.is_empty() {
            let mut enemy_instances = Vec::new();
            for name in recap_units {
                if let Some(ch) = kb.get_champion(&name) {
                    let est_copies = if ch.cost <= 3 { 3 } else { 1 };
                    *counts.entry(name.clone()).or_insert(0) += est_copies;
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

        // 2. 扫描画面中央是否有右键点开的英雄详情卡名字（覆盖全费级星级识别）
        let center_crop = NormRect(0.15, 0.12, 0.85, 0.85).crop(img);
        if let Some(txt) = Self::ocr_crop(base_dir, &center_crop) {
            for seg in txt.lines() {
                if let Some(cname) = kb.match_champion_name(seg)
                    && kb.get_champion(&cname).is_some()
                {
                    let copies = if seg.contains("★★★") || seg.contains("3星") {
                        9
                    } else if seg.contains("★★") || seg.contains("2星") {
                        3
                    } else {
                        1
                    };
                    let entry = counts.entry(cname).or_insert(0);
                    *entry = (*entry).max(copies);
                }
            }
        }

        ScoutVisionExtract {
            detected_counts: counts,
            opponent_name,
            wegame_batch_opponents: Vec::new(),
        }
    }

    /// 嗅探当前画面是否正处于 2-1 / 3-2 / 4-2 海克斯强化符文三选一界面
    pub fn detect_augment_choices(base_dir: &Path, kb: &KnowledgeBase, img: &DynamicImage) -> Vec<String> {
        let Some(txt) = Self::ocr_crop(base_dir, &ROI_AUGMENT_CARDS.crop(img)) else {
            return Vec::new();
        };
        let mut matched = Vec::new();
        for aug in &kb.augments {
            if aug.name.chars().count() >= 2 && txt.contains(&aug.name) && !matched.contains(&aug.name) {
                matched.push(aug.name.clone());
                if matched.len() >= 3 {
                    break;
                }
            }
        }
        if matched.is_empty() && (txt.contains("强化符文") || txt.contains("选择1个")) {
            matched.push("海克斯强化三选一".into());
        }
        matched
    }

    /// 方案二：单图扫描 WeGame 全场玩家阵容悬浮面板（多行横向 2D 官方头像矩阵，零切屏一键扫多家）
    pub fn extract_wegame_lobby_matrix(
        kb: &KnowledgeBase,
        img: &DynamicImage,
    ) -> Vec<(String, Vec<UnitInstance>, BTreeMap<String, i32>)> {
        // 依次检查左侧与右侧常见 WeGame 战况面板停靠区
        for panel_rect in [
            NormRect(0.005, 0.140, 0.255, 0.820),
            NormRect(0.745, 0.140, 0.992, 0.820),
        ] {
            let panel = panel_rect.crop(img);
            let (pw, ph) = panel.dimensions();
            if pw < 80 || ph < 180 {
                continue;
            }
            let row_h = (ph / 8).max(22);
            let box_sz = (row_h * 3 / 4).clamp(18, 44);
            let step_x = (box_sz * 4 / 5).max(14);

            let mut rows_found = Vec::new();
            for r in 0..7 {
                let y0 = (r * row_h).min(ph.saturating_sub(box_sz));
                let mut row_units = Vec::new();
                let mut x = 0;
                while x + box_sz <= pw {
                    let sub = panel.crop_imm(x, y0, box_sz, box_sz);
                    if let Some((uname, conf)) = kb.match_avatar_crop(&sub)
                        && conf >= 0.56
                        && !row_units.contains(&uname)
                    {
                        row_units.push(uname);
                    }
                    x += step_x;
                }
                if row_units.len() >= 3 {
                    let mut u_inst = Vec::new();
                    let mut u_cnts = BTreeMap::new();
                    for uname in row_units {
                        if let Some(ch) = kb.get_champion(&uname) {
                            let est = if ch.cost <= 3 { 3 } else { 1 };
                            *u_cnts.entry(uname.clone()).or_insert(0) += est;
                            let zone = if ch.range <= 2 {
                                BoardCellZone::FrontLeft
                            } else {
                                BoardCellZone::BackRight
                            };
                            u_inst.push(UnitInstance::new(uname, 2, zone));
                        }
                    }
                    rows_found.push((format!("面板对手#{}", rows_found.len() + 1), u_inst, u_cnts));
                }
            }
            // 至少在 >= 3 个独立玩家行扫出完整阵容组才确认为全场面板，杜绝单列伤害栏误判
            if rows_found.len() >= 3 {
                return rows_found;
            }
        }
        Vec::new()
    }

    /// 在右侧参战栏纵列上滑动切取正方形小头像，与本地预存的 93 张官方头像 dHash 比对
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

fn parse_opponent_banner_name(raw: &str) -> Option<String> {
    for line in raw.lines() {
        let cleaned: String = line
            .trim()
            .trim_start_matches("VS")
            .trim_start_matches("vs")
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(16)
            .collect();
        if cleaned.chars().count() >= 2 && parse_stage_str(&cleaned).is_none() {
            return Some(cleaned);
        }
    }
    None
}

fn parse_sidebar_players(raw: &str, self_hp: i32) -> Vec<(String, i32)> {
    let mut players = Vec::new();
    let mut skipped_self = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(hp) = parse_first_int(trimmed)
            && (1..=100).contains(&hp)
        {
            if !skipped_self && hp == self_hp {
                skipped_self = true;
                continue;
            }
            let name_part: String = trimmed
                .chars()
                .filter(|c| !c.is_ascii_digit())
                .collect::<String>()
                .trim()
                .to_string();
            let pname = if name_part.chars().count() >= 2 {
                name_part.chars().take(12).collect()
            } else {
                format!("玩家{}", players.len() + 1)
            };
            players.push((pname, hp));
            if players.len() >= 7 {
                break;
            }
        }
    }
    players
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
