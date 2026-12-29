//! 自定义提醒日期时间选择器：月历 + 时/分，完整支持任意未来日期。
//! 由 app.rs 的独立 dialog 视口承载，与「便签设置 / 快捷键设置」同一套外观。

use crate::reminder::{self, Recurrence, ReminderFilter, SoonMode};
use crate::ui::NoteAction;
use egui::{Color32, RichText, Ui};
use std::collections::HashSet;

/// 弹窗里的「重复」下拉选项；参数化类型由 `repeat_n` 提供 N。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RepeatKind {
    None,
    Daily,
    Workdays,
    Weekly,
    EveryWeeks,
    Monthly,
    MonthlyOn,
    EveryMonths,
    MonthlyLastDay,
    MonthlyLastWorkday,
    Quarterly,
    Yearly,
    EveryDays,
    WeeklyWorkday,
    MonthlyWorkday,
}

impl RepeatKind {
    const ALL: [Self; 15] = [
        Self::None,
        Self::Daily,
        Self::Workdays,
        Self::Weekly,
        Self::EveryWeeks,
        Self::Monthly,
        Self::MonthlyOn,
        Self::EveryMonths,
        Self::MonthlyLastDay,
        Self::MonthlyLastWorkday,
        Self::Quarterly,
        Self::Yearly,
        Self::EveryDays,
        Self::WeeklyWorkday,
        Self::MonthlyWorkday,
    ];

    fn default_n(self) -> u32 {
        match self {
            Self::WeeklyWorkday => 2,
            Self::EveryWeeks | Self::EveryMonths => 2,
            Self::MonthlyWorkday | Self::MonthlyOn | Self::EveryDays => 3,
            _ => 1,
        }
    }

    fn max_n(self) -> u32 {
        match self {
            Self::WeeklyWorkday => 7,
            Self::MonthlyOn | Self::MonthlyWorkday => 31,
            Self::EveryWeeks => 52,
            Self::EveryMonths => 120,
            Self::EveryDays => 365,
            _ => 1,
        }
    }

    /// 带数值参数的规则模板；下拉里以 X/N 占位，弹窗数值行把数字嵌进同一句里。
    fn template(self) -> Option<&'static str> {
        match self {
            Self::MonthlyOn => Some(crate::i18n::t("每月{}日")),
            Self::EveryDays => Some(crate::i18n::t("每{}天")),
            Self::EveryWeeks => Some(crate::i18n::t("每{}周")),
            Self::EveryMonths => Some(crate::i18n::t("每{}个月")),
            Self::WeeklyWorkday => Some(crate::i18n::t("每周第{}个工作日")),
            Self::MonthlyWorkday => Some(crate::i18n::t("每月第{}个工作日")),
            _ => None,
        }
    }

    /// 下拉与选中态统一显示占位符（中文 X / 英文 N），具体数字只在下方数值行给出。
    fn label(self, placeholder: &str) -> String {
        match self {
            Self::None => crate::i18n::t("不重复").to_owned(),
            Self::Daily => crate::i18n::t("每天").to_owned(),
            Self::Workdays => crate::i18n::t("每个工作日").to_owned(),
            Self::Weekly => crate::i18n::t("每周").to_owned(),
            Self::EveryWeeks => crate::i18n::fmt("每{}周", &[&placeholder]),
            Self::Monthly => crate::i18n::t("每月").to_owned(),
            Self::MonthlyOn => crate::i18n::fmt("每月{}日", &[&placeholder]),
            Self::EveryMonths => crate::i18n::fmt("每{}个月", &[&placeholder]),
            Self::MonthlyLastDay => crate::i18n::t("每月最后一天").to_owned(),
            Self::MonthlyLastWorkday => crate::i18n::t("每月最后一个工作日").to_owned(),
            Self::Quarterly => crate::i18n::t("每季度").to_owned(),
            Self::Yearly => crate::i18n::t("每年").to_owned(),
            Self::EveryDays => crate::i18n::fmt("每{}天", &[&placeholder]),
            Self::WeeklyWorkday => crate::i18n::fmt("每周第{}个工作日", &[&placeholder]),
            Self::MonthlyWorkday => crate::i18n::fmt("每月第{}个工作日", &[&placeholder]),
        }
    }

    fn rule(self, n: u32) -> Option<Recurrence> {
        match self {
            Self::None => None,
            Self::Daily => Some(Recurrence::Daily),
            Self::Workdays => Some(Recurrence::Workdays),
            Self::Weekly => Some(Recurrence::Weekly),
            Self::EveryWeeks => Some(Recurrence::EveryWeeks(n.clamp(1, 52))),
            Self::Monthly => Some(Recurrence::Monthly),
            Self::MonthlyOn => Some(Recurrence::MonthlyOn(n)),
            Self::EveryMonths => Some(Recurrence::EveryMonths(n.clamp(1, 120))),
            Self::MonthlyLastDay => Some(Recurrence::MonthlyLastDay),
            Self::MonthlyLastWorkday => Some(Recurrence::MonthlyLastWorkday),
            Self::Quarterly => Some(Recurrence::Quarterly),
            Self::Yearly => Some(Recurrence::Yearly),
            Self::EveryDays => Some(Recurrence::EveryDays(n.clamp(1, 365))),
            Self::WeeklyWorkday => Some(Recurrence::WeeklyWorkday(n.clamp(1, 7))),
            Self::MonthlyWorkday => Some(Recurrence::MonthlyWorkday(n)),
        }
    }
}

/// 自定义提醒弹窗状态，按目标便签 id 保存，跨帧保留。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomReminderState {
    pub owner: String,
    /// 目标正文行号（0 起），确定后写入该行的 `@时间`。
    pub line: usize,
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    repeat_kind: RepeatKind,
    repeat_n: u32,
}

impl CustomReminderState {
    /// 默认选中当前本地日期 + 1 小时（取整到整分），方便直接微调。
    pub fn new(owner: String, line: usize) -> Self {
        let (y, m, d, h, min) = crate::platform::win32::local_now_parts();
        let text = crate::platform::win32::format_local_datetime(crate::note::now_sec() + 3600);
        let nums: Vec<i32> = text
            .split(|c| c == '/' || c == ' ' || c == ':')
            .filter_map(|s| s.parse().ok())
            .collect();
        if nums.len() == 5 {
            Self {
                owner,
                line,
                year: nums[0],
                month: nums[1] as u32,
                day: nums[2] as u32,
                hour: nums[3] as u32,
                minute: nums[4] as u32,
                repeat_kind: RepeatKind::None,
                repeat_n: 3,
            }
        } else {
            Self {
                owner, line, year: y, month: m, day: d, hour: h, minute: min,
                repeat_kind: RepeatKind::None, repeat_n: 3,
            }
        }
    }
}

/// 渲染自定义提醒选择器；返回 true 表示应关闭弹窗（已设置或取消）。
/// 与「便签设置」同一套版式：分组标题 + 灰框 + 定宽标签列 + 固定尺寸控件，
/// 所有控件宽度锁定，不随视口宽度拉伸。
pub fn show(ui: &mut Ui, state: &mut CustomReminderState, actions: &mut Vec<NoteAction>) -> bool {
    const PANEL_INNER_W: f32 = 280.0;
    const CELL_W: f32 = 32.0;
    const CELL_GAP: f32 = 4.0;

    let mut close = false;
    let mut submit = false;
    let old_spacing = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing = egui::vec2(8.0, 5.0);

    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        close = true;
    }

    // ---- 日期：月份切换 + 按周分行的 7 列月历 ----
    crate::ui::settings_view::section_title(ui, crate::i18n::t("日期"));
    egui::Frame::group(ui.style()).inner_margin(8.0).show(ui, |ui| {
        ui.set_min_width(PANEL_INNER_W);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if ui.add_sized([28.0, 24.0], egui::Button::new("<"))
                .on_hover_text(crate::i18n::t("上一月")).clicked()
            {
                if state.month == 1 {
                    state.year = (state.year - 1).max(1970);
                    state.month = 12;
                } else {
                    state.month -= 1;
                }
                state.day = state.day.min(days_in_month(state.year, state.month));
            }
            // 月份文字在两枚切换按钮之间居中。
            let center_w = (ui.available_width() - 34.0).max(60.0);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(center_w, 24.0), egui::Sense::hover());
            let font_id = ui
                .style()
                .text_styles
                .get(&egui::TextStyle::Body)
                .cloned()
                .unwrap_or_default();
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                format!("{:04}-{:02}", state.year, state.month),
                font_id,
                ui.visuals().text_color(),
            );
            if ui.add_sized([28.0, 24.0], egui::Button::new(">"))
                .on_hover_text(crate::i18n::t("下一月")).clicked()
            {
                if state.month == 12 {
                    state.year = (state.year + 1).min(2100);
                    state.month = 1;
                } else {
                    state.month += 1;
                }
                state.day = state.day.min(days_in_month(state.year, state.month));
            }
        });

        let weekdays = crate::i18n::t("日 一 二 三 四 五 六");
        let (now_y, now_m, now_d, _, _) = crate::platform::win32::local_now_parts();
        let first_wd = (crate::platform::win32::civil_days(state.year, state.month, 1) + 4)
            .rem_euclid(7) as usize;
        let dim = days_in_month(state.year, state.month) as usize;
        let total = first_wd + dim;
        let weeks = total.div_ceil(7);

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(CELL_GAP, 2.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = CELL_GAP;
                for w in weekdays.split_whitespace() {
                    ui.add_sized([CELL_W, 20.0], egui::Label::new(
                        RichText::new(w).small().weak(),
                    ));
                }
            });
            for wk in 0..weeks {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = CELL_GAP;
                    for col in 0..7 {
                        let idx = wk * 7 + col;
                        if idx < first_wd || idx >= total {
                            ui.add_sized([CELL_W, 24.0], egui::Label::new(""));
                            continue;
                        }
                        let d = idx - first_wd + 1;
                        let selected = d as u32 == state.day;
                        let today = state.year == now_y && state.month == now_m && d as u32 == now_d;
                        let text = if today {
                            RichText::new(d.to_string()).strong()
                        } else {
                            RichText::new(d.to_string())
                        };
                        if ui.add_sized([CELL_W, 24.0], egui::Button::selectable(selected, text)).clicked() {
                            state.day = d as u32;
                        }
                    }
                });
            }
        });
    });

    // ---- 时间：无行标签，时/分固定窄宽紧靠冒号、两位补零，整组水平居中 ----
    crate::ui::settings_view::section_title(ui, crate::i18n::t("时间"));
    egui::Frame::group(ui.style()).inner_margin(8.0).show(ui, |ui| {
        ui.set_min_width(PANEL_INNER_W);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 2.0);
            let font_id = ui
                .style()
                .text_styles
                .get(&egui::TextStyle::Body)
                .cloned()
                .unwrap_or_default();
            let colon_w: f32 = ui.fonts_mut(|f| f.glyph_width(&font_id, ':'));
            let content_w = 54.0 * 2.0 + colon_w + 8.0;
            ui.add_space(((ui.available_width() - content_w) / 2.0).max(0.0));
            ui.add_sized(
                [54.0, 24.0],
                egui::DragValue::new(&mut state.hour)
                    .range(0..=23)
                    .speed(1.0)
                    .custom_formatter(|v, _| format!("{:02}", v.round() as i32)),
            );
            ui.label(":");
            ui.add_sized(
                [54.0, 24.0],
                egui::DragValue::new(&mut state.minute)
                    .range(0..=59)
                    .speed(1.0)
                    .custom_formatter(|v, _| format!("{:02}", v.round() as i32)),
            );
        });
    });

    // ---- 重复：锚点固定为上方所选日期时间，规则决定后续到期 ----
    let placeholder = if crate::i18n::current() == crate::i18n::Lang::En {
        "N"
    } else {
        "X"
    };
    crate::ui::settings_view::section_title(ui, crate::i18n::t("重复"));
    let repeat_open_id = egui::Id::unique("slipin_repeat_open");
    let mut repeat_open = ui.ctx().data(|d| d.get_temp::<bool>(repeat_open_id)).unwrap_or(false);
    egui::Frame::group(ui.style()).inner_margin(8.0).show(ui, |ui| {
        ui.set_min_width(PANEL_INNER_W);
        let combo_w = 160.0_f32.min(ui.available_width());
        ui.horizontal(|ui| {
            ui.add_space(((ui.available_width() - combo_w) / 2.0).max(0.0));
            let btn = ui.add_sized(
                [combo_w, 24.0],
                egui::Button::new(state.repeat_kind.label(placeholder)),
            );
            if btn.clicked() {
                repeat_open = !repeat_open;
            }
            let tip_x = btn.rect.right() - 12.0;
            let tip_y = btn.rect.center().y;
            ui.painter().add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(tip_x - 4.0, tip_y - 2.0),
                    egui::pos2(tip_x + 4.0, tip_y - 2.0),
                    egui::pos2(tip_x, tip_y + 2.0),
                ],
                ui.visuals().text_color(),
                egui::Stroke::NONE,
            ));
        });
        // 就地展开而非浮层 ComboBox：弹窗视口紧贴弹窗，向下浮层会被裁、向上则盖住日期/时间。
        // 内嵌列表把下方内容自然推开、弹窗随之增高，绝不遮挡任何已有内容。
        if repeat_open {
            ui.add_space(4.0);
            ui.vertical_centered(|ui| {
                egui::Frame::group(ui.style()).inner_margin(4.0).show(ui, |ui| {
                    ui.set_min_width(combo_w);
                    egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                        for kind in RepeatKind::ALL {
                            if ui.selectable_label(state.repeat_kind == kind, kind.label(placeholder)).clicked() {
                                state.repeat_kind = kind;
                                state.repeat_n = kind.default_n();
                                repeat_open = false;
                            }
                        }
                    });
                });
            });
        }
        if let Some((pre, post)) = state.repeat_kind.template().and_then(|t| t.split_once("{}")) {
            let pre = pre.trim_end();
            let max = state.repeat_kind.max_n();
            ui.horizontal(|ui| {
                let font_id = ui
                    .style()
                    .text_styles
                    .get(&egui::TextStyle::Body)
                    .cloned()
                    .unwrap_or_default();
                let (pre_w, post_w): (f32, f32) = ui.fonts_mut(|f| {
                    (
                        pre.chars().map(|c| f.glyph_width(&font_id, c)).sum(),
                        post.chars().map(|c| f.glyph_width(&font_id, c)).sum(),
                    )
                });
                let content_w = pre_w + post_w + 40.0 + 4.0;
                ui.add_space(((ui.available_width() - content_w) / 2.0).max(0.0));
                // 前后缀与 DragValue 都放进 24px 定高控件，统一垂直居中基准，避免数字低半行。
                ui.add_sized([pre_w, 24.0], egui::Label::new(pre).wrap_mode(egui::TextWrapMode::Extend));
                ui.add_space(2.0);
                ui.add_sized(
                    [40.0, 24.0],
                    egui::DragValue::new(&mut state.repeat_n).range(1..=max),
                );
                ui.add_space(2.0);
                ui.add_sized([post_w, 24.0], egui::Label::new(post).wrap_mode(egui::TextWrapMode::Extend));
            });
        }
        if state.repeat_kind.rule(state.repeat_n).is_some_and(crate::reminder::is_workday_rule) {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let ink = ui.visuals().text_color();
                ui.label(
                    RichText::new(crate::i18n::t("工作日按「节假日设置」表推算（含调休补班）"))
                        .small()
                        .color(crate::ui::reminder_rule_color(ink)),
                );
                if ui.small_button(crate::i18n::t("设置…")).clicked() {
                    actions.push(NoteAction::OpenHolidays);
                }
            });
        }
    });
    ui.ctx().data_mut(|d| d.insert_temp(repeat_open_id, repeat_open));

    // ---- 校验：必须选未来时刻 ----
    let ts = crate::platform::win32::local_datetime_to_unix(
        state.year, state.month, state.day, state.hour, state.minute,
    );
    let valid = ts.is_some_and(|t| t > crate::note::now_sec());
    if !valid {
        ui.label(RichText::new(crate::i18n::t("请选择未来的时间")).small().color(ui.visuals().error_fg_color));
    }

    // Windows 惯例：主操作「确定」在左，「取消」在右（right_to_left 里先添加右侧按钮）。
    // 固定单行高，避免 with_layout 吃掉剩余高度让弹窗无法随内容收缩。
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 24.0),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            if ui.add_sized([60.0, 24.0], egui::Button::new(crate::i18n::t("取消"))).clicked() {
                close = true;
            }
            let ok = ui.add_enabled(
                valid,
                egui::Button::new(crate::i18n::t("确定")).min_size([60.0, 24.0].into()),
            );
            if ok.clicked() || (valid && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                submit = true;
                close = true;
            }
        },
    );

    ui.spacing_mut().item_spacing = old_spacing;

    if submit {
        if let Some(t) = ts {
            actions.push(NoteAction::SetLineReminder(
                state.owner.clone(),
                state.line,
                Some(t),
                false,
                state.repeat_kind.rule(state.repeat_n),
            ));
        }
    }
    close
}

/// 提醒清单固定宽度（竖长条）；高度随提醒条目数与底部快捷区自适应。
pub const LIST_WIDTH: f32 = 300.0;
/// 清单 Window frame 的左右内边距（用于计算内容宽度，避免与视口宽度正反馈）。
/// 与全局浮层白卡统一的内边距（见 ui::menu::POPUP_MARGIN_X/Y）。
pub const LIST_MARGIN_X: f32 = 8.0;
pub const LIST_MARGIN_Y: f32 = 6.0;
/// 与锚点便签的间距、与屏幕边缘的最小留白。
const ANCHOR_GAP: f32 = 12.0;
const SCREEN_EDGE: f32 = 8.0;

/// 「提醒清单」窗口状态：记住触发铃铛的便签与光标行，用于底部的快捷设提醒；
/// `last_pos` 记录上一次贴靠位置，仅在变化时向视口发 Position 命令。
#[derive(Clone, Debug, PartialEq)]
pub struct ReminderListState {
    pub owner: String,
    pub line: usize,
    pub last_pos: Option<[f32; 2]>,
    /// 清单筛选方式；会话内保留，重启回到「全部」。
    pub filter: ReminderFilter,
    /// 临期筛选口径（默认「今天剩余」）。
    pub soon_mode: SoonMode,
    /// 双击编辑态：Some((打开前口径, 打开前时长分钟))；None 表示未编辑。
    pub soon_edit: Option<(SoonMode, u32)>,
    /// 编辑态草稿口径与时长分钟（实时预览；Enter / 点击外部提交，Esc 回滚）。
    pub soon_draft_mode: SoonMode,
    pub soon_draft: u32,
    /// 编辑态小时数字框文本，允许临时为空或非法字符后再修改。
    pub soon_draft_text: String,
    /// 进入编辑态当帧跳过「点击外部」判定（double_clicked 当帧也带 pointer click）。
    pub soon_edit_just_opened: bool,
    /// 本帧全局左键沿发生在清单视口之外（由 app 用硬件轮询设置，弥补 immediate viewport 收不到外部点击）。
    pub global_click_outside: bool,
    /// 是否展开已确认接收的提醒；默认折叠，会话内保留、重启复位。
    pub show_fired: bool,
    /// 是否就地展开提醒声音选项（浮层会被紧贴内容的清单视口裁掉）。
    pub sound_open: bool,
}

impl ReminderListState {
    pub fn new(owner: String, line: usize) -> Self {
        let def = reminder::DEFAULT_SOON_WINDOW_MIN;
        let mode = reminder::DEFAULT_SOON_MODE;
        Self {
            owner, line, last_pos: None, filter: ReminderFilter::All,
            soon_mode: mode,
            soon_edit: None,
            soon_draft_mode: mode,
            soon_draft: def,
            soon_draft_text: (def / 60).to_string(),
            soon_edit_just_opened: false,
            global_click_outside: false,
            show_fired: false,
            sound_open: false,
        }
    }

    fn begin_soon_edit(&mut self, mode: SoonMode, minutes: u32) {
        self.soon_edit = Some((mode, minutes));
        self.soon_draft_mode = mode;
        self.soon_draft = minutes;
        self.soon_draft_text = (minutes / 60).to_string();
        self.soon_edit_just_opened = true;
    }

    fn cancel_soon_edit(&mut self, mode: &mut SoonMode, minutes: &mut u32) {
        if let Some((before_mode, before_min)) = self.soon_edit.take() {
            *mode = before_mode;
            *minutes = before_min;
            self.soon_draft_mode = before_mode;
            self.soon_draft = before_min;
            self.soon_draft_text = (before_min / 60).to_string();
        }
        self.soon_edit_just_opened = false;
    }

    fn commit_soon_edit(&mut self, mode: &mut SoonMode, minutes: &mut u32) {
        if self.soon_edit.take().is_some() {
            let hours = parse_soon_draft_hours(&self.soon_draft_text, self.soon_draft / 60);
            let v = reminder::sanitize_soon_window_minutes(hours * 60);
            self.soon_draft = v;
            self.soon_draft_text = (v / 60).to_string();
            *minutes = v;
            *mode = self.soon_draft_mode;
        }
        self.soon_edit_just_opened = false;
    }
}

/// 解析临期窗口小时输入框；空或非法时沿用上一次有效值。
fn parse_soon_draft_hours(text: &str, fallback: u32) -> u32 {
    text.trim().parse::<u32>().unwrap_or(fallback).clamp(1, 24)
}

/// 两个轴对齐矩形的重叠面积。
fn overlap_area(a: [f32; 2], a_size: [f32; 2], b: [f32; 2], b_size: [f32; 2]) -> f32 {
    let w = (a[0] + a_size[0]).min(b[0] + b_size[0]) - a[0].max(b[0]);
    let h = (a[1] + a_size[1]).min(b[1] + b_size[1]) - a[1].max(b[1]);
    w.max(0.0) * h.max(0.0)
}

/// 计算提醒清单贴靠位置：以触发便签为锚点，间距 12px，
/// 按 右 → 左 → 下 → 上 取第一个不与任何可见便签相交且完全落在屏幕内的位置；
/// 四向都冲突时取重叠面积最小的一向，并夹在屏幕内。
pub fn list_position(
    anchor: [f32; 2],
    anchor_size: [f32; 2],
    list_size: [f32; 2],
    notes: &[crate::note::Note],
    screen: [f32; 4],
) -> [f32; 2] {
    let [sx, sy, sw, sh] = screen;
    let mut candidates = [
        [anchor[0] + anchor_size[0] + ANCHOR_GAP, anchor[1]], // 右
        [anchor[0] - list_size[0] - ANCHOR_GAP, anchor[1]],   // 左
        [anchor[0], anchor[1] + anchor_size[1] + ANCHOR_GAP], // 下
        [anchor[0], anchor[1] - list_size[1] - ANCHOR_GAP],   // 上
    ];
    let max_x = (sx + sw - SCREEN_EDGE - list_size[0]).max(sx + SCREEN_EDGE);
    let max_y = (sy + sh - SCREEN_EDGE - list_size[1]).max(sy + SCREEN_EDGE);
    for p in &mut candidates {
        p[0] = p[0].clamp(sx + SCREEN_EDGE, max_x);
        p[1] = p[1].clamp(sy + SCREEN_EDGE, max_y);
    }
    let mut best = candidates[0];
    let mut best_area = f32::INFINITY;
    for p in candidates {
        let area: f32 = notes
            .iter()
            .filter(|n| !n.hidden)
            .map(|n| overlap_area(p, list_size, n.pos, n.size))
            .sum();
        if area < best_area {
            best_area = area;
            best = p;
        }
        if area == 0.0 {
            break; // 按优先级命中第一个零重叠方向
        }
    }
    best
}

/// 单条提醒两行布局的估算高度（摘要行 + 时间/按钮行 + 间距与分隔线）。
const ENTRY_ROW_H: f32 = 60.0;
/// 「已提醒 N 条（展开）」折叠行高度。
const FIRED_TOGGLE_H: f32 = 24.0;
/// 「隐藏」右上角小字角标的字号与紧邻摘要的水平间距。
const BADGE_FONT_SIZE: f32 = 9.0;
const BADGE_GAP: f32 = 1.0;

/// 按 egui 实际字体度量把文本截断到 max_w 像素内，末尾补省略号。
fn truncate_to_pixels(ui: &Ui, text: &str, max_w: f32) -> String {
    if max_w <= 12.0 {
        return String::new();
    }
    let font = ui.style().text_styles.get(&egui::TextStyle::Small).cloned().unwrap_or_default();
    let chars: Vec<char> = text.chars().collect();
    let (widths, ellipsis_w) = ui.ctx().fonts_mut(|f| {
        let ellipsis = f.glyph_width(&font, '…');
        let ws: Vec<f32> = chars.iter().map(|c| f.glyph_width(&font, *c)).collect();
        (ws, ellipsis)
    });
    let ellipsis_w = if ellipsis_w > 0.0 { ellipsis_w } else { 12.0 };
    let mut w = 0.0;
    let mut out = String::new();
    for (ch, measured) in chars.iter().zip(widths.iter()) {
        let cw = if *measured > 0.0 {
            *measured
        } else if ch.is_ascii() {
            6.5
        } else {
            12.0
        };
        if w + cw + ellipsis_w > max_w {
            return format!("{out}…");
        }
        w += cw;
        out.push(*ch);
    }
    out
}

/// 渲染一条提醒：第 1 行正文摘要（+ 隐藏角标），第 2 行左时间右「清除 跳转」。
/// 已提醒条目摘要与时间灰化并加删除线，按钮仅弱化不删除线、仍可点击。
fn render_reminder_entry(
    ui: &mut Ui,
    e: &crate::reminder::ReminderEntry,
    is_done: bool,
    actions: &mut Vec<NoteAction>,
) -> bool {
    let mut close = false;
    let ui_ink = ui.visuals().text_color();
    let mark_ink = crate::ui::reminder_mark_color(ui_ink);
    let small_size = ui.style().text_styles
        .get(&egui::TextStyle::Small)
        .map(|f| f.size)
        .unwrap_or(12.0);
    let mark_font = egui::FontId::proportional(crate::ui::reminder_mark_font_size(small_size));
    let badge_font = egui::FontId::proportional(BADGE_FONT_SIZE);
    let repeat_badge = e.recurrence.map(|r| {
        let label = crate::reminder::recurrence_label(r);
        let w: f32 = ui.ctx().fonts_mut(|f| {
            label.chars().map(|c| f.glyph_width(&badge_font, c)).sum()
        });
        (label, w + BADGE_GAP)
    });
    let hidden_badge_w = if e.hidden {
        let label = crate::i18n::t("[隐藏]");
        let w: f32 = ui.ctx().fonts_mut(|f| {
            label.chars().map(|c| f.glyph_width(&badge_font, c)).sum()
        });
        w + BADGE_GAP
    } else {
        0.0
    };
    // 工作类循环提醒若因节假日顺延或调休补班落在非普通工作日，加一枚 9px 小角标说明。
    let holiday_badge = e.recurrence.filter(|r| crate::reminder::is_workday_rule(*r)).and_then(|_| {
        let (y, mo, d) = crate::platform::win32::local_date_from_unix(e.due);
        let label = match crate::holiday::adjustment_for(y, mo, d)? {
            crate::holiday::HolidayAdjustment::Makeup => crate::i18n::t("[调休]"),
            crate::holiday::HolidayAdjustment::OffShift => crate::i18n::t("[假日顺延]"),
        };
        let w: f32 = ui.ctx().fonts_mut(|f| {
            label.chars().map(|c| f.glyph_width(&badge_font, c)).sum()
        });
        Some((label.to_owned(), w + BADGE_GAP))
    });
    let badge_w = hidden_badge_w
        + repeat_badge.as_ref().map_or(0.0, |(_, w)| *w)
        + holiday_badge.as_ref().map_or(0.0, |(_, w)| *w);
    let raw: String = e.text.chars().take(64).collect();
    let snippet = truncate_to_pixels(ui, &raw, ui.available_width() - badge_w);
    // 顶对齐的 9px 小字紧贴在摘要末尾右上角，呈上标角标效果，不带边框或底色。
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 18.0),
        egui::Layout::left_to_right(egui::Align::TOP),
        |ui| {
            ui.spacing_mut().item_spacing.x = BADGE_GAP;
            let mut s = RichText::new(snippet).small();
            if is_done {
                s = s.weak().strikethrough();
            }
            ui.label(s);
            if let Some((label, _)) = &repeat_badge {
                ui.label(
                    RichText::new(label)
                        .size(BADGE_FONT_SIZE)
                        .color(crate::ui::reminder_rule_color(ui_ink)),
                );
            }
            if let Some((label, _)) = &holiday_badge {
                ui.label(
                    RichText::new(label)
                        .size(BADGE_FONT_SIZE)
                        .color(Color32::from_rgb(170, 96, 8)),
                );
            }
            if e.hidden {
                ui.label(
                    RichText::new(crate::i18n::t("[隐藏]"))
                        .size(BADGE_FONT_SIZE)
                        .color(Color32::from_rgb(170, 96, 8)),
                );
            }
        },
    );
    let when = crate::platform::win32::format_local_datetime(e.due);
    let raw_time = format!("{} · {}", when, crate::reminder::format_remaining(e.due));
    // 先按右到左放置按钮，保证「清除 跳转」始终贴齐内容区右边缘，
    // 再把剩余宽度留给左侧绝对时间（按实际字宽截断），不受时间长度影响。
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 20.0),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let mut jump_t = RichText::new(crate::i18n::t("跳转")).small();
            let mut clear_t = RichText::new(crate::i18n::t("清除")).small();
            if is_done {
                jump_t = jump_t.weak();
                clear_t = clear_t.weak();
            }
            let jump = ui.add(egui::Button::new(jump_t));
            let clear = ui.add(egui::Button::new(clear_t));
            let stop_repeat = e.recurrence.map(|_| {
                let mut t = RichText::new(crate::i18n::t("停重复")).small();
                if is_done {
                    t = t.weak();
                }
                ui.add(egui::Button::new(t))
            });
            if jump.clicked() {
                actions.push(NoteAction::FocusReminder(e.note_id.clone(), e.line));
                close = true;
            }
            if clear.clicked() {
                actions.push(NoteAction::ClearLineReminder(e.note_id.clone(), e.line));
            }
            if stop_repeat.is_some_and(|r| r.clicked()) {
                actions.push(NoteAction::StopRecurrence(e.note_id.clone(), e.line));
            }
            let time_w = ui.available_width().max(60.0);
            let time_text = truncate_to_pixels(ui, &raw_time, time_w);
            // 与正文 `@时间` 同色阶：小字号弱色，不抢摘要风头。
            let mut t = RichText::new(time_text).font(mark_font).color(mark_ink);
            if is_done {
                t = t.weak().strikethrough();
            }
            ui.allocate_ui_with_layout(
                egui::vec2(time_w, 20.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.label(t);
                },
            );
        },
    );
    close
}

/// 按当前筛选后的提醒条目数估算竖长条高度，用于首次打开时的视口尺寸与贴靠计算。
pub fn estimate_list_height(
    notes: &[crate::note::Note],
    filter: ReminderFilter,
    soon_mode: SoonMode,
    soon_minutes: u32,
    soon_edit: bool,
    sound_edit: bool,
) -> f32 {
    let now = crate::note::now_sec();
    let all = crate::reminder::collect_inline_reminders(notes, now);
    let cutoff = crate::reminder::soon_cutoff(soon_mode, soon_minutes, now);
    let count = crate::reminder::filter_entries(&all, filter, now, cutoff).len();
    let list_h = if count == 0 {
        0.0
    } else {
        (count as f32 * ENTRY_ROW_H + FIRED_TOGGLE_H).clamp(0.0, 300.0)
    };
    // 标题 28 + 摘要 18 + 筛选条 26 + 编辑浮层约 124 + 列表 + 底部 2 排预设约 201 + 声音/稍后提醒两行约 70 + frame 12
    28.0 + 18.0 + 26.0 + if soon_edit { 124.0 } else { 0.0 }
        + if sound_edit { 116.0 } else { 0.0 }
        + list_h + 201.0 + 70.0 + LIST_MARGIN_Y * 2.0
}

/// 渲染竖长条提醒清单：跨所有便签/页面按到期时间列出全部行内 `@时间` 提醒，
/// 点「跳转」定位到对应便签/页面/行，点「清除」移除该行标记；
/// 底部保留给触发铃铛时光标所在行的快捷设置（5 分 / 1 小时 / 明天 / 后天 / 下周 / 自定义），
/// 以及全局提醒音色选择与试听（`sound` 改动由调用方写回 settings.yaml）。
/// 返回 true 表示应关闭窗口。
pub fn show_list(
    ui: &mut Ui,
    notes: &[crate::note::Note],
    state: &mut ReminderListState,
    actions: &mut Vec<NoteAction>,
    sound: &mut String,
    snooze_minutes: &mut u32,
    soon_minutes: &mut u32,
    soon_mode: &mut SoonMode,
    fired: &HashSet<crate::reminder::FiredKey>,
) -> bool {
    *soon_minutes = reminder::sanitize_soon_window_minutes(*soon_minutes);
    state.soon_mode = *soon_mode;
    let global_click_outside = state.global_click_outside;
    state.global_click_outside = false;
    let win_min = *soon_minutes;
    let now = crate::note::now_sec();
    let cutoff = reminder::soon_cutoff(*soon_mode, win_min, now);
    let all = crate::reminder::collect_inline_reminders(notes, now);
    let entries = crate::reminder::filter_entries(&all, state.filter, now, cutoff);
    let hidden_count = all.iter().filter(|e| e.hidden).count();
    let soon_count = all.iter().filter(|e| e.due <= cutoff).count();
    let mut close = false;
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        if state.soon_edit.is_some() {
            // 编辑态优先消费 Esc：仅取消临期窗口编辑，不关闭提醒清单。
            state.cancel_soon_edit(soon_mode, soon_minutes);
        } else if state.sound_open {
            state.sound_open = false;
        } else {
            close = true;
        }
    }
    if state.soon_edit.is_some() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        state.commit_soon_edit(soon_mode, soon_minutes);
    }

    ui.set_min_width(LIST_WIDTH - LIST_MARGIN_X * 2.0);
    ui.set_max_width(LIST_WIDTH - LIST_MARGIN_X * 2.0);

    // ---- 标题行 ----
    ui.horizontal(|ui| {
        ui.label(RichText::new(crate::i18n::t("提醒清单")).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("×").on_hover_text(crate::i18n::t("关闭")).clicked() {
                if state.soon_edit.is_some() {
                    state.cancel_soon_edit(soon_mode, soon_minutes);
                }
                close = true;
            }
        });
    });
    let mode_label = crate::i18n::soon_window_label(*soon_mode, win_min, now);
    ui.label(RichText::new(crate::i18n::fmt(
        "共 {} 条 · 隐藏 {} 条 · {} {} 条",
        &[&all.len(), &hidden_count, &mode_label, &soon_count],
    )).small().weak());

    // ---- 筛选条：全部 / 仅隐藏 / 临期口径（按内容分宽，双击打开就地编辑浮层） ----
    let mut soon_btn_rect: Option<egui::Rect> = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
        let (w1, w2) = if crate::i18n::current() == crate::i18n::Lang::En {
            (62.0, 96.0)
        } else {
            (54.0, 72.0)
        };
        let w3 = LIST_WIDTH - LIST_MARGIN_X * 2.0 - w1 - w2 - 8.0;
        for (f, label, w) in [
            (ReminderFilter::All, crate::i18n::t("全部"), w1),
            (ReminderFilter::Hidden, crate::i18n::t("仅隐藏"), w2),
            (ReminderFilter::Soon, mode_label.as_str(), w3),
        ] {
            let resp = ui.add_sized([w, 22.0], egui::Button::selectable(state.filter == f, label));
            if f == ReminderFilter::Soon {
                soon_btn_rect = Some(resp.rect);
                let resp = resp.on_hover_text(crate::i18n::t("双击调整临期窗口"));
                if resp.double_clicked() {
                    if state.soon_edit.is_some() {
                        state.commit_soon_edit(soon_mode, soon_minutes);
                    } else {
                        state.begin_soon_edit(*soon_mode, win_min);
                    }
                } else if resp.clicked() {
                    state.filter = f;
                    if state.soon_edit.is_some() {
                        state.commit_soon_edit(soon_mode, soon_minutes);
                    }
                }
            } else if resp.clicked() {
                state.filter = f;
                if state.soon_edit.is_some() {
                    state.commit_soon_edit(soon_mode, soon_minutes);
                }
            }
        }
    });

    // ---- 就地编辑浮层：− / 小时数字框 / + / 截止时刻芯片；Enter 或点击外部生效，Esc 取消 ----
    let popup_rect = if state.soon_edit.is_some() {
        let frame_resp = egui::Frame::group(ui.style()).inner_margin(6.0).show(ui, |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(4.0, 3.0);
                let inner_w = LIST_WIDTH - LIST_MARGIN_X * 2.0 - 12.0;
                let hours = state.soon_draft / 60;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
                    ui.label(RichText::new(crate::i18n::t("临期窗口（小时）")).small().strong());
                    let minus = ui.add_enabled(
                        hours > 1,
                        egui::Button::new("−").min_size([22.0, 22.0].into()),
                    );
                    if minus.clicked() {
                        state.soon_draft = (hours - 1).max(1) * 60;
                        state.soon_draft_text = (state.soon_draft / 60).to_string();
                        state.soon_draft_mode = SoonMode::Duration;
                        *soon_minutes = state.soon_draft;
                        *soon_mode = SoonMode::Duration;
                    }
                    let edit = ui.add_sized(
                        [40.0, 22.0],
                        egui::TextEdit::singleline(&mut state.soon_draft_text)
                            .char_limit(2),
                    );
                    if edit.changed() {
                        let h = parse_soon_draft_hours(&state.soon_draft_text, hours);
                        state.soon_draft = h * 60;
                        state.soon_draft_mode = SoonMode::Duration;
                        *soon_minutes = state.soon_draft;
                        *soon_mode = SoonMode::Duration;
                    }
                    let plus = ui.add_enabled(
                        hours < 24,
                        egui::Button::new("+").min_size([22.0, 22.0].into()),
                    );
                    if plus.clicked() {
                        state.soon_draft = (hours + 1).min(24) * 60;
                        state.soon_draft_text = (state.soon_draft / 60).to_string();
                        state.soon_draft_mode = SoonMode::Duration;
                        *soon_minutes = state.soon_draft;
                        *soon_mode = SoonMode::Duration;
                    }
                });
                ui.label(RichText::new(crate::i18n::t("截止时刻（按当天）")).small().weak());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
                    ui.spacing_mut().button_padding = egui::vec2(2.0, 2.0);
                    let chip_w = (inner_w - 6.0) / 3.0;
                    for (m, label) in [
                        (SoonMode::BeforeNoon, crate::i18n::t("12:00 前")),
                        (SoonMode::BeforeEvening, crate::i18n::t("18:00 前")),
                        (SoonMode::EndOfToday, crate::i18n::t("今天剩余")),
                    ] {
                        let selected = state.soon_draft_mode == m;
                        if ui.add_sized([chip_w, 20.0], egui::Button::selectable(
                            selected, label,
                        )).clicked() {
                            state.soon_draft_mode = m;
                            *soon_mode = m;
                            *soon_minutes = state.soon_draft;
                            state.commit_soon_edit(soon_mode, soon_minutes);
                        }
                    }
                });
                ui.label(RichText::new(crate::i18n::t("步长 1 · 范围 1–24 小时"))
                    .small().weak());
                ui.label(RichText::new(crate::i18n::t("Enter / 点击外部生效 · Esc 取消"))
                    .small().weak());
            });
        });
        Some(frame_resp.response.rect)
    } else {
        None
    };

    // 点击浮层与临期口径按钮之外任意处即提交；进入编辑当帧跳过自身双击。
    if state.soon_edit_just_opened {
        state.soon_edit_just_opened = false;
    } else if state.soon_edit.is_some()
        && (global_click_outside || ui.input(|i| i.pointer.any_click()))
    {
        let pos = ui.input(|i| i.pointer.interact_pos());
        let inside = pos.is_some_and(|p| {
            popup_rect.is_some_and(|r| r.contains(p))
                || soon_btn_rect.is_some_and(|r| r.contains(p))
        });
        if !inside {
            state.commit_soon_edit(soon_mode, soon_minutes);
        }
    }

    if entries.is_empty() {
        ui.add_space(6.0);
        ui.label(RichText::new(crate::i18n::t("暂无提醒")).strong());
        ui.label(RichText::new(crate::i18n::t("在任意行尾写 @HH:MM，或用下方快捷设置")).small().weak());
    } else {
        let mut active = Vec::new();
        let mut done = Vec::new();
        for e in &entries {
            if crate::reminder::is_fired(fired, &e.note_id, e.due, e.line) {
                done.push(e);
            } else {
                active.push(e);
            }
        }
        let visible = active.len() + if state.show_fired { done.len() } else { 0 };
        let max_h = if visible == 0 {
            0.0
        } else {
            (visible as f32 * ENTRY_ROW_H
                + if done.is_empty() { 0.0 } else { FIRED_TOGGLE_H })
                .clamp(0.0, 300.0)
        };
        egui::ScrollArea::vertical().max_height(max_h).show(ui, |ui| {
            for (i, e) in active.iter().enumerate() {
                if i > 0 {
                    ui.separator();
                }
                close |= render_reminder_entry(ui, e, false, actions);
            }
            if !done.is_empty() {
                if !active.is_empty() {
                    ui.separator();
                }
                let label = if state.show_fired {
                    crate::i18n::fmt("- 已提醒 {} 条（收起）", &[&done.len()])
                } else {
                    crate::i18n::fmt("+ 已提醒 {} 条（展开）", &[&done.len()])
                };
                if ui.add(
                    egui::Button::new(RichText::new(label).small().weak()).frame(false),
                ).clicked() {
                    state.show_fired = !state.show_fired;
                }
                if state.show_fired {
                    for e in done {
                        ui.separator();
                        close |= render_reminder_entry(ui, e, true, actions);
                    }
                }
            }
        });
    }

    ui.separator();
    ui.label(RichText::new(crate::i18n::t("为当前行设置提醒")).small().strong());
    if let Some(owner) = notes.iter().find(|n| n.id == state.owner) {
        // 铃铛取自编辑态光标行，正文规范化后可能少一行（末尾空行），钳到真实末行。
        let line = state.line.min(owner.text().split('\n').count().saturating_sub(1));
        let line_label = crate::i18n::fmt("第 {} 行", &[&(line + 1)]);
        ui.label(RichText::new(line_label).small().weak());
        let has_marker = crate::reminder::line_reminder(owner.text(), line, now).is_some();
        let gap = 8.0;
        let w = (LIST_WIDTH - LIST_MARGIN_X * 2.0 - gap * 2.0) / 3.0;
        // 按时间由近到远排 5 个预设，「自定义…」独立收在右下角。
        let presets: [(String, Option<u64>, bool); 6] = [
            (crate::i18n::t("5 分钟后").to_owned(), Some(now + 300), false),
            (crate::i18n::t("1 小时后").to_owned(), Some(now + 3600), false),
            (crate::i18n::t("明日此刻").to_owned(), due_days_ahead(1), false),
            (crate::i18n::t("后日此刻").to_owned(), due_days_ahead(2), false),
            // 「下周」按 +7 天保持同一星期几，与「明日/后日」口径一致。
            (crate::i18n::t("下周此刻").to_owned(), due_days_ahead(7), false),
            (crate::i18n::t("自定义…").to_owned(), None, true),
        ];
        for trio in presets.chunks(3) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (label, due, custom) in trio {
                    if ui.add_sized([w, 24.0], egui::Button::new(label)).clicked() {
                        if *custom || due.is_none() {
                            actions.push(NoteAction::OpenCustomReminder(
                                state.owner.clone(), line,
                            ));
                        } else {
                            actions.push(NoteAction::SetLineReminder(
                                state.owner.clone(), line, *due, true, None,
                            ));
                        }
                        close = true;
                    }
                }
            });
        }
        if has_marker && ui.button(crate::i18n::t("清除本行提醒")).clicked() {
            actions.push(NoteAction::SetLineReminder(
                state.owner.clone(), line, None, false, None,
            ));
            // 清除后保持清单打开，方便连续清理多条提醒。
        }
    }

    ui.separator();
    // 右侧「试听」贴右缘，中间下拉框填满标签与试听之间的空隙。
    // 固定单行高度：避免 with_layout 吃掉剩余全部高度，把下方「稍后提醒」挤出窗口。
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 24.0),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            if ui.small_button(crate::i18n::t("试听")).clicked() {
                crate::sound::play(sound);
            }
            let label = crate::i18n::t("提醒声音");
            let font_id = ui
                .style()
                .text_styles
                .get(&egui::TextStyle::Small)
                .cloned()
                .unwrap_or_default();
            let label_w: f32 =
                ui.fonts_mut(|f| label.chars().map(|c| f.glyph_width(&font_id, c)).sum());
            let gap = ui.spacing().item_spacing.x;
            let combo_w = (ui.available_width() - label_w - gap).max(60.0);
            // 自绘居中按钮替代 ComboBox：ComboBox 的选中文字因右侧箭头的 grow 而贴左。
            let btn = ui.add_sized(
                [combo_w, 22.0],
                egui::Button::new(crate::sound::label(sound)),
            );
            if btn.clicked() {
                state.sound_open = !state.sound_open;
            }
            let tip_x = btn.rect.right() - 10.0;
            let tip_y = btn.rect.center().y;
            ui.painter().add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(tip_x - 4.0, tip_y - 2.0),
                    egui::pos2(tip_x + 4.0, tip_y - 2.0),
                    egui::pos2(tip_x, tip_y + 2.0),
                ],
                ui.visuals().text_color(),
                egui::Stroke::NONE,
            ));
            ui.label(RichText::new(label).small());
        },
    );
    // 就地展开而非浮层：清单视口高度紧贴内容，Popup 会被裁掉（与「重复」下拉同理）。
    if state.sound_open {
        ui.add_space(4.0);
        egui::Frame::group(ui.style()).inner_margin(4.0).show(ui, |ui| {
            ui.set_min_width(LIST_WIDTH - LIST_MARGIN_X * 2.0);
            for &(id, _, _) in crate::sound::SOUND_OPTIONS {
                if ui.selectable_value(sound, id.to_owned(), crate::sound::label(id)).clicked() {
                    state.sound_open = false;
                }
            }
        });
    }
    ui.separator();
    // 稍后提醒时长：0 = 关闭稍后提醒，整行变弱色（iPhone 闹钟式贪睡关闭态）。
    let weak = ui.visuals().weak_text_color();
    ui.visuals_mut().override_text_color = (*snooze_minutes == 0).then_some(weak);
    ui.horizontal(|ui| {
        ui.label(RichText::new(crate::i18n::t("稍后提醒（分钟）")).small());
        ui.add_sized([56.0, 22.0], egui::DragValue::new(snooze_minutes).range(0..=60).speed(1.0));
        let hint = if *snooze_minutes == 0 {
            crate::i18n::t("已关闭").to_owned()
        } else {
            crate::i18n::fmt("{} 分钟后再提醒", &[snooze_minutes])
        };
        ui.label(RichText::new(hint).small().weak());
    });
    ui.visuals_mut().override_text_color = None;
    close
}

/// 当前分钟向下取整到一刻钟（15 分钟）步长：19:46 → 19:45，19:27 → 19:15。
fn floor_quarter_hour(h: u32, min: u32) -> (u32, u32) {
    (h, (min / 15) * 15)
}

/// 按本地日历把当前时刻（一刻钟步长向下取整）顺延 `days` 天。
/// 保持同一时分，不受跨月/夏令时影响。
fn due_days_ahead(days: i32) -> Option<u64> {
    let (y, m, d, h, min) = crate::platform::win32::local_now_parts();
    let (h, min) = floor_quarter_hour(h, min);
    let (ny, nm, nd) = crate::platform::win32::civil_from_days(
        crate::platform::win32::civil_days(y, m, d) + days as i64,
    );
    crate::platform::win32::local_datetime_to_unix(ny, nm, nd, h, min)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if leap { 29 } else { 28 },
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_in_month_handles_leap_years() {
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_month(2100, 2), 28);
        assert_eq!(days_in_month(2000, 2), 29);
        assert_eq!(days_in_month(2026, 4), 30);
    }

    #[test]
    fn local_datetime_to_unix_roundtrips_with_format() {
        let ts = crate::platform::win32::local_datetime_to_unix(2026, 12, 25, 9, 30).unwrap();
        assert_eq!(
            crate::platform::win32::local_datetime_to_unix(2026, 12, 25, 9, 30),
            Some(ts),
        );
        let formatted = crate::platform::win32::format_local_datetime(ts);
        assert_eq!(formatted, "2026/12/25 9:30");
        assert!(formatted.starts_with("2026/12/25"));
    }

    #[test]
    fn picker_renders_without_panic_and_default_is_future() {
        let mut st = CustomReminderState::new("n1".to_owned(), 0);
        let ts = crate::platform::win32::local_datetime_to_unix(
            st.year, st.month, st.day, st.hour, st.minute,
        ).unwrap();
        assert!(ts > crate::note::now_sec());
        let mut actions = Vec::new();
        egui::__run_test_ui(|ui| {
            assert!(!show(ui, &mut st, &mut actions));
        });
        assert!(actions.is_empty());
    }

    #[test]
    fn reminder_list_renders_without_panic() {
        let mut n = crate::note::Note::new(
            "n1".to_owned(), crate::note::NoteColor::Yellow, [0.0, 0.0],
        );
        let due = crate::note::now_sec() + 3600;
        let marker = crate::reminder::format_due_marker(due, crate::note::now_sec());
        *n.text_mut() = format!("交报表 {marker}");
        let mut st = ReminderListState::new("n1".to_owned(), 0);
        let notes = vec![n];
        let mut actions = Vec::new();
        let mut sound = "none".to_owned();
        let mut snooze_minutes = 9;
        let mut soon_minutes = 60;
        let mut soon_mode = SoonMode::EndOfToday;
        let fired = HashSet::new();
        egui::__run_test_ui(|ui| {
            assert!(!show_list(
                ui, &notes, &mut st, &mut actions, &mut sound, &mut snooze_minutes,
                &mut soon_minutes, &mut soon_mode, &fired,
            ));
        });
        assert!(actions.is_empty());
    }

    #[test]
    fn list_position_prefers_right_then_left_without_overlap() {
        let screen = [0.0, 0.0, 1920.0, 1080.0];
        let anchor = [500.0, 300.0];
        let anchor_size = [400.0, 300.0];
        let list_size = [300.0, 400.0];
        let mut a = crate::note::Note::new("a".into(), crate::note::NoteColor::Yellow, anchor);
        a.size = anchor_size;
        let notes = vec![a];
        assert_eq!(list_position(anchor, anchor_size, list_size, &notes, screen), [912.0, 300.0]);

        // 右侧被另一张便签挡住 → 选左侧（间距 12px）
        let mut b = crate::note::Note::new("b".into(), crate::note::NoteColor::Green, [900.0, 280.0]);
        b.size = [360.0, 420.0];
        let notes = vec![notes[0].clone(), b];
        assert_eq!(list_position(anchor, anchor_size, list_size, &notes, screen), [188.0, 300.0]);
    }

    #[test]
    fn list_position_stays_inside_screen_when_crowded() {
        let screen = [0.0, 0.0, 1000.0, 700.0];
        let anchor = [700.0, 400.0];
        let anchor_size = [280.0, 280.0];
        let list_size = [300.0, 500.0];
        let mut a = crate::note::Note::new("a".into(), crate::note::NoteColor::Yellow, anchor);
        a.size = anchor_size;
        let mut b = crate::note::Note::new("b".into(), crate::note::NoteColor::Green, [100.0, 100.0]);
        b.size = [560.0, 560.0];
        let notes = vec![a, b];
        let p = list_position(anchor, anchor_size, list_size, &notes, screen);
        assert!(p[0] >= 8.0 && p[0] + list_size[0] <= 992.0);
        assert!(p[1] >= 8.0 && p[1] + list_size[1] <= 692.0);
    }

    #[test]
    fn local_datetime_to_unix_rejects_invalid_dates() {
        assert!(crate::platform::win32::local_datetime_to_unix(2026, 2, 30, 9, 0).is_none());
        assert!(crate::platform::win32::local_datetime_to_unix(2026, 13, 1, 9, 0).is_none());
        assert!(crate::platform::win32::local_datetime_to_unix(2026, 12, 1, 24, 0).is_none());
        assert!(crate::platform::win32::local_datetime_to_unix(2026, 12, 1, 9, 60).is_none());
    }

    #[test]
    fn reminder_list_filter_renders_and_height_follows_filtered_count() {
        let now = crate::note::now_sec();
        let marker = crate::reminder::format_due_marker(now + 600, now);
        let mut n1 = crate::note::Note::new("n1".into(), crate::note::NoteColor::Yellow, [0.0, 0.0]);
        n1.hidden = true;
        *n1.text_mut() = format!("隐藏便签提醒 {marker}");
        let mut n2 = crate::note::Note::new("n2".into(), crate::note::NoteColor::Green, [10.0, 10.0]);
        *n2.text_mut() = format!("可见便签提醒 {marker}");
        let notes = vec![n1, n2];

        for filter in [ReminderFilter::All, ReminderFilter::Hidden, ReminderFilter::Soon] {
            let mut st = ReminderListState::new("n1".into(), 0);
            st.filter = filter;
            let mut actions = Vec::new();
            let mut sound = "none".to_owned();
            let mut snooze = 0; // 0 = 关闭稍后提醒（设置行弱色）
            let mut soon = 60;
            let mut mode = SoonMode::EndOfToday;
            let fired = HashSet::new();
            egui::__run_test_ui(|ui| {
                assert!(!show_list(
                    ui, &notes, &mut st, &mut actions, &mut sound, &mut snooze, &mut soon,
                    &mut mode, &fired,
                ));
            });
            assert!(actions.is_empty());
        }
        assert!(estimate_list_height(&notes, ReminderFilter::Hidden, SoonMode::EndOfToday, 60, false, false)
            < estimate_list_height(&notes, ReminderFilter::All, SoonMode::EndOfToday, 60, false, false));
        assert!(estimate_list_height(&notes, ReminderFilter::All, SoonMode::EndOfToday, 60, true, false)
            > estimate_list_height(&notes, ReminderFilter::All, SoonMode::EndOfToday, 60, false, false));
        assert!(estimate_list_height(&notes, ReminderFilter::All, SoonMode::EndOfToday, 60, false, true)
            > estimate_list_height(&notes, ReminderFilter::All, SoonMode::EndOfToday, 60, false, false));
        assert_eq!(
            estimate_list_height(&notes, ReminderFilter::Soon, SoonMode::Duration, 60, false, false),
            estimate_list_height(&notes, ReminderFilter::Soon, SoonMode::Duration, 1440, false, false),
        );
    }

    #[test]
    fn minute_char_range_selects_minute_digits_in_all_marker_forms() {
        let cases = [
            ("交报表 @19:17", 0, "@19:17"),
            ("交报表 @12-28 19:17", 0, "@12-28 19:17"),
            ("交报表 @2027-01-03 19:17", 0, "@2027-01-03 19:17"),
            ("第一行\n会议：明天 @12-28 09:05", 1, "@12-28 09:05"),
        ];
        for (plain, line, marker) in cases {
            let (a, b) = crate::ui::editor_view::minute_char_range(plain, line)
                .unwrap_or_else(|| panic!("missing minute range for {plain:?}"));
            let got: String = plain.chars().skip(a).take(b - a).collect();
            let want: String = marker.chars().rev().take(2).collect::<Vec<_>>().into_iter().rev().collect();
            assert_eq!(got, want);
            assert_eq!(b - a, 2);
        }
        assert_eq!(crate::ui::editor_view::minute_char_range("无提醒内容", 0), None);
    }

    #[test]
    fn floor_quarter_hour_rounds_down_to_00_15_30_or_45() {
        assert_eq!(floor_quarter_hour(19, 46), (19, 45));
        assert_eq!(floor_quarter_hour(19, 27), (19, 15));
        assert_eq!(floor_quarter_hour(19, 30), (19, 30));
        assert_eq!(floor_quarter_hour(19, 14), (19, 0));
        assert_eq!(floor_quarter_hour(19, 15), (19, 15));
        assert_eq!(floor_quarter_hour(0, 59), (0, 45));
        assert_eq!(floor_quarter_hour(23, 0), (23, 0));
    }

    #[test]
    fn due_days_ahead_floors_local_hour_minute() {
        let (y, m, d, h, min) = crate::platform::win32::local_now_parts();
        let (fh, fmin) = floor_quarter_hour(h, min);
        let (by, bm, bd) = crate::platform::win32::civil_from_days(
            crate::platform::win32::civil_days(y, m, d) + 7,
        );
        let next_week = due_days_ahead(7).unwrap();
        assert_eq!(
            next_week,
            crate::platform::win32::local_datetime_to_unix(by, bm, bd, fh, fmin).unwrap(),
        );
        assert_eq!(crate::reminder::format_due_hm(next_week), format!("{fh:02}:{fmin:02}"));
    }

    #[test]
    fn soon_edit_state_cancel_and_commit() {
        let mut st = ReminderListState::new("n1".into(), 0);
        let mut win = 60;
        let mut mode = SoonMode::EndOfToday;
        st.begin_soon_edit(mode, win);
        assert_eq!(st.soon_edit, Some((SoonMode::EndOfToday, 60)));
        assert!(st.soon_edit_just_opened);
        st.soon_draft = 180;
        st.soon_draft_text = "3".into();
        st.soon_draft_mode = SoonMode::Duration;
        win = 180; // 实时预览
        mode = SoonMode::Duration;
        st.cancel_soon_edit(&mut mode, &mut win);
        assert_eq!(win, 60);
        assert_eq!(mode, SoonMode::EndOfToday);
        assert!(st.soon_edit.is_none());

        st.begin_soon_edit(mode, win);
        st.soon_draft_mode = SoonMode::BeforeEvening;
        st.commit_soon_edit(&mut mode, &mut win);
        assert_eq!(mode, SoonMode::BeforeEvening);
        assert_eq!(win, 60);
        assert_eq!(st.soon_draft_text, "1");
        assert!(st.soon_edit.is_none());

        st.begin_soon_edit(mode, win);
        st.soon_draft_mode = SoonMode::Duration;
        st.soon_draft_text = "999".into();
        st.commit_soon_edit(&mut mode, &mut win);
        assert_eq!(win, 1440);
        assert_eq!(st.soon_draft_text, "24");
        assert_eq!(mode, SoonMode::Duration);
        assert!(st.soon_edit.is_none());
    }

    #[test]
    fn reminder_list_fired_collapsed_by_default_and_toggleable() {
        let now = crate::note::now_sec();
        let marker = crate::reminder::format_due_marker(now + 600, now);
        let mut n = crate::note::Note::new(
            "n1".into(), crate::note::NoteColor::Yellow, [0.0, 0.0],
        );
        *n.text_mut() = format!("交报表 {marker}");
        let notes = vec![n];
        let entry = crate::reminder::collect_inline_reminders(&notes, now)[0].clone();
        let fired: HashSet<_> = [crate::reminder::FiredKey {
            note_id: entry.note_id, due: entry.due, line: entry.line,
        }].into_iter().collect();

        for show in [false, true] {
            let mut st = ReminderListState::new("n1".into(), 0);
            assert!(!st.show_fired);
            st.show_fired = show;
            let mut actions = Vec::new();
            let mut sound = "none".to_owned();
            let mut snooze = 0;
            let mut soon = 60;
            let mut mode = SoonMode::EndOfToday;
            egui::__run_test_ui(|ui| {
                assert!(!show_list(
                    ui, &notes, &mut st, &mut actions, &mut sound, &mut snooze,
                    &mut soon, &mut mode, &fired,
                ));
            });
            assert!(actions.is_empty());
        }
    }

    #[test]
    fn truncate_to_pixels_reserves_ellipsis_space() {
        egui::__run_test_ui(|ui| {
            assert_eq!(truncate_to_pixels(ui, "下午交报表给主管", 200.0), "下午交报表给主管");
            let cut = truncate_to_pixels(ui, "这是一段很长的提醒摘要内容需要截断", 80.0);
            assert!(cut.ends_with('…'));
            assert!(cut.chars().count() < 14);
        });
    }
}
