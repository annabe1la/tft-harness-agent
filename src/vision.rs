use crate::config::CaptureConfig;
use crate::kb::KnowledgeBase;
use crate::state::{BoardCellZone, BoardState, UnitInstance};
use base64::Engine;
use image::{DynamicImage, GenericImageView, Rgba, RgbaImage};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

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

pub const ROI_STAGE: NormRect = NormRect(0.405, 0.005, 0.488, 0.052);
pub const ROI_OPPONENT_BANNER: NormRect = NormRect(0.500, 0.005, 0.680, 0.055);
pub const ROI_GOLD: NormRect = NormRect(0.440, 0.870, 0.518, 0.926);
pub const ROI_LEVEL: NormRect = NormRect(0.138, 0.870, 0.218, 0.926);
pub const ROI_XP_PROGRESS: NormRect = NormRect(0.135, 0.922, 0.225, 0.968);
pub const ROI_HP: NormRect = NormRect(0.910, 0.165, 0.992, 0.232);
pub const ROI_PLAYER_SIDEBAR: NormRect = NormRect(0.892, 0.160, 0.995, 0.820);
pub const ROI_GAME_OVER_CENTER: NormRect = NormRect(0.300, 0.360, 0.700, 0.720);
pub const ROI_SHOP_SLOTS: [NormRect; 5] = [
    NormRect(0.248, 0.926, 0.352, 0.992),
    NormRect(0.354, 0.926, 0.458, 0.992),
    NormRect(0.460, 0.926, 0.564, 0.992),
    NormRect(0.566, 0.926, 0.670, 0.992),
    NormRect(0.672, 0.926, 0.776, 0.992),
];
/// 备战席 9 个固定台位区域（上半 28% 为固定不变的头顶星级/血条 2D UI，下半 72% 为英雄模型色块区，专供 0-OCR 囤牌追三检测）
pub const ROI_BENCH_SLOTS: [NormRect; 9] = [
    NormRect(0.175, 0.715, 0.242, 0.835),
    NormRect(0.244, 0.715, 0.311, 0.835),
    NormRect(0.313, 0.715, 0.380, 0.835),
    NormRect(0.382, 0.715, 0.449, 0.835),
    NormRect(0.451, 0.715, 0.518, 0.835),
    NormRect(0.520, 0.715, 0.587, 0.835),
    NormRect(0.589, 0.715, 0.656, 0.835),
    NormRect(0.658, 0.715, 0.725, 0.835),
    NormRect(0.727, 0.715, 0.794, 0.835),
];
/// 右侧参战伤害统计面板中的我方与敌方 2D 官方头像列区域
pub const ROI_COMBAT_RECAP_AVATARS: NormRect = NormRect(0.895, 0.210, 0.948, 0.780);
pub const ROI_ENEMY_RECAP_AVATARS: NormRect = NormRect(0.942, 0.210, 0.992, 0.780);
/// 海克斯强化符文三选一中央弹窗标题区域
pub const ROI_AUGMENT_CARDS: NormRect = NormRect(0.160, 0.220, 0.840, 0.480);

pub const ATLAS_SLOT_STRIDE: u32 = 96;
pub const ATLAS_SLOT_COUNT: usize = 12;

#[derive(Debug, Clone)]
pub struct WindowCandidate {
    pub title: String,
    pub app_name: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone)]
pub struct CapturedFrameInfo {
    pub image: DynamicImage,
    pub source_label: String,
    pub capture_ms: u128,
    pub is_black_frame: bool,
}

#[derive(Debug, Clone, Default)]
pub struct MainVisionExtract {
    pub is_valid_in_game_hud: bool,
    pub is_game_over_screen: bool,
    pub summary_note: String,
    pub ocr_elapsed_ms: u128,
    pub sidebar_players: Vec<(String, i32)>,
    pub current_fought_opponent: Option<String>,
    pub pvp_enemy_units: Vec<UnitInstance>,
    pub pvp_enemy_counts: BTreeMap<String, i32>,
    pub detected_augment_choices: Vec<String>,
    pub auto_detected_xp_encounter: Option<String>,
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
    /// 评估桌面窗口与目标游戏关键字的匹配得分（0 = 不匹配或处于黑名单；国服默认 "TFT" 窗口拿最高 100 分）
    pub fn score_game_window_match(title_raw: &str, app_raw: &str, keyword_raw: &str) -> u32 {
        let title = title_raw.trim().to_lowercase();
        let app = app_raw.trim().to_lowercase();
        let kw = keyword_raw.trim().to_lowercase();

        if title.is_empty() && app.is_empty() {
            return 0;
        }
        // 绝对排除本程序自身窗口（防止 "TFT" 误匹配 "TFT Harness²"）
        if title.contains("tft harness")
            || title.contains("playbook hud")
            || app.contains("tft-harness")
            || app.contains("tft harness")
        {
            return 0;
        }

        const NON_GAME_HOSTS: &[&str] = &[
            "chrome",
            "msedge",
            "microsoft edge",
            "safari",
            "firefox",
            "arc",
            "brave",
            "opera",
            "vivaldi",
            "code",
            "cursor",
            "antigravity",
            "zed",
            "xcode",
            "terminal",
            "iterm",
            "powershell",
            "explorer",
            "finder",
            "wechat",
            "qq",
            "discord",
            "slack",
        ];
        if NON_GAME_HOSTS.iter().any(|bad| app.contains(bad)) {
            return 0;
        }

        let wants_obs = kw.contains("obs");
        if !wants_obs
            && ["leagueclient", "riot client", "wegame"]
                .iter()
                .any(|lobby| app.contains(lobby))
        {
            return 0;
        }

        // 若关键字为国服默认 "tft" 或标准游戏别名，支持国服/国际服全部对局窗口名并按精确度打分
        let is_default_tft_kw = matches!(
            kw.as_str(),
            "" | "tft" | "云顶之弈" | "英雄联盟" | "league of legends"
        );
        if is_default_tft_kw {
            if title == "tft" || app == "tft" || app == "tft.exe" {
                return 100;
            }
            if title == "league of legends (tm) client" || title == "云顶之弈" {
                return 95;
            }
            if title.starts_with("tft ")
                || title.contains("云顶之弈")
                || title.contains("league of legends")
                || app.contains("league of legends")
                || title == "英雄联盟"
            {
                return 82;
            }
            return 0;
        }

        if title == kw || app == kw {
            100
        } else if title.contains(&kw) || app.contains(&kw) {
            85
        } else {
            0
        }
    }

    /// 枚举当前桌面所有可被选作捕获目标的大窗口（供主界面窗口下拉选择器实时展示）
    pub fn list_capturable_windows() -> Vec<WindowCandidate> {
        let Ok(windows) = xcap::Window::all() else {
            return Vec::new();
        };
        let self_pid = std::process::id();
        let mut out = Vec::new();
        for win in windows {
            if win.is_minimized().unwrap_or(false) || win.pid().ok() == Some(self_pid) {
                continue;
            }
            let w = win.width().unwrap_or(0);
            let h = win.height().unwrap_or(0);
            if w < 640 || h < 360 {
                continue;
            }
            let title = win.title().unwrap_or_default().trim().to_string();
            let app_name = win.app_name().unwrap_or_default().trim().to_string();
            if title.is_empty() && app_name.is_empty() {
                continue;
            }
            if title.to_lowercase().contains("tft harness") {
                continue;
            }
            out.push(WindowCandidate {
                title,
                app_name,
                width: w,
                height: h,
            });
        }
        // 将高匹配分的游戏窗口排在最前面
        out.sort_by(|a, b| {
            let sa = Self::score_game_window_match(&a.title, &a.app_name, "TFT");
            let sb = Self::score_game_window_match(&b.title, &b.app_name, "TFT");
            sb.cmp(&sa).then_with(|| (b.width * b.height).cmp(&(a.width * a.height)))
        });
        out
    }

    /// 检测抓取到的帧是否为全黑无效帧（如传统 GDI 抓 DX11 交换链或最小化挂起帧）
    pub fn is_rgba_black_frame(rgba: &RgbaImage) -> bool {
        let (w, h) = rgba.dimensions();
        if w < 64 || h < 64 {
            return true;
        }
        let mut max_lum = 0.0f32;
        let mut sum_lum = 0.0f32;
        let mut n = 0.0f32;
        for gy in 0..8 {
            for gx in 0..8 {
                let px = rgba.get_pixel((w * (gx * 2 + 1) / 16).min(w - 1), (h * (gy * 2 + 1) / 16).min(h - 1));
                let lum = 0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32;
                if lum > max_lum {
                    max_lum = lum;
                }
                sum_lum += lum;
                n += 1.0;
            }
        }
        max_lum < 12.0 && (sum_lum / n) < 3.5
    }

    /// 按当前配置执行【游戏内容窗口捕获 (WGC 优先 + 窗口区域显示器硬件裁剪兜底)】或【全屏屏幕捕获】
    pub fn capture_by_config(cfg: &CaptureConfig) -> Result<CapturedFrameInfo, String> {
        let t0 = Instant::now();
        if cfg.source_type != "screen" {
            let kw = if cfg.window_keyword.trim().is_empty() {
                "TFT"
            } else {
                cfg.window_keyword.trim()
            };
            let windows = xcap::Window::all().map_err(|e| format!("枚举系统窗口失败: {e}"))?;
            let self_pid = std::process::id();

            let mut best: Option<(u32, xcap::Window, String, u32, u32)> = None;
            for win in windows {
                if win.is_minimized().unwrap_or(false) || win.pid().ok() == Some(self_pid) {
                    continue;
                }
                let w = win.width().unwrap_or(0);
                let h = win.height().unwrap_or(0);
                if w < 640 || h < 360 {
                    continue;
                }
                let title = win.title().unwrap_or_default();
                let app = win.app_name().unwrap_or_default();
                let sc = Self::score_game_window_match(&title, &app, kw);
                if sc > 0 && best.as_ref().is_none_or(|b| sc > b.0 || (sc == b.0 && w * h > b.3 * b.4)) {
                    let disp = if !title.trim().is_empty() {
                        title.trim().to_string()
                    } else {
                        app.trim().to_string()
                    };
                    best = Some((sc, win, disp, w, h));
                }
            }

            let Some((_, target_win, win_label, ww, wh)) = best else {
                return Err(format!(
                    "WindowNotFound:未检测到运行中的游戏窗口（目标: {kw}）"
                ));
            };

            // 1. 首选 WGC / 原生窗口纹理直接捕获（窗口被轻微遮挡或移动位置也能精准捕获客户区）
            if let Ok(rgba) = target_win.capture_image()
                && !Self::is_rgba_black_frame(&rgba)
            {
                let (rw, rh) = rgba.dimensions();
                return Ok(CapturedFrameInfo {
                    image: DynamicImage::ImageRgba8(rgba),
                    source_label: format!("游戏窗口: {win_label} ({rw}×{rh})"),
                    capture_ms: t0.elapsed().as_millis(),
                    is_black_frame: false,
                });
            }

            // 2. 防黑屏硬件兜底：按该游戏窗口在所在显示器上的物理矩形进行硬件屏幕裁剪
            if let (Ok(mon), Ok(wx), Ok(wy)) = (
                target_win.current_monitor(),
                target_win.x(),
                target_win.y(),
            ) && let Ok(mon_rgba) = mon.capture_image()
            {
                let mx = mon.x().unwrap_or(0);
                let my = mon.y().unwrap_or(0);
                let rel_x = (wx - mx).max(0) as u32;
                let rel_y = (wy - my).max(0) as u32;
                let (mw, mh) = mon_rgba.dimensions();
                if rel_x < mw && rel_y < mh {
                    let cw = ww.min(mw - rel_x).max(1);
                    let ch = wh.min(mh - rel_y).max(1);
                    let cropped = DynamicImage::ImageRgba8(mon_rgba).crop_imm(rel_x, rel_y, cw, ch);
                    let black = Self::is_rgba_black_frame(&cropped.to_rgba8());
                    return Ok(CapturedFrameInfo {
                        image: cropped,
                        source_label: format!("游戏窗口区域兜底: {win_label} ({cw}×{ch})"),
                        capture_ms: t0.elapsed().as_millis(),
                        is_black_frame: black,
                    });
                }
            }

            return Err(format!(
                "捕获游戏窗口 [{win_label}] 返回黑帧或失败（请确认游戏窗口未最小化）"
            ));
        }

        // 全屏屏幕捕获模式
        let monitors = xcap::Monitor::all().map_err(|e| format!("枚举显示器失败: {e}"))?;
        if monitors.is_empty() {
            return Err("未检测到可用显示器".into());
        }
        let idx = cfg.monitor_index.min(monitors.len() - 1);
        let rgba = monitors[idx]
            .capture_image()
            .map_err(|e| format!("屏幕捕获失败: {e}"))?;
        let (mw, mh) = rgba.dimensions();
        let black = Self::is_rgba_black_frame(&rgba);
        Ok(CapturedFrameInfo {
            image: DynamicImage::ImageRgba8(rgba),
            source_label: format!("屏幕捕获 #{idx} ({mw}×{mh})"),
            capture_ms: t0.elapsed().as_millis(),
            is_black_frame: black,
        })
    }

    /// 0-OCR 局内画面几何与亮度方差预校验：拦截纯黑待机屏、白底文档/网页及纯色桌面壁纸
    pub fn verify_in_game_hud_geometry(img: &DynamicImage) -> bool {
        let (w, h) = img.dimensions();
        if w < 640 || h < 360 {
            return false;
        }
        let ratio = w as f32 / h as f32;
        if !(1.15..=2.65).contains(&ratio) {
            return false;
        }

        let mut lum_sum = 0.0f32;
        let mut lum_sq_sum = 0.0f32;
        let mut count = 0.0f32;
        for gy in 0..8 {
            for gx in 0..8 {
                let px = img.get_pixel((w * (gx * 2 + 1) / 16).min(w - 1), (h * (gy * 2 + 1) / 16).min(h - 1));
                let lum = 0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32;
                lum_sum += lum;
                lum_sq_sum += lum * lum;
                count += 1.0;
            }
        }
        let mean = lum_sum / count;
        let variance = (lum_sq_sum / count) - (mean * mean);
        (6.0..=230.0).contains(&mean) && variance >= 95.0
    }

    /// 生成供主面板诊断台实时显示的轻量缩略图 RGBA 缓冲
    pub fn make_preview_rgba(img: &DynamicImage, max_w: u32) -> (u32, u32, Vec<u8>) {
        let (w, h) = img.dimensions();
        if w == 0 || h == 0 {
            return (1, 1, vec![0, 0, 0, 255]);
        }
        let target_w = w.min(max_w.max(120));
        let target_h = ((h as f32 * (target_w as f32 / w as f32)).round() as u32).max(68);
        let thumb = img
            .resize_exact(target_w, target_h, image::imageops::FilterType::Triangle)
            .to_rgba8();
        (target_w, target_h, thumb.into_raw())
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

    /// 将 12 个核心 HUD 小字切片统一做 ~3x 放大与亮字对比增强，纵向拼入单张画布，使整帧仅需调用 1 次系统 OCR！
    /// 槽位索引：0=阶段, 1=金币, 2=等级, 3=经验进度, 4=血量, 5=对手横幅, 6..11=商店5卡, 11=局末结算检测区
    pub fn build_hud_ocr_atlas(img: &DynamicImage) -> RgbaImage {
        let atlas_w = 560u32;
        let atlas_h = ATLAS_SLOT_STRIDE * (ATLAS_SLOT_COUNT as u32);
        let mut atlas = RgbaImage::from_pixel(atlas_w, atlas_h, Rgba([10, 14, 22, 255]));

        let rects: [NormRect; ATLAS_SLOT_COUNT] = [
            ROI_STAGE,
            ROI_GOLD,
            ROI_LEVEL,
            ROI_XP_PROGRESS,
            ROI_HP,
            ROI_OPPONENT_BANNER,
            ROI_SHOP_SLOTS[0],
            ROI_SHOP_SLOTS[1],
            ROI_SHOP_SLOTS[2],
            ROI_SHOP_SLOTS[3],
            ROI_SHOP_SLOTS[4],
            ROI_GAME_OVER_CENTER,
        ];

        for (slot_idx, rect) in rects.iter().enumerate() {
            let crop = rect.crop(img);
            let (cw, ch) = crop.dimensions();
            if cw < 4 || ch < 4 {
                continue;
            }
            let target_h = 64u32;
            let scale = (target_h as f32 / ch as f32).clamp(1.2, 3.6);
            let target_w = ((cw as f32 * scale).round() as u32).clamp(24, atlas_w - 32);
            let scaled = crop
                .resize_exact(target_w, target_h, image::imageops::FilterType::CatmullRom)
                .to_rgba8();

            let y_offset = (slot_idx as u32) * ATLAS_SLOT_STRIDE + 16;
            let x_offset = 16u32;
            for y in 0..target_h {
                for x in 0..target_w {
                    let mut px = *scaled.get_pixel(x, y);
                    // 适度拉高亮金/纯白文字对比度，压暗灰蒙底纹，大幅提升 WinRT 对小号游戏字体的检出率
                    let lum = (px[0] as u32 * 3 + px[1] as u32 * 4 + px[2] as u32) / 8;
                    if lum >= 135 {
                        px[0] = px[0].saturating_add(28);
                        px[1] = px[1].saturating_add(28);
                        px[2] = px[2].saturating_add(28);
                    } else if lum <= 75 {
                        px[0] /= 2;
                        px[1] /= 2;
                        px[2] /= 2;
                    }
                    px[3] = 255;
                    atlas.put_pixel(x_offset + x, y_offset + y, px);
                }
            }
        }
        atlas
    }

    /// 将单次 OCR 返回的 (center_y, text) 行列表精确归位到 12 个 HUD 槽位
    pub fn assign_atlas_lines_to_slots(lines: &[(f32, String)]) -> [String; ATLAS_SLOT_COUNT] {
        let mut slots: [String; ATLAS_SLOT_COUNT] = Default::default();
        for (cy, txt) in lines {
            if *cy < 0.0 || txt.trim().is_empty() {
                continue;
            }
            let idx = (*cy / ATLAS_SLOT_STRIDE as f32).floor() as usize;
            if idx < ATLAS_SLOT_COUNT {
                if !slots[idx].is_empty() {
                    slots[idx].push(' ');
                }
                slots[idx].push_str(txt.trim());
            }
        }
        slots
    }

    /// 判断文字是否包含对局结束结算画面特征（用于对局结束自动清空 HUD 提示面板）
    pub fn detect_game_over_text(raw: &str) -> bool {
        let clean = raw.replace(' ', "");
        const END_MARKERS: &[&str] = &[
            "退出游戏",
            "离开游戏",
            "战绩结算",
            "再来一局",
            "再次游戏",
            "返回大厅",
            "第1名",
            "第2名",
            "第3名",
            "第4名",
            "第5名",
            "第6名",
            "第7名",
            "第8名",
        ];
        END_MARKERS.iter().any(|kw| clean.contains(kw))
    }

    /// 从主视角截图提取经济、等级、经验进度、商店、羁绊、右侧存活玩家名单与当前交手/按 1,2 键查看的对手
    /// （单次拼图批处理极速 OCR，非局内画面绝不污染 BoardState）
    pub fn extract_main_board(
        base_dir: &Path,
        kb: &KnowledgeBase,
        img: &DynamicImage,
        board: &mut BoardState,
    ) -> MainVisionExtract {
        let t0 = Instant::now();
        if !Self::verify_in_game_hud_geometry(img) {
            return MainVisionExtract {
                is_valid_in_game_hud: false,
                summary_note: "未检测到合法的《云顶之弈》局内画面（保持待命空态）".into(),
                ocr_elapsed_ms: t0.elapsed().as_millis(),
                ..Default::default()
            };
        }

        // 单次拼图批处理 OCR：1 次调用拿齐 12 个核心槽位！
        let atlas = Self::build_hud_ocr_atlas(img);
        let ocr_lines = os_native_ocr_lines(base_dir, &atlas);
        let slots = Self::assign_atlas_lines_to_slots(&ocr_lines);

        let max_lvl = kb.max_level() as i32;
        let parsed_stage = parse_stage_str(&slots[0]);
        let parsed_gold = parse_first_int(&slots[1]).filter(|&g| (0..=300).contains(&g));
        let parsed_level = parse_first_int(&slots[2]).filter(|&lvl| (2..=max_lvl).contains(&lvl));
        let parsed_xp_pair = parse_xp_slash_pair(&slots[3]);
        let parsed_hp = parse_first_int(&slots[4]).filter(|&hp| (1..=100).contains(&hp));
        let current_fought_opponent = parse_opponent_banner_name(&slots[5]);

        let mut detected_shop = Vec::new();
        for s_txt in &slots[6..11] {
            if !s_txt.is_empty()
                && let Some(cname) = kb.match_champion_name(s_txt)
            {
                detected_shop.push(cname);
            }
        }

        // 检测是否已弹出对局结束结算画面（检出“退出游戏/离开游戏/第X名”且底部已无商店卡牌）
        if detected_shop.is_empty() && (Self::detect_game_over_text(&slots[11]) || Self::detect_game_over_text(&slots[0])) {
            return MainVisionExtract {
                is_valid_in_game_hud: false,
                is_game_over_screen: true,
                summary_note: "检测到对局结束结算画面".into(),
                ocr_elapsed_ms: t0.elapsed().as_millis(),
                ..Default::default()
            };
        }

        // 局内硬特征门禁：必须检出顶部合法阶段号 X-Y，或底部商店检出合法英雄卡（或海克斯阶段选择）
        let is_aug_hint = matches!(parsed_stage.as_deref(), Some("2-1" | "3-2" | "4-2"));
        let detected_augment_choices = if is_aug_hint || (parsed_stage.is_some() && detected_shop.is_empty()) {
            Self::detect_augment_choices(base_dir, kb, img)
        } else {
            Vec::new()
        };

        let is_in_game = parsed_stage.is_some()
            || detected_shop.len() >= 2
            || (!detected_shop.is_empty() && (parsed_gold.is_some() || parsed_level.is_some()))
            || !detected_augment_choices.is_empty();

        if !is_in_game {
            return MainVisionExtract {
                is_valid_in_game_hud: false,
                summary_note: "当前画面未检出云顶局内阶段号或商店 HUD（已拦截非局内画面）".into(),
                ocr_elapsed_ms: t0.elapsed().as_millis(),
                ..Default::default()
            };
        }

        let prev_stage = board.stage.clone();
        let prev_gold = board.gold;
        let prev_level = board.level;
        let prev_xp_gap = board.xp_to_next_level_gold;

        let mut notes = Vec::new();
        let mut auto_detected_xp_encounter = None;

        if let Some(st) = parsed_stage {
            let prev_major = prev_stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(1);
            let new_major = st.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(1);
            if prev_major >= 3 && (new_major == 1 || st == "2-1") {
                board.active_xp_encounters.clear();
                board.match_dynamic_traits.clear();
                board.dynamic_trait_proc_counts.clear();
                board.unlocked_7_costs.clear();
                board.active_augments.clear();
            }
            board.stage = st;
            notes.push(format!("阶段 {}", board.stage));
        }
        if let Some(g) = parsed_gold {
            board.gold = g;
            notes.push(format!("{}G", board.gold));
        }
        if let Some(lvl) = parsed_level {
            board.level = lvl as u8;
            notes.push(format!("Lv.{}", board.level));
        }
        if let Some((cur_xp, req_xp)) = parsed_xp_pair {
            let new_gap = (req_xp - cur_xp).max(0);
            if is_single_round_advance(&prev_stage, &board.stage)
                && board.level == prev_level
                && board.gold >= prev_gold
                && prev_xp_gap >= new_gap + 4
                && (prev_xp_gap - new_gap) <= 6
                && kb
                    .match_augment_xp_modifiers(&board.active_augments)
                    .iter()
                    .all(|m| m.passive_xp_win == 0)
                && board.active_xp_encounters.is_empty()
                && let Some(enc) = kb
                    .season_rules
                    .xp_rules
                    .season_encounters
                    .iter()
                    .find(|e| e.extra_passive_xp_per_round >= 2)
            {
                board.active_xp_encounters.push(enc.id.clone());
                auto_detected_xp_encounter = Some(enc.name.clone());
                notes.push(format!("🌪️奇遇: {}", enc.name));
            }
            board.xp_to_next_level_gold = new_gap;
        } else if board.level != prev_level && board.level < kb.max_level() {
            board.xp_to_next_level_gold = kb.level_xp_threshold(board.level + 1);
        }
        if let Some(hp) = parsed_hp {
            board.hp = hp;
        }

        // 右侧玩家列表：提取大厅存活对手及各自剩余生命值
        let sidebar_players = Self::ocr_crop(base_dir, &ROI_PLAYER_SIDEBAR.crop(img))
            .map(|raw| parse_sidebar_players(&raw, board.hp))
            .unwrap_or_default();

        if !detected_shop.is_empty() {
            for cname in &detected_shop {
                if kb.season_rules.seven_cost_unlocks.contains_key(cname)
                    && !board.unlocked_7_costs.contains(cname)
                {
                    board.unlocked_7_costs.push(cname.clone());
                }
            }
            notes.push(format!("商店: {}", detected_shop.join("/")));
            board.shop_cards = detected_shop;
        }

        // 右侧伤害统计栏 2D 头像免训练本地哈希扫描 + 0ms 第一性原理反推当前场上羁绊计数
        let recap_units =
            Self::scan_avatar_column_with_stars(kb, &ROI_COMBAT_RECAP_AVATARS.crop(img));
        if !recap_units.is_empty() {
            let names_only: Vec<String> = recap_units.iter().map(|(n, _)| n.clone()).collect();
            notes.push(format!("阵容: {}", names_only.join("/")));
            let mut dedup_names = std::collections::BTreeSet::new();
            let mut derived_traits: BTreeMap<String, u8> = BTreeMap::new();
            for n in &names_only {
                if dedup_names.insert(n.clone())
                    && let Some(ch) = kb.get_champion(n)
                {
                    for tr in &ch.traits {
                        *derived_traits.entry(tr.clone()).or_insert(0) += 1;
                    }
                }
            }
            if !derived_traits.is_empty() {
                board.active_traits = derived_traits;
            }
            board.ally_units = recap_units
                .into_iter()
                .map(|(name, star)| {
                    let range = kb.get_champion(&name).map(|c| c.range).unwrap_or(1);
                    let zone = if range <= 2 {
                        BoardCellZone::FrontLeft
                    } else {
                        BoardCellZone::BackLeft
                    };
                    UnitInstance::new(name, star, zone)
                })
                .collect();
        }

        // 自动被动捕获交战对手 或 玩家按 1 / 2 键上下切换查看的对手棋盘（含 0-OCR 备战席囤牌检测！）
        let mut pvp_enemy_units = Vec::new();
        let mut pvp_enemy_counts = BTreeMap::new();
        if current_fought_opponent.is_some() {
            let enemy_recap =
                Self::scan_avatar_column_with_stars(kb, &ROI_ENEMY_RECAP_AVATARS.crop(img));
            let mut anchor: Option<(u8, String)> = None;
            for (ename, star) in enemy_recap {
                if let Some(ch) = kb.get_champion(&ename) {
                    let copies = match star {
                        3 => 9,
                        2 => 3,
                        _ => 1,
                    };
                    *pvp_enemy_counts.entry(ename.clone()).or_insert(0) += copies;
                    if ch.cost >= 4 && anchor.as_ref().is_none_or(|(c, _)| ch.cost > *c) {
                        anchor = Some((ch.cost, ename.clone()));
                    }
                    let zone = if ch.range <= 2 {
                        BoardCellZone::FrontLeft
                    } else {
                        BoardCellZone::BackRight
                    };
                    pvp_enemy_units.push(UnitInstance::new(ename, star, zone));
                }
            }
            // 若玩家正按 1 / 2 键停留在对手棋盘视角，顺手用 0-OCR 检测该对手备战席高费囤牌！
            let bench_hoard = Self::detect_bench_hoarding_zero_ocr(img);
            if bench_hoard >= 3
                && let Some((_, anchor_name)) = anchor
            {
                let entry = pvp_enemy_counts.entry(anchor_name).or_insert(3);
                *entry = (*entry + bench_hoard).min(9);
            }
        }

        if !detected_augment_choices.is_empty() {
            notes.push(format!("海克斯: {}", detected_augment_choices.join("/")));
        }

        let elapsed = t0.elapsed().as_millis();
        let summary_note = if notes.is_empty() {
            format!("已锁定局内阶段 {} ({elapsed}ms)", board.stage)
        } else {
            format!("{} ({elapsed}ms)", notes.join(" | "))
        };

        MainVisionExtract {
            is_valid_in_game_hud: true,
            is_game_over_screen: false,
            summary_note,
            ocr_elapsed_ms: elapsed,
            sidebar_players,
            current_fought_opponent,
            pvp_enemy_units,
            pvp_enemy_counts,
            detected_augment_choices,
            auto_detected_xp_encounter,
        }
    }

    /// 巡视对手视角抓帧 (按 1/2 键上下切换对手或 Alt+2 高频连拍，0 Token 消耗)
    pub fn extract_opponent_scout(
        base_dir: &Path,
        kb: &KnowledgeBase,
        img: &DynamicImage,
        board: &mut BoardState,
    ) -> ScoutVisionExtract {
        if !Self::verify_in_game_hud_geometry(img) {
            return ScoutVisionExtract::default();
        }
        let atlas = Self::build_hud_ocr_atlas(img);
        let lines = os_native_ocr_lines(base_dir, &atlas);
        let slots = Self::assign_atlas_lines_to_slots(&lines);
        let has_stage = parse_stage_str(&slots[0]).is_some();
        let opponent_name = parse_opponent_banner_name(&slots[5]);

        let mut counts = BTreeMap::new();

        // 0. 方案二优先检测：WeGame 全场战况矩阵面板一图秒扫多家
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

        if !has_stage {
            return ScoutVisionExtract::default();
        }

        // 1. 玩家按 1 / 2 键上下切看单家对手模式（0 OCR 头像扫描 + 备战席银星囤牌聚类）
        let mut recap_units =
            Self::scan_avatar_column_with_stars(kb, &ROI_COMBAT_RECAP_AVATARS.crop(img));
        if recap_units.is_empty() {
            recap_units =
                Self::scan_avatar_column_with_stars(kb, &ROI_ENEMY_RECAP_AVATARS.crop(img));
        }
        let mut highest_cost_anchor: Option<(u8, String)> = None;
        if !recap_units.is_empty() {
            let mut enemy_instances = Vec::new();
            for (name, star) in recap_units {
                if let Some(ch) = kb.get_champion(&name) {
                    let est_copies = match star {
                        3 => 9,
                        2 => 3,
                        _ => 1,
                    };
                    *counts.entry(name.clone()).or_insert(0) += est_copies;
                    if ch.cost >= 4
                        && highest_cost_anchor
                            .as_ref()
                            .is_none_or(|(c, _)| ch.cost > *c || (ch.cost == *c && star >= 2))
                    {
                        highest_cost_anchor = Some((ch.cost, name.clone()));
                    }
                    let zone = if ch.range <= 2 {
                        BoardCellZone::FrontLeft
                    } else {
                        BoardCellZone::BackRight
                    };
                    enemy_instances.push(UnitInstance::new(name, star, zone));
                }
            }
            if !enemy_instances.is_empty() {
                board.enemy_units = enemy_instances;
            }
        }

        let bench_hoard_copies = Self::detect_bench_hoarding_zero_ocr(img);
        if bench_hoard_copies >= 3
            && let Some((_, anchor_name)) = highest_cost_anchor
        {
            let entry = counts.entry(anchor_name).or_insert(3);
            *entry = (*entry + bench_hoard_copies).min(9);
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

    /// 单图扫描 WeGame 全场玩家阵容悬浮面板
    pub fn extract_wegame_lobby_matrix(
        kb: &KnowledgeBase,
        img: &DynamicImage,
    ) -> Vec<(String, Vec<UnitInstance>, BTreeMap<String, i32>)> {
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
                let mut row_units: Vec<(String, u8, u32)> = Vec::new();
                let mut x = 0;
                while x + box_sz <= pw {
                    let sub = panel.crop_imm(x, y0, box_sz, box_sz);
                    if let Some((uname, conf)) = kb.match_avatar_crop(&sub)
                        && conf >= 0.56
                    {
                        let cost = kb.get_champion(&uname).map(|c| c.cost).unwrap_or(1);
                        let star = Self::estimate_avatar_star_zero_ocr(&sub, cost);
                        let is_overlap = row_units
                            .iter()
                            .any(|(prev_n, _, prev_x)| prev_n == &uname && x.saturating_sub(*prev_x) < box_sz);
                        if !is_overlap {
                            row_units.push((uname, star, x));
                        }
                    }
                    x += step_x;
                }
                if row_units.len() >= 3 {
                    let mut u_inst = Vec::new();
                    let mut u_cnts = BTreeMap::new();
                    for (uname, star, _) in row_units {
                        if let Some(ch) = kb.get_champion(&uname) {
                            let est = match star {
                                3 => 9,
                                2 => 3,
                                _ => 1,
                            };
                            *u_cnts.entry(uname.clone()).or_insert(0) += est;
                            let zone = if ch.range <= 2 {
                                BoardCellZone::FrontLeft
                            } else {
                                BoardCellZone::BackRight
                            };
                            u_inst.push(UnitInstance::new(uname, star, zone));
                        }
                    }
                    rows_found.push((format!("面板对手#{}", rows_found.len() + 1), u_inst, u_cnts));
                }
            }
            if rows_found.len() >= 3 {
                return rows_found;
            }
        }
        Vec::new()
    }

    pub fn scan_avatar_column_with_stars(
        kb: &KnowledgeBase,
        col_img: &DynamicImage,
    ) -> Vec<(String, u8)> {
        let (w, h) = col_img.dimensions();
        if w < 18 || h < 40 {
            return Vec::new();
        }
        let box_size = w.min(64);
        let step = (box_size * 3 / 4).max(12);
        let mut found: Vec<(String, u8, u32)> = Vec::new();
        let mut y = 0;
        while y + box_size <= h {
            let sub = col_img.crop_imm(0, y, box_size, box_size);
            if let Some((name, conf)) = kb.match_avatar_crop(&sub)
                && conf >= 0.52
            {
                let is_overlap = found
                    .iter()
                    .any(|(prev_n, _, prev_y)| prev_n == &name && y.saturating_sub(*prev_y) < box_size);
                if !is_overlap {
                    let cost = kb.get_champion(&name).map(|c| c.cost).unwrap_or(1);
                    let star = Self::estimate_avatar_star_zero_ocr(&sub, cost);
                    found.push((name, star, y));
                }
            }
            y += step;
        }
        found.into_iter().map(|(n, s, _)| (n, s)).collect()
    }

    pub fn estimate_avatar_star_zero_ocr(avatar_crop: &DynamicImage, cost: u8) -> u8 {
        let (w, h) = avatar_crop.dimensions();
        if w < 12 || h < 12 {
            return if cost <= 3 { 2 } else { 1 };
        }
        let band_h = (h / 5).max(3);
        let mut silver_bright = 0u32;
        let mut gold_bright = 0u32;
        let mut bronze_px = 0u32;

        for y in (0..band_h).chain(h.saturating_sub(band_h)..h) {
            for x in (w / 6)..(w * 5 / 6) {
                let px = avatar_crop.get_pixel(x, y);
                let (r, g, b) = (px[0] as i32, px[1] as i32, px[2] as i32);
                let max_c = r.max(g).max(b);
                let min_c = r.min(g).min(b);
                if r >= 208 && g >= 210 && b >= 215 && (max_c - min_c) <= 26 {
                    silver_bright += 1;
                } else if r >= 232 && g >= 188 && b <= 105 && (r - b) >= 120 {
                    gold_bright += 1;
                } else if (155..=210).contains(&r) && (95..=148).contains(&g) && b <= 92 && (r - b) >= 65 {
                    bronze_px += 1;
                }
            }
        }

        let area = ((w * 2 / 3) * band_h * 2).max(1);
        if gold_bright * 100 >= area * 8 {
            3
        } else if silver_bright * 100 >= area * 4 {
            2
        } else if bronze_px * 100 >= area * 4 {
            1
        } else if cost <= 3 {
            2
        } else {
            1
        }
    }

    pub fn detect_bench_hoarding_zero_ocr(img: &DynamicImage) -> i32 {
        let (iw, ih) = img.dimensions();
        if iw < 160 || ih < 120 {
            return 0;
        }

        struct OccupiedSlot {
            copies: i32,
            hist: [f32; 24],
        }

        let mut occupied = Vec::new();

        for rect in &ROI_BENCH_SLOTS {
            let slot_img = rect.crop(img);
            let (sw, sh) = slot_img.dimensions();
            if sw < 8 || sh < 12 {
                continue;
            }
            let head_h = (sh * 30 / 100).max(4);

            let mut silver_px = 0u32;
            let mut bronze_px = 0u32;
            let mut hp_bar_px = 0u32;

            for y in 0..head_h {
                for x in 0..sw {
                    let px = slot_img.get_pixel(x, y);
                    let (r, g, b) = (px[0] as i32, px[1] as i32, px[2] as i32);
                    let spread = r.max(g).max(b) - r.min(g).min(b);
                    if r >= 210 && g >= 212 && b >= 218 && spread <= 24 {
                        silver_px += 1;
                    } else if (160..=225).contains(&r) && (100..=165).contains(&g) && b <= 95 && (r - b) >= 65 {
                        bronze_px += 1;
                    } else if (g >= 175 && g > r + 40 && g > b + 40)
                        || (r >= 185 && r > g + 55 && r > b + 55)
                    {
                        hp_bar_px += 1;
                    }
                }
            }

            let head_area = (sw * head_h).max(1);
            let slot_copies = if silver_px * 100 >= head_area * 3 {
                3
            } else if bronze_px * 100 >= head_area * 2 || hp_bar_px * 100 >= head_area * 4 {
                1
            } else {
                0
            };

            if slot_copies == 0 {
                continue;
            }

            let mut hist = [0.0f32; 24];
            for y in head_h..sh {
                for x in (sw / 6)..(sw * 5 / 6) {
                    let px = slot_img.get_pixel(x, y);
                    hist[(px[0] as usize * 8 / 256).min(7)] += 1.0;
                    hist[8 + (px[1] as usize * 8 / 256).min(7)] += 1.0;
                    hist[16 + (px[2] as usize * 8 / 256).min(7)] += 1.0;
                }
            }
            let norm = hist.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-5);
            for v in &mut hist {
                *v /= norm;
            }

            occupied.push(OccupiedSlot {
                copies: slot_copies,
                hist,
            });
        }

        let mut max_cluster_copies = 0;
        for i in 0..occupied.len() {
            let mut cluster_sum = occupied[i].copies;
            for (j, other) in occupied.iter().enumerate() {
                if i == j {
                    continue;
                }
                let cos_sim: f32 = occupied[i]
                    .hist
                    .iter()
                    .zip(other.hist.iter())
                    .map(|(a, b)| a * b)
                    .sum();
                if cos_sim >= 0.88 {
                    cluster_sum += other.copies;
                }
            }
            max_cluster_copies = max_cluster_copies.max(cluster_sum);
        }

        max_cluster_copies
    }

    pub fn ocr_crop(base_dir: &Path, crop: &DynamicImage) -> Option<String> {
        let lines = os_native_ocr_lines(base_dir, &crop.to_rgba8());
        if lines.is_empty() {
            None
        } else {
            Some(
                lines
                    .into_iter()
                    .map(|(_, t)| t)
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        }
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

fn parse_xp_slash_pair(s: &str) -> Option<(i32, i32)> {
    let cleaned: String = s
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '/')
        .collect();
    let (lhs, rhs) = cleaned.split_once('/')?;
    let cur = lhs.parse::<i32>().ok()?;
    let req = rhs.parse::<i32>().ok()?;
    if cur >= 0 && (2..=140).contains(&req) && cur <= req {
        Some((cur, req))
    } else {
        None
    }
}

fn is_single_round_advance(prev: &str, curr: &str) -> bool {
    let p_bytes = prev.as_bytes();
    let c_bytes = curr.as_bytes();
    if p_bytes.len() == 3 && c_bytes.len() == 3 && p_bytes[1] == b'-' && c_bytes[1] == b'-' {
        p_bytes[0] == c_bytes[0] && c_bytes[2] == p_bytes[2] + 1
    } else {
        false
    }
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

// ======================= Windows 10/11 系统原生零体积 WinRT 批处理行坐标中文 OCR =======================
#[cfg(target_os = "windows")]
fn os_native_ocr_lines(_base_dir: &Path, rgba: &RgbaImage) -> Vec<(f32, String)> {
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows::core::HSTRING;

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let engine = Language::CreateLanguage(&HSTRING::from("zh-Hans"))
        .and_then(|l| OcrEngine::TryCreateFromLanguage(&l))
        .or_else(|_| {
            Language::CreateLanguage(&HSTRING::from("zh-CN"))
                .and_then(|l| OcrEngine::TryCreateFromLanguage(&l))
        })
        .or_else(|_| OcrEngine::TryCreateFromUserProfileLanguages());
    let Ok(engine) = engine else {
        return Vec::new();
    };

    let Ok(writer) = DataWriter::new() else {
        return Vec::new();
    };
    if writer.WriteBytes(rgba.as_raw()).is_err() {
        return Vec::new();
    }
    let Ok(buffer) = writer.DetachBuffer() else {
        return Vec::new();
    };

    let Ok(bitmap) = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Rgba8,
        rgba.width() as i32,
        rgba.height() as i32,
        BitmapAlphaMode::Straight,
    ) else {
        return Vec::new();
    };

    let Ok(async_op) = engine.RecognizeAsync(&bitmap) else {
        return Vec::new();
    };
    let Ok(result) = async_op.join() else {
        return Vec::new();
    };
    let Ok(lines) = result.Lines() else {
        return Vec::new();
    };

    let count = lines.Size().unwrap_or(0);
    let mut out = Vec::with_capacity(count as usize);
    for idx in 0..count {
        if let Ok(line) = lines.GetAt(idx)
            && let Ok(txt_h) = line.Text()
        {
            let txt = txt_h.to_string().trim().to_string();
            if txt.is_empty() {
                continue;
            }
            let mut center_y = 0.0f32;
            if let Ok(words) = line.Words()
                && words.Size().unwrap_or(0) > 0
                && let Ok(w0) = words.GetAt(0)
                && let Ok(rect) = w0.BoundingRect()
            {
                center_y = rect.Y + rect.Height * 0.5;
            }
            out.push((center_y, txt));
        }
    }
    out
}

// ======================= macOS 系统原生零体积 Apple Vision 批处理行坐标中文 OCR =======================
#[cfg(target_os = "macos")]
fn os_native_ocr_lines(base_dir: &Path, rgba: &RgbaImage) -> Vec<(f32, String)> {
    use std::fs;
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    let bin_dir = base_dir.join("data").join("bin");
    let helper_bin = bin_dir.join("mac_vision_ocr_v2");

    if !helper_bin.exists() {
        let _ = fs::create_dir_all(&bin_dir);
        let swift_src = bin_dir.join("mac_vision_ocr_v2.swift");
        let code = r#"
import Foundation
import Vision
import AppKit

guard CommandLine.arguments.count > 1 else { exit(0) }
let path = CommandLine.arguments[1]
guard let img = NSImage(contentsOfFile: path),
      let cgImg = img.cgImage(forProposedRect: nil, context: nil, hints: nil) else { exit(0) }
let imgH = Double(cgImg.height)
let req = VNRecognizeTextRequest()
req.recognitionLevel = .fast
req.recognitionLanguages = ["zh-Hans", "en-US"]
let handler = VNImageRequestHandler(cgImage: cgImg, options: [:])
try? handler.perform([req])
for obs in req.results ?? [] {
    if let top = obs.topCandidates(1).first {
        let centerY = (1.0 - Double(obs.boundingBox.midY)) * imgH
        print(String(format: "%.1f\t%@", centerY, top.string))
    }
}
"#;
        if fs::write(&swift_src, code).is_ok() {
            let _ = Command::new("swiftc")
                .args(["-O", swift_src.to_str().unwrap_or(""), "-o", helper_bin.to_str().unwrap_or("")])
                .output();
        }
    }

    if !helper_bin.exists() {
        return Vec::new();
    }

    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_img = bin_dir.join(format!("ocr_atlas_{seq}.png"));
    if DynamicImage::ImageRgba8(rgba.clone()).save(&tmp_img).is_err() {
        return Vec::new();
    }
    let out = Command::new(&helper_bin).arg(&tmp_img).output().ok();
    let _ = fs::remove_file(&tmp_img);

    let Some(out) = out else {
        return Vec::new();
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut result = Vec::new();
    for line in stdout.lines() {
        if let Some((y_str, txt)) = line.split_once('\t') {
            let cy = y_str.trim().parse::<f32>().unwrap_or(0.0);
            let t = txt.trim().to_string();
            if !t.is_empty() {
                result.push((cy, t));
            }
        }
    }
    result
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn os_native_ocr_lines(_base_dir: &Path, _rgba: &RgbaImage) -> Vec<(f32, String)> {
    Vec::new()
}
