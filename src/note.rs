//! 便签数据模型：颜色、标签页、视图模式、单张便签。
//!
//! 正文以纯 Markdown 文本存在 `notes/<id>_tN.md`；标签标题 / 修改时间 / 提醒
//! 存在 `index.yaml`。`#[serde(skip)]` 字段是运行时状态，重启后不恢复。

use egui::Color32;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// 四种便签颜色（红/黄/绿/蓝），主色取自 Google 官方 500 色卡：
/// 红 #EA4335、黄 #FBBC04、绿 #34A853、蓝 #4285F4。
/// 其余色阶（按钮片 / 格式栏 / 墨色 / 边框）按各自主色同比例派生，保留纸面层次。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum NoteColor {
    #[default]
    Yellow,
    Red,
    Green,
    Blue,
}

impl NoteColor {
    /// 纸面主色（悬停/编辑态）= Google 500 色。
    pub fn paper(self) -> Color32 {
        match self {
            NoteColor::Yellow => Color32::from_rgb(251, 188, 4),   // #FBBC04
            NoteColor::Red => Color32::from_rgb(234, 67, 53),      // #EA4335
            NoteColor::Green => Color32::from_rgb(52, 168, 83),    // #34A853
            NoteColor::Blue => Color32::from_rgb(66, 133, 244),    // #4285F4
        }
    }

    /// 展示态纸面色：主色略暗一档（×0.985），比悬停态沉稳。
    pub fn paper_display(self) -> Color32 {
        match self {
            NoteColor::Yellow => Color32::from_rgb(247, 185, 4),
            NoteColor::Red => Color32::from_rgb(230, 66, 52),
            NoteColor::Green => Color32::from_rgb(51, 165, 82),
            NoteColor::Blue => Color32::from_rgb(65, 131, 240),
        }
    }

    /// 顶部按钮片（时间片/图标按钮）：主色向白色混合 60%，浅色底配深色图标。
    pub fn chip(self) -> Color32 {
        match self {
            NoteColor::Yellow => Color32::from_rgb(253, 228, 155),
            NoteColor::Red => Color32::from_rgb(247, 180, 174),
            NoteColor::Green => Color32::from_rgb(174, 220, 186),
            NoteColor::Blue => Color32::from_rgb(179, 206, 251),
        }
    }

    /// 底部格式栏底色：主色压暗 12%，比纸面深一档承载透明按钮。
    pub fn format_bar(self) -> Color32 {
        match self {
            NoteColor::Yellow => Color32::from_rgb(221, 165, 4),
            NoteColor::Red => Color32::from_rgb(206, 59, 47),
            NoteColor::Green => Color32::from_rgb(46, 148, 73),
            NoteColor::Blue => Color32::from_rgb(58, 117, 215),
        }
    }

    /// 正文墨色：深色并带主色色调，保证在各色纸面上可读。
    pub fn ink(self) -> Color32 {
        match self {
            NoteColor::Yellow => Color32::from_rgb(60, 64, 67),    // #3C4043
            NoteColor::Red => Color32::from_rgb(60, 36, 34),
            NoteColor::Green => Color32::from_rgb(30, 61, 41),
            NoteColor::Blue => Color32::from_rgb(30, 45, 72),
        }
    }

    /// 边框/四角标色：主色压暗约 40%。
    pub fn border(self) -> Color32 {
        match self {
            NoteColor::Yellow => Color32::from_rgb(120, 96, 10),
            NoteColor::Red => Color32::from_rgb(140, 40, 32),
            NoteColor::Green => Color32::from_rgb(31, 101, 50),
            NoteColor::Blue => Color32::from_rgb(40, 80, 146),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            NoteColor::Yellow => crate::i18n::t("黄色"),
            NoteColor::Red => crate::i18n::t("红色"),
            NoteColor::Green => crate::i18n::t("绿色"),
            NoteColor::Blue => crate::i18n::t("蓝色"),
        }
    }

    pub fn all() -> [NoteColor; 4] {
        [NoteColor::Yellow, NoteColor::Red, NoteColor::Green, NoteColor::Blue]
    }
}

/// 两个轴对齐矩形是否重叠（留 4px 容差，边界紧贴不算重叠）。
fn rects_overlap(a_pos: [f32; 2], a_size: [f32; 2], b_pos: [f32; 2], b_size: [f32; 2]) -> bool {
    const GAP: f32 = 4.0;
    a_pos[0] < b_pos[0] + b_size[0] + GAP
        && b_pos[0] < a_pos[0] + a_size[0] + GAP
        && a_pos[1] < b_pos[1] + b_size[1] + GAP
        && b_pos[1] < a_pos[1] + a_size[1] + GAP
}

/// 为新建便签找一个空位：在虚拟屏内按「新便签尺寸 + 间距」布网格，
/// 在所有与已有便签不重叠的位置里，挑一个离 `prefer`（当前鼠标光标）最近的。
///
/// 旧的「基于最后一张累加偏移」会一路把坐标推到屏幕外，触发 self-heal 的
/// `safe_pos(index % 6)`，取模撞车时不同便签被塞回同一坐标 → 完全重叠。
/// 这里改成看全部已有便签的实际矩形，从根本上避免重叠；屏幕放满时退化为
/// 大步长级联，保证至少露出标题栏可区分。
///
/// `existing` 只传可见且坐标有效的便签；`screen` 为 `[x, y, w, h]` 虚拟屏。
/// `prefer` 为 None 时退回行优先（兼容没有光标信息的调用，如单测）。
pub fn find_free_pos(
    existing: &[([f32; 2], [f32; 2])],
    screen: [f32; 4],
    new_size: [f32; 2],
    prefer: Option<[f32; 2]>,
) -> [f32; 2] {
    let [sx, sy, sw, sh] = screen;
    let margin = 24.0f32;
    let step_x = new_size[0] + 24.0;
    let step_y = new_size[1] + 24.0;
    let cols = (((sw - 2.0 * margin) / step_x).floor().max(1.0)) as usize;
    let rows = (((sh - 2.0 * margin) / step_y).floor().max(1.0)) as usize;

    let mut candidates: Vec<[f32; 2]> = Vec::new();
    for r in 0..rows {
        for c in 0..cols {
            let p = [sx + margin + c as f32 * step_x, sy + margin + r as f32 * step_y];
            // 必须在 self-heal 认可的可见范围内，否则下一帧就被拉走。
            let on_screen = p[0] >= sx - 60.0
                && p[0] <= sx + sw - 60.0
                && p[1] >= sy - 60.0
                && p[1] <= sy + sh - 60.0
                && p[0] + new_size[0] > sx + 20.0
                && p[1] + new_size[1] > sy + 20.0;
            if !on_screen {
                continue;
            }
            if existing
                .iter()
                .all(|&(ep, es)| !rects_overlap(p, new_size, ep, es))
            {
                if prefer.is_none() {
                    return p; // 旧行为：行优先第一个
                }
                candidates.push(p);
            }
        }
    }

    if let Some(cursor) = prefer {
        if let Some(p) = candidates.into_iter().min_by(|a, b| {
            // 让便签中心尽量贴近光标，而不是左上角——光标落在便签里更自然。
            let da = (a[0] + new_size[0] * 0.5 - cursor[0]).powi(2)
                + (a[1] + new_size[1] * 0.5 - cursor[1]).powi(2);
            let db = (b[0] + new_size[0] * 0.5 - cursor[0]).powi(2)
                + (b[1] + new_size[1] * 0.5 - cursor[1]).powi(2);
            da.total_cmp(&db)
        }) {
            return p;
        }
    }

    // 屏幕塞满：从最后一张大步长错开，至少不完全重合。
    let base = existing.last().map(|&(p, _)| p).unwrap_or([sx + margin, sy + margin]);
    let k = existing.len() as f32 % 6.0;
    [base[0] + 40.0 + k * 6.0, base[1] + 40.0 + k * 6.0]
}

/// 首次启动（无任何配置）新建便签的位置：中心在屏幕水平中点、垂直自上而下 0.618 处。
/// `screen` 为 `[x, y, w, h]`（与 `note.pos` 同一坐标系，egui 逻辑点），`size` 为便签尺寸。
pub fn first_note_pos(screen: [f32; 4], size: [f32; 2]) -> [f32; 2] {
    let [sx, sy, sw, sh] = screen;
    let cx = sx + sw * 0.5;
    let cy = sy + sh * 0.618;
    let x = (cx - size[0] * 0.5).clamp(sx + 8.0, (sx + sw - size[0] - 8.0).max(sx + 8.0));
    let y = (cy - size[1] * 0.5).clamp(sy + 8.0, (sy + sh - size[1] - 8.0).max(sy + 8.0));
    [x, y]
}

/// 同一窗口内的三种形态（由鼠标进出自然驱动，不设手动切换按钮）：
/// 展示态（零 UI 色纸）→ 鼠标进入 → 悬停态（顶部工具条）→ 点击黄块 → 编辑态（+ 底部格式栏）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Display,
    Hover,
    Editor,
}

/// 便签里的一个标签页（Better Stickies 里的「页面」）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tab {
    /// 标签标题，如「欢迎」「无标题」。
    pub title: String,
    /// Markdown 正文：存 `notes/<id>_tN.md`，不进 index.yaml。
    #[serde(skip)]
    pub text: String,
    /// 提醒时间（Unix 秒）；到期时托盘气泡提示。
    #[serde(default)]
    pub reminder: Option<u64>,
}

impl Tab {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            text: String::new(),
            reminder: None,
        }
    }
}

/// 单张便签的排版/外观设置（「便签设置」面板，按便签保存）。
/// 颜色类字段用 Option：None 表示跟随 NoteColor 的预设配色，Some 表示面板里自定义的颜色。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NoteStyle {
    /// 字体族 key（见 ui::fonts）；空串 = 系统默认。
    #[serde(default)]
    pub font_family: String,
    /// 正文字号（默认 18）。
    #[serde(default = "default_font_size")]
    pub font_size: f32,
    /// 行距倍率 1.0..=2.5，展示态与编辑态同步生效。
    #[serde(default = "default_line_spacing")]
    pub line_spacing: f32,
    /// 文本颜色；None = 跟随便签配色的墨色。
    #[serde(default)]
    pub text_rgb: Option<[u8; 3]>,
    /// 背景颜色；None = 跟随便签配色的纸面色。
    #[serde(default)]
    pub paper_rgb: Option<[u8; 3]>,
    /// 背景不透明度 0..=1（截图默认 95%）。
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    /// 调整尺寸时锁定宽高比。
    #[serde(default)]
    pub lock_aspect: bool,
}

fn default_font_size() -> f32 { 18.0 }
fn default_line_spacing() -> f32 { 1.0 }
fn default_opacity() -> f32 { 0.95 }
fn default_true() -> bool { true }

impl Default for NoteStyle {
    fn default() -> Self {
        Self {
            font_family: String::new(),
            font_size: default_font_size(),
            line_spacing: default_line_spacing(),
            text_rgb: None,
            paper_rgb: None,
            opacity: default_opacity(),
            lock_aspect: false,
        }
    }
}

/// 单张便签。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Note {
    /// 稳定短 id，同时作为 `notes/<id>_tN.md` 文件名；不随重编号变化。
    pub id: String,

    pub color: NoteColor,
    /// 窗口左上角（egui 逻辑点）。
    pub pos: [f32; 2],
    /// 窗口内容区尺寸（egui 逻辑点）。
    pub size: [f32; 2],

    /// 锁定在桌面：Win+D 免疫、Z 序贴底、作为桌面 owner 窗口。
    pub locked: bool,
    /// 隐藏到托盘：不再创建对应视口。
    pub hidden: bool,
    /// 窗口置顶（与 locked 互斥，锁定优先）。
    pub topmost: bool,

    /// 最后修改时间（Unix 毫秒），顶部工具条显示。
    #[serde(default)]
    pub modified: u64,
    /// 所有标签页；至少需要一张。
    #[serde(default)]
    pub tabs: Vec<Tab>,

    /// 排版/外观设置（便签设置面板）；旧数据缺字段时用默认值。
    #[serde(default)]
    pub style: NoteStyle,
    /// 正文是否可见（工具条眼睛斜线切换）；持久化，默认可见。
    #[serde(default = "default_true")]
    pub content_visible: bool,

    /// 运行时：当前激活的标签页索引。
    #[serde(skip)]
    pub active_tab: usize,
    /// 运行时：当前是否处于编辑态，重启后一律回到展示态。
    #[serde(skip)]
    pub mode: Mode,
    /// 运行时：鼠标当前是否在本便签窗口内。用于「离开才回展示态」——
    /// 每帧由 note_view 用 ui_contains_pointer 更新，避免离开时误判仍悬停。
    #[serde(skip)]
    pub pointer_inside: bool,
    /// 运行时：本轮是否需要把 pos/size 应用到窗口（避免拖动反馈循环）。
    #[serde(skip)]
    pub needs_geometry: bool,
    /// 运行时：手动缩放的起始尺寸（Some 表示正在缩放，阻止 inner_rect 回写抵消增量）。
    #[serde(skip)]
    pub resize_from: Option<[f32; 2]>,
    /// 运行时：编辑态的所见即所得缓冲（纯文本 + 逐字符样式）。
    /// 进入编辑时从 markdown 解析；编辑期间 TextEdit 只碰 plain、格式按钮只碰 styles；
    /// 退出编辑时编码回 markdown 存进 tabs[].text，再清空。不进 YAML / .md。
    #[serde(skip)]
    pub edit_rich: Option<crate::ui::rich_edit::RichText>,
    /// 运行时：无选区按 B/I/删除线后的「待输入样式」，记事本式状态机。
    /// 进入编辑时清空，退出编辑时随 edit_rich 一起失效。
    #[serde(skip)]
    pub edit_pending: crate::ui::rich_edit::PendingStyle,
}

#[cfg(test)]
mod tests {
    use super::{find_free_pos, first_note_pos, rects_overlap, Note, NoteColor};
    use egui::Color32;

    fn overlap(a: [f32; 2], b: [f32; 2]) -> bool {
        rects_overlap(a, [413.0, 333.0], b, [413.0, 333.0])
    }

    #[test]
    fn first_note_centers_horizontally_and_0618_vertically() {
        let screen = [0.0, 0.0, 1920.0, 1080.0];
        let size = [413.0, 333.0];
        let pos = first_note_pos(screen, size);
        assert!((pos[0] + size[0] * 0.5 - 960.0).abs() < 0.01);
        assert!((pos[1] + size[1] * 0.5 - 1080.0 * 0.618).abs() < 0.01);
        // 小屏幕时仍留在可见区内
        let small = first_note_pos([0.0, 0.0, 500.0, 400.0], size);
        assert!(small[0] >= 8.0 && small[1] >= 8.0);
        assert!(small[0] + size[0] <= 500.0 && small[1] + size[1] <= 400.0);
    }

    #[test]
    fn default_font_size_is_18() {
        assert_eq!(Note::new("n1".into(), NoteColor::Yellow, [0.0, 0.0]).style.font_size, 18.0);
    }

    #[test]
    fn new_note_avoids_existing_note() {
        let screen = [0.0, 0.0, 1920.0, 1080.0];
        let existing = [([120.0, 120.0], [413.0, 333.0])];
        let pos = find_free_pos(&existing, screen, [413.0, 333.0], None);
        assert!(!overlap(pos, [120.0, 120.0]), "新便签不应与已有便签重叠");
    }

    /// 有空位时，新便签应落在离鼠标光标最近的位置，且仍不与已有便签重叠。
    #[test]
    fn new_note_prefers_position_near_cursor_without_overlap() {
        let screen = [0.0, 0.0, 1920.0, 1080.0];
        let size = [413.0, 333.0];
        // 第一张占据 (24,24) 网格；光标放在右下角附近。
        let existing = [([24.0, 24.0], size)];
        let cursor = [1500.0, 800.0];
        let pos = find_free_pos(&existing, screen, size, Some(cursor));
        assert!(!overlap(pos, [24.0, 24.0]), "靠近光标也不能重叠");

        // 在所有网格空位里，这确实是离光标中心最近的一个。
        let dist = |p: [f32; 2]| {
            let c = [p[0] + size[0] / 2.0, p[1] + size[1] / 2.0];
            (c[0] - cursor[0]).powi(2) + (c[1] - cursor[1]).powi(2)
        };
        let best = dist(pos);
        for c in 0..4 {
            for r in 0..2 {
                let cand = [24.0 + c as f32 * 437.0, 24.0 + r as f32 * 357.0];
                if !overlap(cand, [24.0, 24.0]) {
                    assert!(
                        dist(cand) >= best - 1e-3,
                        "存在比 {:?} 更靠近光标的空位 {:?}",
                        pos,
                        cand
                    );
                }
            }
        }
    }

    #[test]
    fn sequential_notes_never_overlap() {
        let screen = [0.0, 0.0, 1920.0, 1080.0];
        let mut placed: Vec<[f32; 2]> = Vec::new();
        for _ in 0..8 {
            let occupied: Vec<([f32; 2], [f32; 2])> = placed
                .iter()
                .map(|&p| (p, [413.0, 333.0]))
                .collect();
            let pos = find_free_pos(&occupied, screen, [413.0, 333.0], None);
            assert!(
                placed.iter().all(|&p| !overlap(pos, p)),
                "新便签 {:?} 与已有 {:?} 重叠",
                pos,
                placed
            );
            placed.push(pos);
        }
    }

    #[test]
    fn new_note_uses_prototype_size() {
        let note = Note::new("n1".to_owned(), NoteColor::Yellow, [120.0, 120.0]);
        assert_eq!(note.size, [413.0, 333.0]);
    }

    #[test]
    fn four_colors_use_google_500_palette() {
        assert_eq!(NoteColor::Yellow.paper(), Color32::from_rgb(251, 188, 4));
        assert_eq!(NoteColor::Red.paper(), Color32::from_rgb(234, 67, 53));
        assert_eq!(NoteColor::Green.paper(), Color32::from_rgb(52, 168, 83));
        assert_eq!(NoteColor::Blue.paper(), Color32::from_rgb(66, 133, 244));
        assert_eq!(NoteColor::all().len(), 4);
    }
}

/// 当前 Unix 毫秒时间戳。
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 当前 Unix 秒时间戳（提醒用）。
pub fn now_sec() -> u64 {
    now_ms() / 1000
}

impl Note {
    /// 新建一张便签，带一张默认「无标题」标签页。
    pub fn new(id: String, color: NoteColor, pos: [f32; 2]) -> Self {
        Self {
            id,
            color,
            pos,
            size: [413.0, 333.0],
            locked: false,
            hidden: false,
            topmost: false,
            modified: now_ms(),
            tabs: vec![Tab::new("无标题")],
            style: NoteStyle::default(),
            content_visible: true,
            active_tab: 0,
            mode: Mode::Display,
            pointer_inside: false,
            needs_geometry: true,
            resize_from: None,
            edit_rich: None,
            edit_pending: crate::ui::rich_edit::PendingStyle::default(),
        }
    }

    /// 每个便签视口的唯一窗口标题，Win32 侧用它反查 HWND。
    pub fn window_title(&self) -> String {
        format!("SliPin::Note::{}", self.id)
    }

    // ---- 当前标签页的便捷访问 ----
    pub fn tab(&self) -> &Tab {
        self.tabs.get(self.active_tab).or_else(|| self.tabs.first()).expect("note 至少有一张标签页")
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        let i = self.active_tab.min(self.tabs.len().saturating_sub(1));
        &mut self.tabs[i]
    }

    pub fn text(&self) -> &str {
        &self.tab().text
    }

    pub fn text_mut(&mut self) -> &mut String {
        &mut self.tab_mut().text
    }

    /// 更新修改时间。
    pub fn touch(&mut self) {
        self.modified = now_ms();
    }

    /// 正文墨色：面板自定义色优先，否则跟随便签配色。
    pub fn text_color(&self) -> Color32 {
        match self.style.text_rgb {
            Some([r, g, b]) => Color32::from_rgb(r, g, b),
            None => self.color.ink(),
        }
    }

    /// 纸面色（带面板设置的不透明度）：自定义色优先，否则跟随便签配色。
    pub fn paper_with_opacity(&self, display: bool) -> Color32 {
        let base = match self.style.paper_rgb {
            Some([r, g, b]) => Color32::from_rgb(r, g, b),
            None => if display { self.color.paper_display() } else { self.color.paper() },
        };
        let a = (self.style.opacity.clamp(0.05, 1.0) * 255.0).round() as u8;
        Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), a)
    }

    /// 标题条用的摘要：取当前标签第一行非空文本，去掉常见 Markdown 标记。
    pub fn summary(&self) -> String {
        let line = self
            .text()
            .lines()
            .map(|l| l.trim())
            .find(|l| !l.is_empty())
            .unwrap_or(crate::i18n::t("（空便签）"));
        let cleaned = line
            .trim_start_matches('#')
            .trim_start_matches('>')
            .trim_start_matches('-')
            .trim();
        // 去掉有序列表前缀 `1. ` / `1) `
        let cleaned = {
            let mut n = 0usize;
            for c in cleaned.chars() {
                if c.is_ascii_digit() {
                    n += 1;
                } else {
                    break;
                }
            }
            if n > 0 {
                let rest = &cleaned[n..];
                if rest.starts_with(". ") || rest.starts_with(") ") {
                    rest[2..].trim()
                } else {
                    cleaned
                }
            } else {
                cleaned
            }
        };
        let mut s: String = cleaned.chars().take(48).collect();
        if s.is_empty() {
            s = crate::i18n::t("（空便签）").to_owned();
        }
        s
    }
}
