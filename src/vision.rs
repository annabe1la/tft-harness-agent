use crate::config::CaptureConfig;
use crate::economy::EconomyEngine;
use crate::kb::KnowledgeBase;
use crate::state::{BoardCellZone, BoardState, UnitInstance};
use base64::Engine;
use image::{DynamicImage, GenericImageView, Rgba, RgbaImage};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

pub const STANDARD_720P_W: u32 = 1280;
pub const STANDARD_720P_H: u32 = 720;

/// `1280×720` 标准画布上由头顶 2D 血条锚定检出的单个棋盘/备战席静止棋子切片（兼供实战识别与 Tab 5 一键点选录模）
#[derive(Debug, Clone)]
pub struct DetectedSpriteCrop {
    pub slot_label: String,
    pub is_bench: bool,
    pub is_enemy: bool,
    pub zone: BoardCellZone,
    pub star: u8,
    pub matched_name: Option<String>,
    pub confidence: f32,
    pub is_ingame_tpl: bool,
    pub items: Vec<String>,
    pub crop_image: DynamicImage,
}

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

/// 顶部阶段号区域（已基于 1280×720 网格实测校准，避开左上横幅与右侧倒计时，留余量兼容选秀/野怪图标偏移）
pub const ROI_STAGE: NormRect = NormRect(0.366, 0.003, 0.461, 0.050);
pub const ROI_OPPONENT_BANNER: NormRect = NormRect(0.515, 0.004, 0.690, 0.058);
/// 底部状态条金币数值区（1280×720 实测 `x=586..668, y=578..612`）
pub const ROI_GOLD: NormRect = NormRect(0.458, 0.803, 0.522, 0.850);
/// 金币栏右侧连胜(暖红橙火焰)/连败(冷蓝冰心)徽章区域（1280×720 实测 `x=678..748, y=576..610`）
pub const ROI_STREAK: NormRect = NormRect(0.530, 0.800, 0.584, 0.847);
/// 底部状态条等级文本区（1280×720 实测 `x=178..244, y=580..608`）
pub const ROI_LEVEL: NormRect = NormRect(0.139, 0.806, 0.191, 0.844);
/// 底部状态条经验进度区（1280×720 实测 `x=248..300, y=580..608`）
pub const ROI_XP_PROGRESS: NormRect = NormRect(0.194, 0.806, 0.234, 0.844);
pub const ROI_HP: NormRect = NormRect(0.908, 0.162, 0.994, 0.232);
pub const ROI_PLAYER_SIDEBAR: NormRect = NormRect(0.860, 0.155, 0.995, 0.825);
/// 左侧官方局内真实激活羁绊文字栏（起始 X 紧贴装备架右侧留隔离带零串格，下界留余量兼容 12 羁绊）
pub const ROI_TRAITS: NormRect = NormRect(0.033, 0.210, 0.148, 0.785);
pub const ROI_GAME_OVER_CENTER: NormRect = NormRect(0.300, 0.360, 0.700, 0.720);
pub const ROI_SHOP_SLOTS: [NormRect; 5] = [
    NormRect(0.248, 0.926, 0.352, 0.992),
    NormRect(0.354, 0.926, 0.458, 0.992),
    NormRect(0.460, 0.926, 0.564, 0.992),
    NormRect(0.566, 0.926, 0.670, 0.992),
    NormRect(0.672, 0.926, 0.776, 0.992),
];
/// 备战席 9 个固定台位区域（`1280×720` 实测 `y=445..560px`，绝不压 `577px` 底部商店黑条 UI；上半 48% 覆盖高矮体型头顶星级/绿血条 `449..490px`，下半 52% 为英雄模型色块区，专供 0-OCR 囤牌追三与切片识别）
pub const ROI_BENCH_SLOTS: [NormRect; 9] = [
    NormRect(0.181, 0.618, 0.243, 0.778),
    NormRect(0.245, 0.618, 0.306, 0.778),
    NormRect(0.308, 0.618, 0.370, 0.778),
    NormRect(0.372, 0.618, 0.433, 0.778),
    NormRect(0.435, 0.618, 0.497, 0.778),
    NormRect(0.499, 0.618, 0.560, 0.778),
    NormRect(0.562, 0.618, 0.624, 0.778),
    NormRect(0.626, 0.618, 0.687, 0.778),
    NormRect(0.689, 0.618, 0.751, 0.778),
];
/// 右侧参战伤害统计面板中的我方与敌方 2D 官方头像列区域
pub const ROI_COMBAT_RECAP_AVATARS: NormRect = NormRect(0.895, 0.210, 0.948, 0.780);
pub const ROI_ENEMY_RECAP_AVATARS: NormRect = NormRect(0.942, 0.210, 0.992, 0.780);
/// 海克斯强化符文三选一中央弹窗左 / 中 / 右三张卡片独立高精度切片区域
pub const ROI_AUGMENT_CARD_SLOTS: [NormRect; 3] = [
    NormRect(0.165, 0.215, 0.382, 0.560),
    NormRect(0.391, 0.215, 0.609, 0.560),
    NormRect(0.618, 0.215, 0.835, 0.560),
];
/// 开局 / 阶段初局内奇遇横幅公告区域（自动嗅探风女奇遇等版本规则）
pub const ROI_ENCOUNTER_BANNER: NormRect = NormRect(0.240, 0.075, 0.760, 0.250);
/// 左侧纵向 10 槽悬浮装备席区域（1280×720 实测 `x=6..38, y=166..540`，与右侧羁绊栏零串格）
pub const ROI_ITEM_RACK: NormRect = NormRect(0.005, 0.231, 0.030, 0.750);
/// 中央装备锻造器三选一 / 四选一选装弹窗区域
pub const ROI_ITEM_ANVIL: NormRect = NormRect(0.175, 0.220, 0.825, 0.540);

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

    /// 将任意客户区截图统一归一化至 FGA 同款 `1280×720` 标准视觉坐标系，彻底消除不同窗口大小对棋子/装备模板尺度的影响
    pub fn normalize_to_720p(img: &DynamicImage) -> DynamicImage {
        let (w, h) = img.dimensions();
        if w == STANDARD_720P_W && h == STANDARD_720P_H {
            img.clone()
        } else {
            img.resize_exact(
                STANDARD_720P_W,
                STANDARD_720P_H,
                image::imageops::FilterType::Triangle,
            )
        }
    }

    /// 按当前配置执行【游戏内容窗口捕获 (WGC 窗口纹理直抓零遮挡优先 + PerMonitorV2 物理对齐 Win32 客户区兜底)】或【全屏屏幕捕获】
    pub fn capture_by_config(cfg: &CaptureConfig) -> Result<CapturedFrameInfo, String> {
        let t0 = Instant::now();
        let kw = if cfg.window_keyword.trim().is_empty() {
            "TFT"
        } else {
            cfg.window_keyword.trim()
        };

        if cfg.source_type != "screen" {
            if let Ok(windows) = xcap::Window::all() {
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
                    if sc > 0
                        && best
                            .as_ref()
                            .is_none_or(|b| sc > b.0 || (sc == b.0 && w * h > b.3 * b.4))
                    {
                        let disp = if !title.trim().is_empty() {
                            title.trim().to_string()
                        } else {
                            app.trim().to_string()
                        };
                        best = Some((sc, win, disp, w, h));
                    }
                }

                if let Some((_, target_win, win_label, ww, wh)) = best {
                    // 1. 首选 WGC / 原生窗口纹理直接捕获（不受桌面其他悬浮窗遮挡影响），剥离标题栏后归一化 1280×720
                    if let Ok(rgba) = target_win.capture_image()
                        && !Self::is_rgba_black_frame(&rgba)
                    {
                        let client_img =
                            Self::strip_window_decorations(DynamicImage::ImageRgba8(rgba));
                        let (cw, ch) = client_img.dimensions();
                        return Ok(CapturedFrameInfo {
                            image: client_img,
                            source_label: format!("WGC游戏客户区: {win_label} ({cw}×{ch})"),
                            capture_ms: t0.elapsed().as_millis(),
                            is_black_frame: false,
                        });
                    }

                    // 2. Windows 零权限 Win32 RiotWindowClass + PerMonitorV2 1:1 物理像素客户区裁剪兜底
                    #[cfg(target_os = "windows")]
                    if let Some((cx, cy, cw, ch, w32_label)) =
                        query_win32_tft_client_screen_rect(kw)
                        && let Ok(monitors) = xcap::Monitor::all()
                    {
                        let center_x = cx + (cw as i32) / 2;
                        let center_y = cy + (ch as i32) / 2;
                        let target_mon = monitors
                            .iter()
                            .find(|m| {
                                let mx = m.x().unwrap_or(0);
                                let my = m.y().unwrap_or(0);
                                let mw = m.width().unwrap_or(0) as i32;
                                let mh = m.height().unwrap_or(0) as i32;
                                center_x >= mx
                                    && center_x < mx + mw
                                    && center_y >= my
                                    && center_y < my + mh
                            })
                            .or_else(|| monitors.first());
                        if let Some(mon) = target_mon
                            && let Ok(mon_rgba) = mon.capture_image()
                        {
                            let mx = mon.x().unwrap_or(0);
                            let my = mon.y().unwrap_or(0);
                            let (mw, mh) = mon_rgba.dimensions();
                            let x0 = (cx - mx).max(0) as u32;
                            let y0 = (cy - my).max(0) as u32;
                            if x0 < mw && y0 < mh {
                                let crop_w = cw.min(mw - x0).max(1);
                                let crop_h = ch.min(mh - y0).max(1);
                                if crop_w >= 480 && crop_h >= 270 {
                                    let client_img = DynamicImage::ImageRgba8(mon_rgba)
                                        .crop_imm(x0, y0, crop_w, crop_h);
                                    if !Self::is_rgba_black_frame(&client_img.to_rgba8()) {
                                        return Ok(CapturedFrameInfo {
                                            image: client_img,
                                            source_label: format!(
                                                "Win32物理客户区: {w32_label} ({crop_w}×{crop_h})"
                                            ),
                                            capture_ms: t0.elapsed().as_millis(),
                                            is_black_frame: false,
                                        });
                                    }
                                }
                            }
                        }
                    }

                    // 3. 跨平台显示器物理区域裁剪兜底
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
                            let raw_cropped =
                                DynamicImage::ImageRgba8(mon_rgba).crop_imm(rel_x, rel_y, cw, ch);
                            let client_img = Self::strip_window_decorations(raw_cropped);
                            let (fw, fh) = client_img.dimensions();
                            let black = Self::is_rgba_black_frame(&client_img.to_rgba8());
                            return Ok(CapturedFrameInfo {
                                image: client_img,
                                source_label: format!(
                                    "游戏窗口区域兜底: {win_label} ({fw}×{fh})"
                                ),
                                capture_ms: t0.elapsed().as_millis(),
                                is_black_frame: black,
                            });
                        }
                    }

                    return Err(format!(
                        "捕获游戏窗口 [{win_label}] 返回黑帧或失败（请确认游戏窗口未最小化）"
                    ));
                }
            }

            // 若 xcap::Window 未枚举到，仍尝试 Win32 RiotWindowClass 直接定位
            #[cfg(target_os = "windows")]
            if let Some((cx, cy, cw, ch, win_label)) = query_win32_tft_client_screen_rect(kw)
                && let Ok(monitors) = xcap::Monitor::all()
                && let Some(mon) = monitors.first()
                && let Ok(mon_rgba) = mon.capture_image()
            {
                let mx = mon.x().unwrap_or(0);
                let my = mon.y().unwrap_or(0);
                let (mw, mh) = mon_rgba.dimensions();
                let x0 = (cx - mx).max(0) as u32;
                let y0 = (cy - my).max(0) as u32;
                if x0 < mw && y0 < mh {
                    let crop_w = cw.min(mw - x0).max(1);
                    let crop_h = ch.min(mh - y0).max(1);
                    if crop_w >= 480 && crop_h >= 270 {
                        let client_img =
                            DynamicImage::ImageRgba8(mon_rgba).crop_imm(x0, y0, crop_w, crop_h);
                        if !Self::is_rgba_black_frame(&client_img.to_rgba8()) {
                            return Ok(CapturedFrameInfo {
                                image: client_img,
                                source_label: format!(
                                    "Win32精准客户区: {win_label} ({crop_w}×{crop_h})"
                                ),
                                capture_ms: t0.elapsed().as_millis(),
                                is_black_frame: false,
                            });
                        }
                    }
                }
            }

            return Err(format!(
                "WindowNotFound:未检测到运行中的游戏窗口（目标: {kw}）"
            ));
        }

        // 全屏屏幕捕获模式（若在全屏屏幕上检测到窗口化 TFT 客户区，同样自动精准裁出无标题栏客户区！）
        #[cfg(target_os = "windows")]
        if let Some((cx, cy, cw, ch, win_label)) = query_win32_tft_client_screen_rect(kw)
            && let Ok(monitors) = xcap::Monitor::all()
        {
            let center_x = cx + (cw as i32) / 2;
            let center_y = cy + (ch as i32) / 2;
            if let Some(mon) = monitors
                .iter()
                .find(|m| {
                    let mx = m.x().unwrap_or(0);
                    let my = m.y().unwrap_or(0);
                    let mw = m.width().unwrap_or(0) as i32;
                    let mh = m.height().unwrap_or(0) as i32;
                    center_x >= mx && center_x < mx + mw && center_y >= my && center_y < my + mh
                })
                && let Ok(mon_rgba) = mon.capture_image()
            {
                let mx = mon.x().unwrap_or(0);
                let my = mon.y().unwrap_or(0);
                let (mw, mh) = mon_rgba.dimensions();
                let x0 = (cx - mx).max(0) as u32;
                let y0 = (cy - my).max(0) as u32;
                if x0 < mw && y0 < mh {
                    let crop_w = cw.min(mw - x0).max(1);
                    let crop_h = ch.min(mh - y0).max(1);
                    if crop_w >= 480 && crop_h >= 270 {
                        let client_img =
                            DynamicImage::ImageRgba8(mon_rgba).crop_imm(x0, y0, crop_w, crop_h);
                        if !Self::is_rgba_black_frame(&client_img.to_rgba8()) {
                            return Ok(CapturedFrameInfo {
                                image: client_img,
                                source_label: format!(
                                    "屏幕内TFT客户区: {win_label} ({crop_w}×{crop_h})"
                                ),
                                capture_ms: t0.elapsed().as_millis(),
                                is_black_frame: false,
                            });
                        }
                    }
                }
            }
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

    /// 自动检测并剥离国服窗口模式下的 Windows 非客户区顶部标题栏（~26-48px）与左右/底部细边框，还原 100% 纯净的游戏客户区
    pub fn strip_window_decorations(img: DynamicImage) -> DynamicImage {
        let (w, h) = img.dimensions();
        if w < 640 || h < 360 {
            return img;
        }

        // 1. 优先匹配标准游戏渲染客户区比例 (16:9 或 16:10) + Windows 标准 DWM 边框与标题栏像素差
        // （注意：1600+8*2=1616、1920+8*2=1936 虽能被16整除得奇数高 909/1089，但真实客户区必为 1600x900 / 1920x1080 等标准偶数分辨率！）
        const STANDARD_WIDTHS: &[u32] = &[1024, 1280, 1360, 1366, 1440, 1600, 1680, 1920, 2560, 3840];
        let mut best_crop: Option<(i32, u32, u32, u32, u32)> = None;
        for aspect in [16.0f32 / 9.0, 16.0 / 10.0] {
            for side_pad in [0u32, 1, 2, 4, 7, 8] {
                if w <= side_pad * 2 + 320 {
                    continue;
                }
                let inner_w = w - side_pad * 2;
                let exact_h = inner_w as f32 / aspect;
                let expected_h = exact_h.round() as u32;
                if (exact_h - expected_h as f32).abs() > 0.65 {
                    continue;
                }
                if h > expected_h {
                    let extra_h = h - expected_h;
                    let bottom_pad = side_pad;
                    if (22..=58).contains(&extra_h) && extra_h > bottom_pad + 18 {
                        let title_h = extra_h - bottom_pad;
                        if title_h + expected_h <= h {
                            let mut score = 10i32;
                            if STANDARD_WIDTHS.contains(&inner_w) {
                                score += 50;
                            }
                            if inner_w % 80 == 0 && expected_h % 10 == 0 {
                                score += 25;
                            }
                            if expected_h % 2 == 0 {
                                score += 10;
                            }
                            if (28..=40).contains(&title_h) {
                                score += 8;
                            }
                            if best_crop.as_ref().is_none_or(|b| score > b.0) {
                                best_crop = Some((score, side_pad, title_h, inner_w, expected_h));
                            }
                        }
                    }
                }
            }
        }
        if let Some((_, sx, ty, cw, ch)) = best_crop {
            return img.crop_imm(sx, ty, cw, ch);
        }

        // 2. 像素扫描兜底：若窗口处于非标比例，但顶部 22..46px 为水平极平坦的 Windows 纯白/深色标题栏，在突变分界线处自动切除
        let row_flatness = |y: u32| -> f32 {
            let mut diff_sum = 0.0f32;
            let x_start = w * 20 / 100;
            let x_end = w * 75 / 100;
            let step = ((x_end - x_start) / 24).max(1);
            let mut prev = img.get_pixel(x_start, y);
            let mut n = 0.0f32;
            let mut x = x_start + step;
            while x < x_end {
                let cur = img.get_pixel(x, y);
                diff_sum += (cur[0] as f32 - prev[0] as f32).abs()
                    + (cur[1] as f32 - prev[1] as f32).abs()
                    + (cur[2] as f32 - prev[2] as f32).abs();
                prev = cur;
                n += 1.0;
                x += step;
            }
            diff_sum / n.max(1.0)
        };

        if row_flatness(8) < 3.0 && row_flatness(16) < 3.0 {
            for y in 22..=48u32.min(h / 4) {
                if row_flatness(y) > 16.0 {
                    return img.crop_imm(0, y, w, h - y);
                }
            }
        }

        img
    }

    /// 全自动屏幕物理差分反推引擎（零手动勾选）：
    /// 基于实时捕获的前后帧 `(阶段, 等级, 差XP, 金币, 左侧羁绊, 三选一海克斯候选)` 自动反推：
    /// 1) 买经验汇率 (4G=6XP 升级咯 / 3G=4XP 上进心)；
    /// 2) 跨回合真实被动涨经验斜率 (风女奇遇 / 巴德木灵 / 清晰头脑 / 3真实伤害等超出 +2XP 的部分)；
    /// 3) 高息上限 (70G/100G 对冲基金/投资策略)、禁息补给与超额打钱速率；
    /// 4) 三选一海克斯选定关闭后的首帧自动匹配入账（含《羁绊天梯》《对冲基金》《升级咯！》及各羁绊之徽）。
    #[allow(clippy::too_many_arguments)]
    pub fn infer_screen_economy_deltas(
        kb: &KnowledgeBase,
        board: &mut BoardState,
        prev_stage: &str,
        prev_level: u8,
        prev_xp_gap: i32,
        prev_gold: i32,
        prev_traits: &BTreeMap<String, u8>,
        detected_augment_choices: &[String],
    ) -> Vec<String> {
        let mut logs = Vec::new();
        let max_lvl = kb.max_level();

        // 计算前后两帧之间真实获得的经验值点数（兼容同级增长与跨级升级）
        let total_xp_gained = if board.level == prev_level {
            (prev_xp_gap - board.xp_to_next_level_gold).max(0)
        } else if board.level == prev_level + 1 && prev_xp_gap > 0 {
            let new_req = if board.level < max_lvl {
                kb.level_xp_threshold(board.level + 1)
            } else {
                0
            };
            let cur_in_new = (new_req - board.xp_to_next_level_gold).max(0);
            prev_xp_gap + cur_in_new
        } else {
            0
        };

        // 1. 同阶段内按 F 买经验汇率自动锁定 (-4G/+6XP => 4G=6XP；-3G/+4XP => 3G=4XP)
        if board.stage == prev_stage
            && prev_stage != "1-1"
            && prev_gold > board.gold
            && total_xp_gained > 0
        {
            let spent = prev_gold - board.gold;
            if spent % 4 == 0 && total_xp_gained == (spent / 4) * 6 && (1..=6).contains(&(spent / 4)) {
                if board.inferred_buy_xp_rate != Some((4, 6)) {
                    board.inferred_buy_xp_rate = Some((4, 6));
                    logs.push("⚡自动感知汇率: 4G=6XP".to_string());
                }
            } else if spent % 3 == 0
                && total_xp_gained == (spent / 3) * 4
                && (1..=6).contains(&(spent / 3))
                && board.inferred_buy_xp_rate != Some((3, 4))
            {
                board.inferred_buy_xp_rate = Some((3, 4));
                logs.push("⚡自动感知汇率: 3G=4XP".to_string());
            }
        }

        // 2. 跨单回合自然推进：自动感知真实被动涨经验斜率（含买牌场景下的模 4 不变量检测！）& 高息上限 (70G/100G)
        if is_single_round_advance(prev_stage, &board.stage) {
            let base_passive = kb.season_rules.xp_rules.base_passive_xp_per_round;
            let buy_xp_step = board
                .inferred_buy_xp_rate
                .map(|(_, x)| x)
                .unwrap_or(kb.season_rules.xp_rules.base_buy_xp)
                .max(4);
            // 物理守恒判定：
            // (a) 若金币未减少 (board.gold >= prev_gold + 2)，玩家本轮大概率未按 F；
            // (b) 更强模数不变量：即便玩家本轮花钱买了商店棋子导致 board.gold < prev_gold，
            //     在常规 +2XP/轮 + 按 k 次 F(+4k XP) 下，总涨经验只能是 2, 6, 10, 14... (恒满足 (gain - 2) % 4 == 0)！
            //     一旦测出 total_xp_gained 落在 {3, 4, 5}（如风女奇遇涨 4XP、耐心学习/清晰头脑涨 5XP），
            //     100% 证明存在独立于买牌之外的每回合额外被动经验！
            let impossible_by_normal_f_press = (3..=5).contains(&total_xp_gained)
                && (total_xp_gained - base_passive) % buy_xp_step != 0;
            let no_f_press_by_gold =
                board.gold >= prev_gold + 2 && (base_passive + 1..=10).contains(&total_xp_gained);

            if impossible_by_normal_f_press || no_f_press_by_gold {
                let extra_xp = (total_xp_gained - base_passive) as f32;
                // 若当前尚未激活版本经验奇遇且恰好多涨了 >=2 XP，优先自动点亮对应赛季经验奇遇（如风女奇遇）
                if extra_xp >= 1.9
                    && board.active_xp_encounters.is_empty()
                    && kb
                        .match_augment_xp_modifiers(&board.active_augments)
                        .iter()
                        .all(|m| m.passive_xp_win == 0)
                    && let Some(enc) = kb
                        .season_rules
                        .xp_rules
                        .season_encounters
                        .iter()
                        .find(|e| (e.extra_passive_xp_per_round as f32 - extra_xp).abs() <= 0.6)
                {
                    board.active_xp_encounters.push(enc.id.clone());
                    logs.push(format!(
                        "🌪️自动识别局内奇遇: {}(+{}XP/轮)",
                        enc.name, enc.extra_passive_xp_per_round
                    ));
                }

                let already_enc_xp: i32 = kb
                    .season_rules
                    .xp_rules
                    .season_encounters
                    .iter()
                    .filter(|e| board.active_xp_encounters.contains(&e.id))
                    .map(|e| e.extra_passive_xp_per_round)
                    .sum();
                let already_aug_xp: i32 = kb
                    .match_augment_xp_modifiers(&board.active_augments)
                    .iter()
                    .map(|m| m.passive_xp_win)
                    .sum();
                let known_extra = (already_enc_xp + already_aug_xp) as f32;

                if extra_xp > known_extra + 0.2 {
                    let residual = extra_xp - known_extra;
                    board.measured_extra_xp_per_round = if board.measured_extra_xp_per_round < 0.1 {
                        residual
                    } else {
                        (board.measured_extra_xp_per_round * 0.5 + residual * 0.5).min(6.0)
                    };
                    logs.push(format!(
                        "📡自动感知额外经验: +{:.1}XP/轮",
                        board.measured_extra_xp_per_round + known_extra
                    ));
                }
            }

            if !EconomyEngine::is_pve_stage(prev_stage)
                && board.level == prev_level
                && board.gold > prev_gold
            {
                let actual_delta = board.gold - prev_gold;
                let st_bonus = kb.season_rules.econ_rules.streak_bonus_for(board.streak_count);
                let win_c = if board.streak_count > 0 {
                    kb.season_rules.econ_rules.pvp_win_coin
                } else {
                    0
                };
                let net_above_base = actual_delta - (5 + st_bonus + win_c);
                // 若存款 >= 60G 且实测净利息收入 >= 6G，说明本局突破 50G 封顶（如对冲基金 10 息或投资策略 7 息）
                if prev_gold >= 60 && (6..=13).contains(&net_above_base) {
                    let cap = if prev_gold >= 80 && net_above_base >= 8 {
                        10
                    } else if net_above_base >= 7 {
                        10
                    } else {
                        7
                    };
                    if board.inferred_max_interest.unwrap_or(5) < cap {
                        board.inferred_max_interest = Some(cap);
                        logs.push(format!("💰自动解锁高息上限: {}G({}0G满息)", cap, cap));
                    }
                }
            }
        }

        // 3. 海克斯三选一候选暂存 & 弹窗关闭后首帧自动匹配归档入账（含《羁绊天梯》《对冲基金》《升级咯！》及纹章）
        if !detected_augment_choices.is_empty() {
            board.pending_augment_choices = detected_augment_choices.to_vec();
        } else if !board.pending_augment_choices.is_empty() {
            let pending = std::mem::take(&mut board.pending_augment_choices);
            let mut matched_aug: Option<String> = None;

            // 检查左侧羁绊栏是否比选海克斯前凭空多出新羁绊或人数+1（纹章 / 羁绊天梯赠送随机纹章特征）
            let mut newly_added_traits: Vec<String> = Vec::new();
            for (tr, &cnt) in &board.active_traits {
                if cnt > prev_traits.get(tr).copied().unwrap_or(0) {
                    newly_added_traits.push(tr.clone());
                }
            }

            if !newly_added_traits.is_empty() {
                for cand in &pending {
                    if newly_added_traits.iter().any(|tr| cand.contains(tr)) {
                        matched_aug = Some(cand.clone());
                        break;
                    }
                }
                if matched_aug.is_none()
                    && let Some(ladder) = pending
                        .iter()
                        .find(|c| c.contains("羁绊天梯") || c.contains("羁绊树") || c.contains("羁绊追踪"))
                {
                    matched_aug = Some(ladder.clone());
                }
            }

            if matched_aug.is_none() && board.gold >= prev_gold + 12 {
                matched_aug = pending
                    .iter()
                    .find(|c| {
                        c.contains("对冲基金")
                            || c.contains("金币")
                            || c.contains("贪财")
                            || c.contains("投资")
                            || c.contains("摇钱树")
                    })
                    .cloned();
            }

            if matched_aug.is_none() && (total_xp_gained >= 8 || board.level > prev_level) {
                matched_aug = pending
                    .iter()
                    .find(|c| {
                        c.contains("新纪元")
                            || c.contains("升级咯")
                            || c.contains("上进心")
                            || c.contains("汤匙")
                            || c.contains("知识")
                    })
                    .cloned();
            }

            if matched_aug.is_none()
                && pending.iter().any(|c| c.contains("花到上头"))
                && (board.gold >= prev_gold + 3 && board.gold <= prev_gold + 9)
            {
                matched_aug = pending.iter().find(|c| c.contains("花到上头")).cloned();
                board.inferred_disable_interest = true;
            }

            // 若选后场上或野怪奖励池刚出现了某候选对应的专属英雄，自动锁定英雄专属强化
            if matched_aug.is_none() {
                for cand in &pending {
                    if let (crate::kb::AugmentTacticalCategory::HeroSpecific(hero), _, _, _) =
                        kb.classify_augment_semantics(cand)
                        && (board.ally_units.iter().any(|u| u.name == hero)
                            || board.orb_reward_units.contains(&hero))
                    {
                        matched_aug = Some(cand.clone());
                        break;
                    }
                }
            }

            // 兜底自动入账：若未发生暴涨金币/经验/新增羁绊（说明玩家选的是《珠光莲花》《飞升》等即时战力/装备强化），
            // 自动筛掉本应触发暴涨金币/经验但实际没触发的纯经济符文，归档最契合的战力/装备候选，绝不漏记！
            if matched_aug.is_none() {
                let non_burst_candidates: Vec<String> = pending
                    .iter()
                    .filter(|c| *c != "海克斯强化三选一")
                    .filter(|c| {
                        let (cat, aug_opt, _, _) = kb.classify_augment_semantics(c);
                        let desc = aug_opt.map(|a| a.desc.as_str()).unwrap_or("");
                        let expects_big_gold =
                            matches!(cat, crate::kb::AugmentTacticalCategory::PureEconomy)
                                && (desc.contains("20金币")
                                    || desc.contains("24金币")
                                    || desc.contains("33金币")
                                    || desc.contains("对冲基金"));
                        let expects_emblem =
                            matches!(cat, crate::kb::AugmentTacticalCategory::TraitEmblem(_));
                        !expects_big_gold && !expects_emblem
                    })
                    .cloned()
                    .collect();
                if let Some(best_combat) = non_burst_candidates.first() {
                    matched_aug = Some(best_combat.clone());
                }
            }

            if let Some(chosen) = matched_aug
                && !board.active_augments.contains(&chosen)
            {
                logs.push(format!("✨自动归档已选海克斯: {chosen}"));
                board.active_augments.push(chosen);
            }
        }

        logs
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
        let resized = Self::normalize_to_720p(img);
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
            let target_h = if slot_idx == 0 { 72u32 } else { 64u32 };
            let max_scale = if slot_idx == 0 { 4.2f32 } else { 3.6f32 };
            let scale = (target_h as f32 / ch as f32).clamp(1.2, max_scale);
            let max_w = if slot_idx == 0 { 252u32 } else { atlas_w - 32 };
            let target_w = ((cw as f32 * scale).round() as u32).clamp(24, max_w);
            let scaled = crop
                .resize_exact(target_w, target_h, image::imageops::FilterType::Triangle)
                .to_rgba8();

            let y_offset = (slot_idx as u32) * ATLAS_SLOT_STRIDE + 12;
            let x_offset = 16u32;

            if slot_idx == 0 {
                // 槽位 0（顶部阶段号）：计算自适应亮度分布，左半放平滑高对比图，右半并排放留白边框白底黑字反相图（同一次 OCR 双保险！）
                let mut min_lum = 255u32;
                let mut max_lum = 0u32;
                let mut sum_lum = 0u64;
                for p in scaled.pixels() {
                    let l = (p[0] as u32 * 3 + p[1] as u32 * 4 + p[2] as u32) / 8;
                    min_lum = min_lum.min(l);
                    max_lum = max_lum.max(l);
                    sum_lum += l as u64;
                }
                let avg_lum = (sum_lum / (target_w as u64 * target_h as u64).max(1)) as u32;
                let span = (max_lum.saturating_sub(min_lum)).max(24) as f32;
                let pivot = ((avg_lum + max_lum) / 2).max(avg_lum + 10) as f32;

                // 右侧白底静音背景板（带 6px 白色留白框，显著提升 WinRT 中文 OCR 对短数字串识别率）
                let inv_x0 = 288u32;
                for by in y_offset.saturating_sub(6)..(y_offset + target_h + 6).min(atlas_h) {
                    for bx in inv_x0.saturating_sub(6)..(inv_x0 + target_w + 6).min(atlas_w) {
                        atlas.put_pixel(bx, by, Rgba([246, 248, 252, 255]));
                    }
                }

                for y in 0..target_h {
                    for x in 0..target_w {
                        let raw_px = *scaled.get_pixel(x, y);
                        let lum = (raw_px[0] as u32 * 3 + raw_px[1] as u32 * 4 + raw_px[2] as u32) / 8;
                        // 左半：平滑线性对比拉伸（保留字体边缘抗锯齿灰阶，避免硬二值化锯齿）
                        let norm = ((lum as f32 - min_lum as f32) / span).clamp(0.0, 1.0);
                        let smooth = (norm.powf(1.35) * 255.0).round().clamp(8.0, 255.0) as u8;
                        atlas.put_pixel(
                            x_offset + x,
                            y_offset + y,
                            Rgba([smooth, smooth, smooth, 255]),
                        );

                        // 右半：自适应白底黑字平滑反相（字越亮 -> 越接近深墨黑 15；背景越暗 -> 越接近纯白 248）
                        let fg_strength = ((lum as f32 - (pivot - span * 0.22)) / (span * 0.45))
                            .clamp(0.0, 1.0);
                        let ink = (248.0 - fg_strength * 232.0).round().clamp(14.0, 248.0) as u8;
                        if inv_x0 + x < atlas_w {
                            atlas.put_pixel(
                                inv_x0 + x,
                                y_offset + y,
                                Rgba([ink, ink, ink, 255]),
                            );
                        }
                    }
                }
            } else {
                for y in 0..target_h {
                    for x in 0..target_w {
                        let mut px = *scaled.get_pixel(x, y);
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
        let parsed_stage = Self::parse_stage_robust(&slots[0]);
        let parsed_gold = parse_first_int(&slots[1]).filter(|&g| (0..=300).contains(&g));
        let parsed_level = parse_first_int(&slots[2]).filter(|&lvl| (2..=max_lvl).contains(&lvl));
        let parsed_xp_pair = parse_xp_slash_pair(&slots[3]);
        let parsed_hp = parse_first_int(&slots[4]).filter(|&hp| (1..=100).contains(&hp));
        let current_fought_opponent = parse_opponent_banner_name(&slots[5]);
        let is_viewing_away_board = slots[5].contains("正在观看")
            || slots[11].contains("回到主场")
            || slots[11].contains("返回主场");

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

        // 局内硬特征门禁：必须检出顶部合法阶段号 X-Y，或底部商店检出合法英雄卡（或海克斯/装备锻造器阶段选择）
        let has_shop_cards = !detected_shop.is_empty();
        let is_aug_hint = matches!(parsed_stage.as_deref(), Some("2-1" | "3-2" | "4-2"));
        let detected_augment_choices = if is_aug_hint || (parsed_stage.is_some() && !has_shop_cards) {
            Self::detect_augment_choices(base_dir, kb, img)
        } else {
            Vec::new()
        };
        let detected_anvil_items = if !has_shop_cards && detected_augment_choices.is_empty() && parsed_stage.is_some() {
            Self::detect_anvil_item_choices(base_dir, kb, img)
        } else {
            Vec::new()
        };

        let is_in_game = parsed_stage.is_some()
            || detected_shop.len() >= 2
            || (has_shop_cards && (parsed_gold.is_some() || parsed_level.is_some()))
            || !detected_augment_choices.is_empty()
            || detected_anvil_items.len() >= 2;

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
        let prev_hp = board.hp;
        let prev_shop = board.shop_cards.clone();
        let prev_traits = board.active_traits.clone();

        let mut notes = Vec::new();
        let mut auto_detected_xp_encounter = None;

        // 局内开局或阶段切换出现奇遇公告横幅时，直接秒级匹配版本奇遇（无需等下一轮算 ΔXP）
        if board.active_xp_encounters.is_empty()
            && (matches!(parsed_stage.as_deref(), Some("1-1" | "1-2" | "2-1")) || !has_shop_cards)
            && let Some(enc_txt) = Self::ocr_crop(base_dir, &ROI_ENCOUNTER_BANNER.crop(img))
            && let Some((enc_id, enc_name)) = kb.match_encounter_from_ocr_text(&enc_txt)
        {
            board.active_xp_encounters.push(enc_id);
            auto_detected_xp_encounter = Some(enc_name.clone());
            notes.push(format!("🌪️奇遇: {enc_name}"));
        }

        if let Some(st) = parsed_stage
            && Self::accept_stage_transition(&prev_stage, &st)
        {
            let prev_major = prev_stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(1);
            let new_major = st.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(1);
            if prev_major >= 3 && (new_major == 1 || st == "2-1") {
                board.clear_match_ephemeral_state();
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
            board.xp_to_next_level_gold = new_gap;
        } else if board.level != prev_level && board.level < kb.max_level() {
            board.xp_to_next_level_gold = kb.level_xp_threshold(board.level + 1);
        }
        // 右侧玩家列表：扫描整列 OCR 行坐标，优先按「向左突出高亮行」定位玩家本人真实血量，彻底避免名次下降后误读第 1 名 100 血！
        let sidebar_crop = ROI_PLAYER_SIDEBAR.crop(img);
        let sidebar_rgba = sidebar_crop.to_rgba8();
        let sidebar_ocr_lines = os_native_ocr_lines(base_dir, &sidebar_rgba);
        let resolved_self_hp = resolve_self_hp_from_sidebar(
            &sidebar_rgba,
            &sidebar_ocr_lines,
            parsed_hp,
            prev_hp,
            &prev_stage,
            &board.stage,
        );
        if let Some(hp) = resolved_self_hp {
            board.hp = hp;
        }
        board.record_current_stage_hp();

        let sidebar_raw_joined = sidebar_ocr_lines
            .iter()
            .map(|(_, t)| t.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let sidebar_players = if sidebar_raw_joined.is_empty() {
            Vec::new()
        } else {
            parse_sidebar_players(&sidebar_raw_joined, board.hp)
        };

        // 双通道连胜/连败追踪 + 跨回合实测超额打钱速率感知：
        if prev_stage != "1-1" && board.stage != prev_stage {
            let prev_was_pve = EconomyEngine::is_pve_stage(&prev_stage);
            if !prev_was_pve && prev_stage >= "2-1".to_string() {
                if board.hp < prev_hp {
                    board.streak_count = if board.streak_count < 0 {
                        board.streak_count - 1
                    } else {
                        -1
                    };
                } else {
                    board.streak_count = if board.streak_count > 0 {
                        board.streak_count + 1
                    } else {
                        1
                    };
                }
            }
            // 用金币旁火苗(暖橙红) / 冰心(冷蓝)色彩极性做二次正负号校验
            if let Some(sign) = Self::detect_streak_badge_polarity(img) {
                if sign > 0 && board.streak_count < 0 {
                    board.streak_count = 2;
                } else if sign < 0 && board.streak_count > 0 {
                    board.streak_count = -2;
                }
            }
            // 若发生单回合自然推进且未卖卡/买经验，观测是否持续获得超额打钱金币
            if is_single_round_advance(&prev_stage, &board.stage)
                && !prev_was_pve
                && board.level == prev_level
                && board.gold > prev_gold
            {
                let base_int = (prev_gold / 10).clamp(0, 5);
                let st_bonus = kb.season_rules.econ_rules.streak_bonus_for(board.streak_count);
                let win_c = if board.streak_count > 0 { 1 } else { 0 };
                let expected_natural = 5 + base_int + st_bonus + win_c;
                let actual_delta = board.gold - prev_gold;
                if actual_delta > expected_natural && actual_delta <= expected_natural + 8 {
                    let extra = (actual_delta - expected_natural) as f32;
                    board.measured_extra_gold_per_round =
                        (board.measured_extra_gold_per_round * 0.5 + extra * 0.5).min(6.0);
                }
            }
        }
        if board.streak_count.abs() >= 2 {
            notes.push(if board.streak_count > 0 {
                format!("🔥{}连胜", board.streak_count)
            } else {
                format!("❄️{}连败", board.streak_count.abs())
            });
        }

        // 0-Token 商店消费买牌增量追踪：支持买完最后一张牌变全空槽，只要同阶段内金币减少额与消失卡牌费用吻合即入账！
        if board.stage == prev_stage
            && !prev_shop.is_empty()
            && detected_shop.len() < prev_shop.len()
            && prev_gold > board.gold
        {
            let spent = prev_gold - board.gold;
            if (1..=21).contains(&spent) {
                let mut rem_prev = prev_shop.clone();
                for cur_card in &detected_shop {
                    if let Some(pos) = rem_prev.iter().position(|x| x == cur_card) {
                        rem_prev.remove(pos);
                    }
                }
                let disappeared_cost: i32 = rem_prev
                    .iter()
                    .map(|n| kb.get_champion(n).map(|c| c.cost as i32).unwrap_or(0))
                    .sum();
                if disappeared_cost > 0 && disappeared_cost == spent {
                    for bought in rem_prev {
                        if kb.unit_econ_modifiers.contains_key(&bought)
                            && !board.active_econ_units.contains(&bought)
                        {
                            board.active_econ_units.push(bought.clone());
                        }
                        *board.tracked_purchased_units.entry(bought).or_insert(0) += 1;
                    }
                }
            }
        }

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
        } else if has_shop_cards || parsed_gold.is_some() {
            board.shop_cards.clear();
        }

        // 统一归一化至 FGA 同款 1280×720 标准视觉画布，用于静态模板仓 ZNCC 识别棋盘与备战席棋子/装备
        let canvas_720p = Self::normalize_to_720p(img);
        let mut pvp_enemy_units = Vec::new();
        let mut pvp_enemy_counts = BTreeMap::new();

        // 在玩家主场视角（绝不因顶部 VS 交手横幅而误跳过！仅在明确按 1/2 切去客场观战时跳过）实时同步我方羁绊、装备席、备战席野怪掉卡与场上棋子
        if !is_viewing_away_board {
            let trait_crop = ROI_TRAITS.crop(img);
            let (tw, th) = trait_crop.dimensions();
            if tw >= 24 && th >= 60 {
                let enlarged_traits =
                    trait_crop.resize(tw * 2, th * 2, image::imageops::FilterType::Triangle);
                if let Some(raw_tr_txt) = Self::ocr_crop(base_dir, &enlarged_traits) {
                    let all_obs = kb.match_all_observed_traits_from_ocr(&raw_tr_txt);
                    if !all_obs.is_empty() {
                        board.all_observed_traits = all_obs;
                    }
                    let real_traits = kb.match_active_traits_from_ocr(&raw_tr_txt);
                    if !real_traits.is_empty() {
                        let tr_summary: Vec<String> = real_traits
                            .iter()
                            .take(4)
                            .map(|(k, v)| format!("{v}{k}"))
                            .collect();
                        notes.push(format!("羁绊: {}", tr_summary.join("/")));
                        board.active_traits = real_traits;
                    }
                    // 通道 A：多羁绊唯一交集反推未经商店购买的野怪法球奖励棋子 / 开局初始棋子（91.4% 棋子羁绊组合全库唯一）
                    let known_now = board.owned_unit_copies();
                    let inferred_rewards = kb.infer_unpurchased_reward_units_from_traits(
                        &board.all_observed_traits,
                        &known_now,
                    );
                    if !inferred_rewards.is_empty() {
                        let mut newly_added = Vec::new();
                        for ru in inferred_rewards {
                            if !board.orb_reward_units.contains(&ru) {
                                if kb.unit_econ_modifiers.contains_key(&ru)
                                    && !board.active_econ_units.contains(&ru)
                                {
                                    board.active_econ_units.push(ru.clone());
                                }
                                newly_added.push(ru.clone());
                                board.orb_reward_units.push(ru);
                            }
                        }
                        if !newly_added.is_empty() {
                            notes.push(format!("🎁羁绊反推新卡: {}", newly_added.join("/")));
                        }
                    }
                }
            }

            // 通道 B：1280×720 静态模板仓 ZNCC 直接扫描我方棋盘与备战席 9 台位（含备战席未上场的野怪掉落棋子 + 场上星级 & 头顶 2D 装备！）
            let sprite_hits = Self::scan_720p_board_and_bench_sprites(
                kb,
                &canvas_720p,
                &board.all_observed_traits,
            );
            let mut bench_found = Vec::new();
            let mut board_allies = Vec::new();
            let mut board_enemies = Vec::new();
            for hit in sprite_hits {
                let Some(uname) = hit.matched_name else {
                    continue;
                };
                if hit.is_enemy {
                    let mut u = UnitInstance::new(uname.clone(), hit.star, hit.zone);
                    u.items = hit.items;
                    *pvp_enemy_counts.entry(uname).or_insert(0) += u.copies_equivalent();
                    board_enemies.push(u);
                } else if hit.is_bench {
                    if !board.tracked_purchased_units.contains_key(&uname)
                        && !board.orb_reward_units.contains(&uname)
                    {
                        board.orb_reward_units.push(uname.clone());
                    }
                    bench_found.push(uname);
                } else {
                    if !board.tracked_purchased_units.contains_key(&uname)
                        && !board.orb_reward_units.contains(&uname)
                    {
                        board.orb_reward_units.push(uname.clone());
                    }
                    let mut u = UnitInstance::new(uname, hit.star, hit.zone);
                    u.items = hit.items;
                    board_allies.push(u);
                }
            }
            if !bench_found.is_empty() {
                notes.push(format!("备战席: {}", bench_found.join("/")));
                board.bench_units = bench_found;
            }
            if !board_allies.is_empty() {
                let ally_brief: Vec<String> = board_allies
                    .iter()
                    .take(5)
                    .map(|u| format!("{}★{}", u.star, u.name))
                    .collect();
                notes.push(format!("场上: {}", ally_brief.join("/")));
                board.ally_units = board_allies;
            }
            if !board_enemies.is_empty() {
                board.enemy_units = board_enemies.clone();
                pvp_enemy_units = board_enemies;
            }

            // 通道 C：若右侧恰好切在【战斗伤害统计栏】，用 2D 头像列做交叉补全
            if sidebar_players.is_empty()
                && board.ally_units.is_empty()
                && !board.all_observed_traits.is_empty()
            {
                let my_recap =
                    Self::scan_avatar_column_with_stars(kb, &ROI_COMBAT_RECAP_AVATARS.crop(img));
                let mut verified_allies = Vec::new();
                for (uname, star) in my_recap {
                    if let Some(ch) = kb.get_champion(&uname)
                        && ch.traits.iter().any(|t| board.all_observed_traits.contains_key(t))
                    {
                        if !board.orb_reward_units.contains(&uname)
                            && !board.tracked_purchased_units.contains_key(&uname)
                        {
                            board.orb_reward_units.push(uname.clone());
                        }
                        let zone = if ch.range <= 2 {
                            BoardCellZone::FrontCenter
                        } else {
                            BoardCellZone::BackRight
                        };
                        verified_allies.push(UnitInstance::new(uname, star, zone));
                    }
                }
                if !verified_allies.is_empty() {
                    board.ally_units = verified_allies;
                }
            }

            // 左侧装备席 0-Token 离线图标指纹扫描（统一基于 720p 标准画布）
            let rack_items = Self::scan_item_bench_zero_token(kb, &canvas_720p);
            if !rack_items.is_empty() {
                for it in &rack_items {
                    if kb.item_econ_modifiers.contains_key(it)
                        && !board.active_econ_items.contains(it)
                    {
                        board.active_econ_items.push(it.clone());
                    }
                }
                let brief: Vec<String> = rack_items.iter().take(5).cloned().collect();
                notes.push(format!("🎒装备席: {}", brief.join("+")));
                board.item_bench = rack_items;
            }

            if !detected_anvil_items.is_empty() {
                notes.push(format!("⚒️锻造器: {}", detected_anvil_items.join("/")));
                board.pending_anvil_items = detected_anvil_items;
            } else if has_shop_cards && !board.pending_anvil_items.is_empty() {
                board.pending_anvil_items.clear();
            }
        } else {
            // 玩家按 1 / 2 键切换到对手客场棋盘视角：用 720p 静态模板直接识别对手棋盘与备战席棋子，并检测囤牌追三
            let opp_hits =
                Self::scan_720p_board_and_bench_sprites(kb, &canvas_720p, &BTreeMap::new());
            for hit in opp_hits {
                if let Some(uname) = hit.matched_name {
                    let mut u = UnitInstance::new(uname.clone(), hit.star, hit.zone);
                    u.items = hit.items;
                    *pvp_enemy_counts.entry(uname).or_insert(0) += u.copies_equivalent();
                    if !hit.is_bench {
                        pvp_enemy_units.push(u);
                    }
                }
            }
            if !pvp_enemy_units.is_empty() {
                board.enemy_units = pvp_enemy_units.clone();
            }
            let bench_hoard = Self::detect_bench_hoarding_zero_ocr(&canvas_720p);
            if bench_hoard >= 5 && pvp_enemy_counts.values().all(|&c| c < 5) {
                let opp_trait_crop = ROI_TRAITS.crop(img);
                if let Some(opp_tr_raw) = Self::ocr_crop(base_dir, &opp_trait_crop) {
                    let opp_traits = kb.match_active_traits_from_ocr(&opp_tr_raw);
                    if let Some((top_tr, _)) = opp_traits.iter().max_by_key(|(_, c)| *c)
                        && let Some(anchor_ch) = kb
                            .champions
                            .iter()
                            .filter(|c| c.cost == 4 && c.traits.contains(top_tr))
                            .max_by_key(|c| c.hp_by_star[1] as i32)
                    {
                        pvp_enemy_counts.insert(anchor_ch.name.clone(), bench_hoard.min(8));
                    }
                }
            }
        }

        if !detected_augment_choices.is_empty() {
            notes.push(format!("海克斯: {}", detected_augment_choices.join("/")));
        }

        // 全自动屏幕差分物理反推（买经验汇率、跨轮真实涨XP斜率、高息上限/禁息、超额打钱及三选一海克斯选定自动归档）
        let inferred_notes = Self::infer_screen_economy_deltas(
            kb,
            board,
            &prev_stage,
            prev_level,
            prev_xp_gap,
            prev_gold,
            &prev_traits,
            &detected_augment_choices,
        );
        for inf_n in inferred_notes {
            if auto_detected_xp_encounter.is_none() && inf_n.contains("奇遇") {
                auto_detected_xp_encounter = Some(inf_n.clone());
            }
            notes.push(inf_n);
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

        // 1. 玩家按 1 / 2 键上下切看单家对手模式：优先用 1280×720 静态模板仓 ZNCC 识别对手棋盘与备战席棋子（无需打开右侧伤害面板！）
        let canvas_720p = Self::normalize_to_720p(img);
        let sprite_hits = Self::scan_720p_board_and_bench_sprites(kb, &canvas_720p, &BTreeMap::new());
        let mut highest_cost_anchor: Option<(u8, String)> = None;
        let mut enemy_instances = Vec::new();
        for hit in sprite_hits {
            if let Some(name) = hit.matched_name
                && let Some(ch) = kb.get_champion(&name)
            {
                let est_copies = match hit.star {
                    3 => 9,
                    2 => 3,
                    _ => 1,
                };
                *counts.entry(name.clone()).or_insert(0) += est_copies;
                if ch.cost >= 4
                    && highest_cost_anchor
                        .as_ref()
                        .is_none_or(|(c, _)| ch.cost > *c || (ch.cost == *c && hit.star >= 2))
                {
                    highest_cost_anchor = Some((ch.cost, name.clone()));
                }
                if !hit.is_bench {
                    let mut u = UnitInstance::new(name, hit.star, hit.zone);
                    u.items = hit.items;
                    enemy_instances.push(u);
                }
            }
        }

        // 若右侧恰好开了伤害统计头像列，补充交叉识别
        if enemy_instances.is_empty() {
            let mut recap_units =
                Self::scan_avatar_column_with_stars(kb, &ROI_COMBAT_RECAP_AVATARS.crop(img));
            if recap_units.is_empty() {
                recap_units =
                    Self::scan_avatar_column_with_stars(kb, &ROI_ENEMY_RECAP_AVATARS.crop(img));
            }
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
        }
        if !enemy_instances.is_empty() {
            board.enemy_units = enemy_instances;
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
    /// 采用「左 / 中 / 右三张独立卡片纵向高对比拼图单次批处理 OCR」，既保持单次系统调用低延迟又大幅提升三卡完整识别率！
    pub fn detect_augment_choices(base_dir: &Path, kb: &KnowledgeBase, img: &DynamicImage) -> Vec<String> {
        let slot_stride = 150u32;
        let atlas_w = 540u32;
        let mut card_atlas = RgbaImage::from_pixel(atlas_w, slot_stride * 3, Rgba([12, 16, 26, 255]));
        let mut any_valid_crop = false;

        for (idx, rect) in ROI_AUGMENT_CARD_SLOTS.iter().enumerate() {
            let crop = rect.crop(img);
            let (cw, ch) = crop.dimensions();
            if cw < 20 || ch < 20 {
                continue;
            }
            any_valid_crop = true;
            let target_w = (atlas_w - 24).min((cw * 2).max(260));
            let target_h = (slot_stride - 16).min((ch * target_w / cw.max(1)).max(72));
            let scaled = crop
                .resize_exact(target_w, target_h, image::imageops::FilterType::Triangle)
                .to_rgba8();
            let y0 = (idx as u32) * slot_stride + 8;
            for y in 0..target_h {
                for x in 0..target_w {
                    let mut px = *scaled.get_pixel(x, y);
                    let lum = (px[0] as u32 * 3 + px[1] as u32 * 4 + px[2] as u32) / 8;
                    if lum >= 130 {
                        px[0] = px[0].saturating_add(30);
                        px[1] = px[1].saturating_add(30);
                        px[2] = px[2].saturating_add(30);
                    } else if lum <= 75 {
                        px[0] /= 2;
                        px[1] /= 2;
                        px[2] /= 2;
                    }
                    px[3] = 255;
                    card_atlas.put_pixel(12 + x, y0 + y, px);
                }
            }
        }

        if !any_valid_crop {
            return Vec::new();
        }

        let lines = os_native_ocr_lines(base_dir, &card_atlas);
        if lines.is_empty() {
            return Vec::new();
        }

        let mut card_texts: [String; 3] = Default::default();
        let mut all_joined = String::new();
        for (cy, txt) in &lines {
            let slot = ((*cy / slot_stride as f32).floor() as usize).min(2);
            if !card_texts[slot].is_empty() {
                card_texts[slot].push(' ');
            }
            card_texts[slot].push_str(txt.trim());
            all_joined.push(' ');
            all_joined.push_str(txt.trim());
        }

        let mut matched = Vec::new();
        // 先逐张卡片独立提取，严格保留左 -> 中 -> 右物理位置顺序
        for slot_txt in &card_texts {
            for name in kb.match_augments_from_ocr_text(slot_txt) {
                if !matched.contains(&name) {
                    matched.push(name);
                    break;
                }
            }
        }
        // 若某张卡跨行落入全图汇总文本，补齐漏网项
        if matched.len() < 3 {
            for name in kb.match_augments_from_ocr_text(&all_joined) {
                if !matched.contains(&name) {
                    matched.push(name);
                    if matched.len() >= 3 {
                        break;
                    }
                }
            }
        }

        if matched.is_empty() && (all_joined.contains("强化符文") || all_joined.contains("选择1个")) {
            matched.push("海克斯强化三选一".into());
        }
        matched
    }

    /// 嗅探当前画面是否弹出了野怪/海克斯【装备锻造器】三选一 / 四选一面板，提取候选装备列表
    pub fn detect_anvil_item_choices(
        base_dir: &Path,
        kb: &KnowledgeBase,
        img: &DynamicImage,
    ) -> Vec<String> {
        let Some(txt) = Self::ocr_crop(base_dir, &ROI_ITEM_ANVIL.crop(img)) else {
            return Vec::new();
        };
        let found = kb.match_items_from_ocr(&txt);
        if found.len() >= 2 {
            found.into_iter().take(4).collect()
        } else {
            Vec::new()
        }
    }

    /// 0-Token 扫描屏幕左侧纵向 10 槽装备架（兼容散件、成装、金铲铲/金锅锅与转职纹章，支持不同槽位同名多件计数）
    pub fn scan_item_bench_zero_token(kb: &KnowledgeBase, img: &DynamicImage) -> Vec<String> {
        if kb.item_icon_sigs.is_empty() {
            return Vec::new();
        }
        let rack = ROI_ITEM_RACK.crop(img);
        let (rw, rh) = rack.dimensions();
        if rw < 14 || rh < 80 {
            return Vec::new();
        }
        let box_sz = ((rw as f32 * 0.78) as u32).clamp(14, 52).min(rw);
        let x0 = (rw.saturating_sub(box_sz)) / 2;
        let step_y = (box_sz * 3 / 5).max(8);

        let mut raw_hits: Vec<(u32, f32, String)> = Vec::new();
        let mut y = 0;
        while y + box_sz <= rh {
            let sub = rack.crop_imm(x0, y, box_sz, box_sz);
            if let Some((iname, conf)) = kb.match_item_icon_crop(&sub)
                && conf >= 0.66
            {
                // 纵向 NMS 非极大值抑制：同一个物理槽位（间距 < box_sz * 0.85）只保留置信度最高的那一帧；跨槽位允许同名散件（如两把大剑）并存！
                if let Some(last) = raw_hits.last_mut()
                    && y.saturating_sub(last.0) < (box_sz * 85 / 100).max(10)
                {
                    if conf > last.1 {
                        *last = (y, conf, iname);
                    }
                } else {
                    raw_hits.push((y, conf, iname));
                }
            }
            y += step_y;
        }
        raw_hits.into_iter().take(10).map(|(_, _, n)| n).collect()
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
                        && conf >= 0.72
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
                && conf >= 0.72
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
            let head_h = (sh * 48 / 100).max(4);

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

    /// 0-OCR 扫描金币栏右侧连胜(暖红橙火焰)/连败(冷蓝冰心)徽章极性：返回 Some(1)=连胜火焰，Some(-1)=连败冷蓝，None=无显著高连徽章
    pub fn detect_streak_badge_polarity(img: &DynamicImage) -> Option<i32> {
        let crop = ROI_STREAK.crop(img);
        let (w, h) = crop.dimensions();
        if w < 8 || h < 8 {
            return None;
        }
        let mut fire_warm = 0u32;
        let mut ice_cold = 0u32;
        for y in 0..h {
            for x in 0..w {
                let px = crop.get_pixel(x, y);
                let (r, g, b) = (px[0] as i32, px[1] as i32, px[2] as i32);
                if r >= 205 && g >= 85 && b <= 95 && (r - b) >= 115 {
                    fire_warm += 1;
                } else if b >= 180 && (b - r) >= 55 && g >= 110 {
                    ice_cold += 1;
                }
            }
        }
        let area = (w * h).max(1);
        if fire_warm * 100 >= area * 8 && fire_warm > ice_cold * 2 {
            Some(1)
        } else if ice_cold * 100 >= area * 8 && ice_cold > fire_warm * 2 {
            Some(-1)
        } else {
            None
        }
    }

    /// `1280×720` 标准画布下头顶 2D 血条锚定棋盘 + 备战席 9 槽静止棋子、星级与穿戴 2D 装备扫描器：
    /// 1) 无需打开右侧伤害面板，直接识别我方棋盘、备战席未上场野怪掉落棋子、以及对手棋盘棋子；
    /// 2) 同时返回 `DetectedSpriteCrop` 切片清单，供 Tab 5「看视频 / 截图点选一键记录模板」直接展示与落盘。
    pub fn scan_720p_board_and_bench_sprites(
        kb: &KnowledgeBase,
        img_any: &DynamicImage,
        observed_ally_traits: &BTreeMap<String, u8>,
    ) -> Vec<DetectedSpriteCrop> {
        let canvas = Self::normalize_to_720p(img_any);
        let rgba = canvas.to_rgba8();
        let (w, h) = rgba.dimensions();
        if w < STANDARD_720P_W || h < STANDARD_720P_H {
            return Vec::new();
        }

        // 由左侧已观测羁绊构造我方场上棋子优先候选子集（备战席野怪掉卡不受此限制，直接扫全库）
        let ally_trait_candidates: BTreeSet<String> = if observed_ally_traits.is_empty() {
            BTreeSet::new()
        } else {
            kb.champions
                .iter()
                .filter(|c| c.traits.iter().any(|t| observed_ally_traits.contains_key(t)))
                .map(|c| c.name.clone())
                .collect()
        };

        let is_ally_hp_px = |p: &Rgba<u8>| -> bool {
            let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
            (g >= 155 && g > r + 32 && g > b + 20)
                || (g >= 175 && b >= 145 && r <= 120)
        };
        let is_enemy_hp_px = |p: &Rgba<u8>| -> bool {
            let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
            r >= 170 && r > g + 42 && r > b + 42
        };

        // 校验血条上下 2..4px 至少一侧存在深色描边/暗底，拦截青绿色棋盘草地等大面积皮肤误检
        let has_hp_bar_dark_border = |x_start: u32, x_end: u32, bar_y: u32| -> bool {
            let x0 = x_start.min(w.saturating_sub(1));
            let x1 = x_end.min(w);
            if x1 <= x0 {
                return false;
            }
            let is_dark = |px: &Rgba<u8>| -> bool {
                let lum = 0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32;
                lum <= 85.0
            };
            let check_up = bar_y >= 3;
            let check_dn = bar_y + 4 < h;
            let y_up = bar_y.saturating_sub(3);
            let y_dn = (bar_y + 4).min(h.saturating_sub(1));
            let mut total = 0u32;
            let mut dark_hits = 0u32;
            let mut x = x0;
            while x < x1 {
                total += 1;
                if (check_up && is_dark(rgba.get_pixel(x, y_up)))
                    || (check_dn && is_dark(rgba.get_pixel(x, y_dn)))
                {
                    dark_hits += 1;
                }
                x += 4;
            }
            total > 0 && dark_hits * 10 >= total * 6
        };

        let detect_star_around_bar = |cx: u32, bar_y: u32| -> u8 {
            let x0 = cx.saturating_sub(36);
            let x1 = (cx + 12).min(w);
            let y0 = bar_y.saturating_sub(8);
            let y1 = (bar_y + 10).min(h);
            let (mut gold_px, mut silver_px, mut bronze_px) = (0u32, 0u32, 0u32);
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = rgba.get_pixel(x, y);
                    let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
                    let spread = r.max(g).max(b) - r.min(g).min(b);
                    if r >= 228 && g >= 182 && b <= 105 && (r - b) >= 115 {
                        gold_px += 1;
                    } else if r >= 210 && g >= 212 && b >= 216 && spread <= 22 {
                        silver_px += 1;
                    } else if (155..=222).contains(&r)
                        && (96..=162).contains(&g)
                        && b <= 94
                        && (r - b) >= 62
                    {
                        bronze_px += 1;
                    }
                }
            }
            if gold_px >= 14 {
                3
            } else if silver_px >= 12 {
                2
            } else if bronze_px >= 8 {
                1
            } else {
                1
            }
        };

        let scan_overhead_items = |cx: u32, bar_top_y: u32| -> Vec<String> {
            if kb.item_icon_sigs.is_empty() || bar_top_y < 20 {
                return Vec::new();
            }
            // 兼容 1 件(居中)、2 件(双格对称) 与 3 件(三格并排) 及左侧星级徽章偏移：采用 4px 水平微步进 + 1D NMS 对齐图标正中心
            let box_s = 17u32;
            let mut raw_hits: Vec<(i32, f32, String)> = Vec::new();
            for dy in [20u32, 17u32] {
                let iy0 = bar_top_y.saturating_sub(dy);
                let mut dx = -26i32;
                while dx <= 20 {
                    let ix0 = (cx as i32 + dx - (box_s as i32 / 2))
                        .clamp(0, (w - box_s) as i32) as u32;
                    let sub = canvas.crop_imm(ix0, iy0, box_s, box_s.min(h - iy0));
                    if let Some((iname, conf)) = kb.match_item_icon_crop(&sub)
                        && conf >= 0.64
                    {
                        if let Some(existing) =
                            raw_hits.iter_mut().find(|(prev_dx, _, _)| (dx - *prev_dx).abs() < 14)
                        {
                            if conf > existing.1 {
                                *existing = (dx, conf, iname);
                            }
                        } else {
                            raw_hits.push((dx, conf, iname));
                        }
                    }
                    dx += 4;
                }
            }
            raw_hits.sort_by_key(|(dx, _, _)| *dx);
            raw_hits.into_iter().take(3).map(|(_, _, n)| n).collect()
        };

        let mut results = Vec::new();

        // ---------------- A. 扫描备战席 9 个固定台位 (100% 覆盖未上场野怪掉落棋子) ----------------
        for (slot_idx, rect) in ROI_BENCH_SLOTS.iter().enumerate() {
            let sx1 = ((rect.0 * w as f32) as u32).min(w - 8);
            let sy1 = ((rect.1 * h as f32) as u32).min(h - 12);
            let sx2 = ((rect.2 * w as f32) as u32).clamp(sx1 + 8, w);
            let sy2 = ((rect.3 * h as f32) as u32).clamp(sy1 + 12, h);
            let sw = sx2 - sx1;
            let sh = sy2 - sy1;
            let head_end = sy1 + (sh * 48 / 100).max(8);

            let mut best_bar_row: Option<(u32, u32)> = None;
            let mut star_badge_px = 0u32;
            for y in sy1..head_end {
                let mut row_hp = 0u32;
                let mut row_min_x = sx2;
                let mut row_max_x = sx1;
                for x in sx1..sx2 {
                    let p = rgba.get_pixel(x, y);
                    if is_ally_hp_px(p) || is_enemy_hp_px(p) {
                        row_hp += 1;
                        row_min_x = row_min_x.min(x);
                        row_max_x = row_max_x.max(x);
                    } else {
                        let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
                        let spread = r.max(g).max(b) - r.min(g).min(b);
                        if (r >= 212 && g >= 214 && b >= 218 && spread <= 22)
                            || ((160..=225).contains(&r)
                                && (100..=165).contains(&g)
                                && b <= 92
                                && (r - b) >= 65)
                        {
                            star_badge_px += 1;
                        }
                    }
                }
                if row_hp >= 14
                    && has_hp_bar_dark_border(row_min_x, row_max_x + 1, y)
                    && best_bar_row.as_ref().is_none_or(|(_, cnt)| row_hp >= *cnt)
                {
                    best_bar_row = Some((y, row_hp));
                }
            }

            if best_bar_row.is_none() && star_badge_px < 18 {
                continue;
            }
            let cx = sx1 + sw / 2;
            let bar_y = best_bar_row.map(|(y, _)| y).unwrap_or(sy1 + 10);
            let star = detect_star_around_bar(cx, bar_y);
            let items = scan_overhead_items(cx, bar_y.saturating_sub(3));

            let crop_w = 58u32.min(sw);
            let crop_x0 = cx.saturating_sub(crop_w / 2).min(w - crop_w);
            let crop_y0 = (bar_y + 3).min(h.saturating_sub(24));
            let crop_h = (sy2.saturating_sub(crop_y0)).clamp(24, 64).min(h - crop_y0);
            let unit_crop = canvas.crop_imm(crop_x0, crop_y0, crop_w, crop_h);

            // 备战席棋子可能尚未上场（不在左侧羁绊栏），因此不传 candidate_filter 扫全库 sprites/
            let matched = kb.match_sprite_crop(&unit_crop, None);
            results.push(DetectedSpriteCrop {
                slot_label: format!("备战席#{}", slot_idx + 1),
                is_bench: true,
                is_enemy: false,
                zone: BoardCellZone::BackLeft,
                star,
                matched_name: matched.as_ref().map(|(n, _, _)| n.clone()),
                confidence: matched.as_ref().map(|(_, c, _)| *c).unwrap_or(0.0),
                is_ingame_tpl: matched.as_ref().is_some_and(|(_, _, ig)| *ig),
                items,
                crop_image: unit_crop,
            });
        }

        // ---------------- B. 扫描 1280×720 棋盘主战区 (y: 92..442, x: 224..1036) 2D 水平血条锚点 ----------------
        // (cx, bar_bottom_y, strength, is_enemy)
        let mut raw_bars: Vec<(u32, u32, u32, bool)> = Vec::new();
        for y in (92u32..442).step_by(2) {
            let mut x = 224u32;
            while x < 1036 {
                let p = rgba.get_pixel(x, y);
                let ally_hit = is_ally_hp_px(p);
                let enemy_hit = !ally_hit && is_enemy_hp_px(p);
                if !ally_hit && !enemy_hit {
                    x += 2;
                    continue;
                }
                let start_x = x;
                let mut run_hits = 0u32;
                let mut gap = 0u32;
                while x < 1044 && gap <= 4 {
                    let px = rgba.get_pixel(x, y);
                    let ok = if ally_hit {
                        is_ally_hp_px(px)
                    } else {
                        is_enemy_hp_px(px)
                    };
                    if ok {
                        run_hits += 1;
                        gap = 0;
                    } else {
                        gap += 1;
                    }
                    x += 1;
                }
                let span = x.saturating_sub(gap).saturating_sub(start_x);
                if (20..=78).contains(&span)
                    && run_hits >= 16
                    && has_hp_bar_dark_border(start_x, start_x + span, y)
                {
                    let cx = start_x + span / 2;
                    raw_bars.push((cx, y + 2, run_hits, enemy_hit));
                }
            }
        }

        // 2D NMS 非极大值抑制：合并同一名棋子多行血条像素（间距 < 36px 合并取底边）
        raw_bars.sort_by(|a, b| b.2.cmp(&a.2));
        let mut kept_bars: Vec<(u32, u32, bool)> = Vec::new();
        for (cx, by, _str, is_en) in raw_bars {
            if let Some(existing) = kept_bars.iter_mut().find(|(ex, ey, e_en)| {
                *e_en == is_en && cx.abs_diff(*ex) < 36 && by.abs_diff(*ey) < 28
            }) {
                existing.1 = existing.1.max(by);
            } else if kept_bars.len() < 22 {
                kept_bars.push((cx, by, is_en));
            }
        }
        kept_bars.sort_by_key(|(cx, by, is_en)| (!*is_en, *by, *cx));

        for (idx, (cx, bar_bottom_y, is_enemy)) in kept_bars.into_iter().enumerate() {
            let star = detect_star_around_bar(cx, bar_bottom_y.saturating_sub(2));
            let items = scan_overhead_items(cx, bar_bottom_y.saturating_sub(5));
            let crop_w = 60u32;
            let crop_h = 64u32;
            let x0 = cx.saturating_sub(crop_w / 2).min(w - crop_w);
            let y0 = (bar_bottom_y + 2).min(h - crop_h);
            let unit_crop = canvas.crop_imm(x0, y0, crop_w, crop_h);

            let matched = if !is_enemy && !ally_trait_candidates.is_empty() {
                kb.match_sprite_crop(&unit_crop, Some(&ally_trait_candidates))
                    .or_else(|| kb.match_sprite_crop(&unit_crop, None))
            } else {
                kb.match_sprite_crop(&unit_crop, None)
            };

            let is_front = if is_enemy {
                bar_bottom_y >= 185
            } else {
                bar_bottom_y < 392
            };
            let zone = if cx < 465 {
                if is_front {
                    BoardCellZone::FrontLeft
                } else {
                    BoardCellZone::BackLeft
                }
            } else if cx > 785 {
                if is_front {
                    BoardCellZone::FrontRight
                } else {
                    BoardCellZone::BackRight
                }
            } else if is_front {
                BoardCellZone::FrontCenter
            } else {
                BoardCellZone::BackCenter
            };

            results.push(DetectedSpriteCrop {
                slot_label: if is_enemy {
                    format!("敌方棋盘#{}", idx + 1)
                } else {
                    format!("我方{}", zone.label())
                },
                is_bench: false,
                is_enemy,
                zone,
                star,
                matched_name: matched.as_ref().map(|(n, _, _)| n.clone()),
                confidence: matched.as_ref().map(|(_, c, _)| *c).unwrap_or(0.0),
                is_ingame_tpl: matched.as_ref().is_some_and(|(_, _, ig)| *ig),
                items,
                crop_image: unit_crop,
            });
        }

        results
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

    /// 强鲁棒阶段号解析：兼容全/半角破折号、中圆点、空格分隔及常见 OCR 数字近形错字 (I/l/| -> 1, Z -> 2, S -> 5)，并严格校验云顶合法阶段表
    pub fn parse_stage_robust(raw: &str) -> Option<String> {
        parse_stage_str(raw)
    }

    /// 合法阶段时序推进校验：拦截单帧 OCR 误识造成的同一局内阶段倒退或跨 2+ 大阶段的异常乱跳
    pub fn accept_stage_transition(prev: &str, candidate: &str) -> bool {
        let Some((cmaj, cmin)) = split_stage_nums(candidate) else {
            return false;
        };
        if prev.is_empty() || prev == "1-1" {
            return true;
        }
        let Some((pmaj, pmin)) = split_stage_nums(prev) else {
            return true;
        };
        if (cmaj, cmin) == (pmaj, pmin) {
            return true;
        }
        // 允许旧局结束后开启新局回到 1-x 或 2-1
        if pmaj >= 3 && (cmaj == 1 || (cmaj == 2 && cmin == 1)) {
            return true;
        }
        // 同一局内单调前进，且单次采样跨度不超过 1 个大阶段
        if cmaj == pmaj && cmin > pmin {
            return true;
        }
        if cmaj == pmaj + 1 {
            return true;
        }
        false
    }
}

fn split_stage_nums(st: &str) -> Option<(u8, u8)> {
    let b = st.as_bytes();
    if b.len() == 3 && b[1] == b'-' && b[0].is_ascii_digit() && b[2].is_ascii_digit() {
        Some((b[0] - b'0', b[2] - b'0'))
    } else {
        None
    }
}

fn map_ocr_stage_digit(c: char) -> Option<u8> {
    match c {
        '1'..='8' => Some((c as u8) - b'0'),
        '１'..='８' => Some((c as u32 - '０' as u32) as u8),
        'I' | 'l' | '|' | '丨' | '!' | '一' => Some(1),
        'Z' | 'z' | '二' => Some(2),
        '三' => Some(3),
        '四' => Some(4),
        'S' | 's' | '五' => Some(5),
        '六' => Some(6),
        '七' => Some(7),
        'B' | '八' => Some(8),
        _ => None,
    }
}

fn is_valid_tft_stage(major: u8, minor: u8) -> bool {
    match major {
        1 => (1..=4).contains(&minor),
        2..=7 => (1..=7).contains(&minor),
        _ => false,
    }
}

fn is_stage_separator_char(c: char) -> bool {
    // 特别包含简体中文汉字 '一' (U+4E00)：Windows zh-Hans 中文 OCR 极易把 "2-3" 中间的短横杠识别为 "2一3"！
    matches!(
        c,
        '-' | '—' | '–' | '－' | '−' | 'ｰ' | '~' | '_' | '·' | '•' | ':' | '.' | '/' | '一'
    )
}

pub(crate) fn parse_stage_str(s: &str) -> Option<String> {
    // 预处理：压缩分隔符两侧可能出现的零散空格（如 "2 - 3" 或 "2 一 3" -> "2-3" / "2一3"）
    let raw_chars: Vec<char> = s.chars().collect();
    let mut compact: Vec<char> = Vec::with_capacity(raw_chars.len());
    let mut idx = 0;
    while idx < raw_chars.len() {
        if raw_chars[idx] == ' '
            && ((!compact.is_empty() && is_stage_separator_char(*compact.last().unwrap()))
                || (idx + 1 < raw_chars.len() && is_stage_separator_char(raw_chars[idx + 1])))
        {
            idx += 1;
            continue;
        }
        compact.push(raw_chars[idx]);
        idx += 1;
    }

    if compact.len() < 3 {
        return None;
    }
    // 第一轮：匹配显式连字符/分隔符（含汉字 '一'，如 "2一3" -> "2-3"，"一-2" -> "1-2"）
    for i in 0..compact.len().saturating_sub(2) {
        let sep = compact[i + 1];
        if is_stage_separator_char(sep)
            && let (Some(maj), Some(min)) = (
                map_ocr_stage_digit(compact[i]),
                map_ocr_stage_digit(compact[i + 2]),
            )
            && is_valid_tft_stage(maj, min)
            && (i == 0 || !compact[i - 1].is_ascii_digit())
            && (i + 3 >= compact.len() || !compact[i + 3].is_ascii_digit())
        {
            return Some(format!("{maj}-{min}"));
        }
    }
    // 第二轮兜底：OCR 漏掉细短横线读成单空格（如 "3 2" 或 "4 1"）
    for i in 0..raw_chars.len().saturating_sub(2) {
        if raw_chars[i + 1] == ' '
            && let (Some(maj), Some(min)) = (
                map_ocr_stage_digit(raw_chars[i]),
                map_ocr_stage_digit(raw_chars[i + 2]),
            )
            && is_valid_tft_stage(maj, min)
            && (i == 0 || !raw_chars[i - 1].is_ascii_alphanumeric())
            && (i + 3 >= raw_chars.len() || !raw_chars[i + 3].is_ascii_alphanumeric())
        {
            return Some(format!("{maj}-{min}"));
        }
    }
    None
}

/// 从右侧 8 人血量侧边栏中精准识别玩家本人真实血量：
/// 利用云顶 UI 中「玩家本人血量条向左突出且带高亮边框」的几何特征，并结合同局生命值连续性过滤榜首 100 血误读。
pub(crate) fn resolve_self_hp_from_sidebar(
    sidebar_rgba: &RgbaImage,
    ocr_lines: &[(f32, String)],
    fallback_top_hp: Option<i32>,
    prev_hp: i32,
    prev_stage: &str,
    cur_stage: &str,
) -> Option<i32> {
    let is_new_game = prev_stage == "1-1"
        || cur_stage == "1-1"
        || cur_stage == "1-2"
        || (prev_stage.starts_with(['3', '4', '5', '6']) && cur_stage.starts_with(['1', '2']));
    let max_plausible_hp = if is_new_game || prev_hp <= 0 || prev_hp >= 100 {
        100
    } else {
        // 同局内除个别回血强化(+2~3HP)外血量单调不增，绝不可能从 76 突然跳回榜首的 100！
        (prev_hp + 6).min(100)
    };

    let (sw, sh) = sidebar_rgba.dimensions();
    if sw >= 24 && sh >= 80 && !ocr_lines.is_empty() {
        let mut candidates: Vec<(f32, i32)> = Vec::new();
        // 扫描每行 OCR 文本对应的左侧 0..24% 突出区亮度与色彩活跃度（非本人行左侧为棋盘暗背景，本人高亮行向左伸出）
        let probe_w = (sw * 24 / 100).max(4);
        // 暖金外边框检测右界严格止于 68%，避开右侧圆形头像内部人脸区域
        let border_x_end = (sw * 68 / 100).clamp(probe_w, sw);
        let is_warm_gold_border = |p: &Rgba<u8>| -> bool {
            let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
            r >= 195 && (145..=222).contains(&g) && b <= 110 && (r - b) >= 95 && r >= g + 15
        };
        for (cy, txt) in ocr_lines {
            let Some(hp) = parse_last_int(txt).filter(|&v| (1..=100).contains(&v)) else {
                continue;
            };
            if hp > max_plausible_hp {
                continue;
            }
            let y0 = (*cy as i32 - 10).max(0) as u32;
            let y1 = (*cy as i32 + 10).clamp(1, sh as i32) as u32;
            let mut bright_score = 0.0f32;
            let mut gold_hits = 0.0f32;
            let mut gold_samples = 0.0f32;
            let mut samples = 0.0f32;
            for y in y0..y1 {
                for x in 0..probe_w {
                    let p = sidebar_rgba.get_pixel(x, y);
                    let lum = 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32;
                    let sat = (p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2])) as f32;
                    if lum >= 135.0 || (lum >= 95.0 && sat >= 55.0) {
                        bright_score += 1.0 + sat * 0.01;
                    }
                    if is_warm_gold_border(p) {
                        gold_hits += 1.0;
                    }
                    gold_samples += 1.0;
                    samples += 1.0;
                }
            }
            // 叠加右侧头像前血量/高亮过渡区的上下外边框暖金描边特征
            let top_band_end = (y0 + 3).min(y1);
            let bot_band_start = y1.saturating_sub(3).max(y0);
            for y in (y0..top_band_end).chain(bot_band_start..y1) {
                for x in probe_w..border_x_end {
                    if is_warm_gold_border(sidebar_rgba.get_pixel(x, y)) {
                        gold_hits += 1.0;
                    }
                    gold_samples += 1.0;
                }
            }
            let protrusion_density = bright_score / samples.max(1.0);
            let gold_border_bonus = ((gold_hits / gold_samples.max(1.0)) * 0.35).min(0.20);
            // 综合左侧突出高亮密度、暖金外边框特征与同局血量邻近连续性
            let continuity_bonus = if !is_new_game && prev_hp < 100 {
                let diff = (prev_hp - hp).abs();
                if diff <= 18 {
                    0.18 - (diff as f32 * 0.006)
                } else {
                    -0.12
                }
            } else {
                0.0
            };
            candidates.push((protrusion_density + gold_border_bonus + continuity_bonus, hp));
        }
        if let Some((_, best_hp)) = candidates
            .into_iter()
            .max_by(|a, b| a.0.total_cmp(&b.0))
        {
            return Some(best_hp);
        }
    }

    fallback_top_hp.filter(|&h| h <= max_plausible_hp)
}

/// Windows 原生零权限局内客户区坐标探测（不调用受腾讯 ACE 限制的 OpenProcess，直锁 RiotWindowClass + GetClientRect）
#[cfg(target_os = "windows")]
fn query_win32_tft_client_screen_rect(keyword: &str) -> Option<(i32, i32, u32, u32, String)> {
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, TRUE};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetClientRect, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    };
    use windows::core::BOOL;

    struct SearchCtx {
        self_pid: u32,
        keyword: String,
        best: Option<(u32, i32, i32, u32, u32, String)>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            let ctx = &mut *(lparam.0 as *mut SearchCtx);
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return TRUE;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == ctx.self_pid {
                return TRUE;
            }

            let mut cls_buf = [0u16; 128];
            let cls_len = GetClassNameW(hwnd, &mut cls_buf) as usize;
            let cls_name = String::from_utf16_lossy(&cls_buf[..cls_len]);
            let cls_low = cls_name.to_lowercase();

            // 严格排除 LOL 大厅客户端 (LeagueClientUx.exe 的窗口类名为 RCLIENT / CEFCLIENT)
            if cls_low.contains("rclient") || cls_low.contains("cefclient") {
                return TRUE;
            }

            let title_len = GetWindowTextLengthW(hwnd);
            let title = if title_len > 0 {
                let mut t_buf = vec![0u16; (title_len + 1) as usize];
                let n = GetWindowTextW(hwnd, &mut t_buf) as usize;
                String::from_utf16_lossy(&t_buf[..n]).trim().to_string()
            } else {
                String::new()
            };

            // RiotWindowClass 是云顶之弈/英雄联盟局内 DX11 渲染窗口唯一原生类名，直接赋予 120 最高权重！
            let score = if cls_name == "RiotWindowClass" {
                120
            } else {
                VisionPipeline::score_game_window_match(&title, &cls_name, &ctx.keyword)
            };
            if score == 0 {
                return TRUE;
            }

            let mut crect = RECT::default();
            if GetClientRect(hwnd, &mut crect).is_err() {
                return TRUE;
            }
            let cw = (crect.right - crect.left).max(0) as u32;
            let ch = (crect.bottom - crect.top).max(0) as u32;
            if cw < 640 || ch < 360 {
                return TRUE;
            }

            let mut tl = POINT {
                x: crect.left,
                y: crect.top,
            };
            if !ClientToScreen(hwnd, &mut tl).as_bool() {
                return TRUE;
            }

            let label = if !title.is_empty() {
                format!("{title} [{cls_name}]")
            } else {
                cls_name
            };
            let area = cw as u64 * ch as u64;
            let replace = ctx.best.as_ref().is_none_or(|b| {
                score > b.0 || (score == b.0 && area > (b.3 as u64 * b.4 as u64))
            });
            if replace {
                ctx.best = Some((score, tl.x, tl.y, cw, ch, label));
            }
            TRUE
        }
    }

    let mut ctx = SearchCtx {
        self_pid: std::process::id(),
        keyword: keyword.to_string(),
        best: None,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut SearchCtx as isize));
    }
    ctx.best.map(|(_, x, y, w, h, lbl)| (x, y, w, h, lbl))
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

fn parse_last_int_with_span(s: &str) -> Option<(i32, usize, usize)> {
    let mut end: Option<usize> = None;
    let mut start: Option<usize> = None;
    for (idx, ch) in s.char_indices().rev() {
        if ch.is_ascii_digit() {
            if end.is_none() {
                end = Some(idx + ch.len_utf8());
            }
            start = Some(idx);
        } else if end.is_some() {
            break;
        }
    }
    let (st, ed) = (start?, end?);
    let val = s[st..ed].parse::<i32>().ok()?;
    Some((val, st, ed))
}

fn parse_last_int(s: &str) -> Option<i32> {
    parse_last_int_with_span(s).map(|(v, _, _)| v)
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
    const NOISE_TOKENS: &[&str] = &[
        "备战", "准备", "对战", "战斗", "选秀", "野怪", "阶段", "回合", "剩余",
    ];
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
        if cleaned.chars().count() < 2
            || cleaned.chars().all(|c| c.is_ascii_digit() || c.is_ascii_punctuation() || c == ' ')
            || NOISE_TOKENS.iter().any(|t| cleaned == *t)
            || parse_stage_str(&cleaned).is_some()
        {
            continue;
        }
        return Some(cleaned);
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
        if let Some((hp, num_start, num_end)) = parse_last_int_with_span(trimmed)
            && (0..=100).contains(&hp)
        {
            if !skipped_self && hp > 0 && hp == self_hp {
                skipped_self = true;
                continue;
            }
            let prefix = trimmed[..num_start].trim();
            let suffix = trimmed[num_end..].trim();
            let name_part = if suffix.is_empty() {
                prefix.to_string()
            } else if prefix.is_empty() {
                suffix.to_string()
            } else {
                format!("{prefix} {suffix}")
            };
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
