//! 自定义提醒日期时间选择器：月历 + 时/分，完整支持任意未来日期。
//! 由 app.rs 的独立 dialog 视口承载，与「便签设置 / 快捷键设置」同一套外观。

use crate::ui::NoteAction;
use egui::{RichText, Ui};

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
            }
        } else {
            Self { owner, line, year: y, month: m, day: d, hour: h, minute: min }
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

    // ---- 时间：与设置面板一致的左标签列 + 时/分 + 2×2 常用时刻 ----
    crate::ui::settings_view::section_title(ui, crate::i18n::t("时间"));
    egui::Frame::group(ui.style()).inner_margin(8.0).show(ui, |ui| {
        ui.set_min_width(PANEL_INNER_W);
        crate::ui::settings_view::field_row(ui, crate::i18n::t("时间"), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(4.0, 2.0);
                ui.add_sized([54.0, 24.0], egui::DragValue::new(&mut state.hour).range(0..=23).speed(0.5));
                ui.label(":");
                ui.add_sized([54.0, 24.0], egui::DragValue::new(&mut state.minute).range(0..=59).speed(0.5));
            });
        });
        crate::ui::settings_view::field_row(ui, "", |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                for pair in [(9, 0), (12, 0), (18, 0), (21, 0)].chunks(2) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for &(h, m) in pair {
                            if ui.add_sized([72.0, 22.0], egui::Button::new(format!("{h:02}:{m:02}"))).clicked() {
                                state.hour = h;
                                state.minute = m;
                            }
                        }
                    });
                }
            });
        });
    });

    // ---- 校验：必须选未来时刻 ----
    let ts = crate::platform::win32::local_datetime_to_unix(
        state.year, state.month, state.day, state.hour, state.minute,
    );
    let valid = ts.is_some_and(|t| t > crate::note::now_sec());
    if !valid {
        ui.label(RichText::new(crate::i18n::t("请选择未来的时间")).small().color(ui.visuals().error_fg_color));
    }

    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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
    });

    ui.spacing_mut().item_spacing = old_spacing;

    if submit {
        if let Some(t) = ts {
            actions.push(NoteAction::SetLineReminder(
                state.owner.clone(), state.line, Some(t),
            ));
        }
    }
    close
}

/// 提醒清单固定宽度（竖长条）；高度随提醒条目数与底部快捷区自适应。
pub const LIST_WIDTH: f32 = 300.0;
/// 清单 Window frame 的左右内边距（用于计算内容宽度，避免与视口宽度正反馈）。
pub const LIST_MARGIN_X: f32 = 10.0;
pub const LIST_MARGIN_Y: f32 = 8.0;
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
}

impl ReminderListState {
    pub fn new(owner: String, line: usize) -> Self {
        Self { owner, line, last_pos: None }
    }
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

/// 按当前提醒条目数估算竖长条高度，用于首次打开时的视口尺寸与贴靠计算。
pub fn estimate_list_height(notes: &[crate::note::Note]) -> f32 {
    let count = crate::reminder::collect_inline_reminders(notes, crate::note::now_sec()).len();
    let list_h = (count as f32 * 78.0).clamp(0.0, 300.0);
    // 标题行 28 + 摘要 18 + 列表 + 分隔与底部快捷区约 160 + frame 上下 16
    28.0 + 18.0 + list_h + 160.0 + LIST_MARGIN_Y * 2.0
}

/// 渲染竖长条提醒清单：跨所有便签/页面按到期时间列出全部行内 `@时间` 提醒，
/// 点「跳转」定位到对应便签/页面/行，点「清除」移除该行标记；
/// 底部保留给触发铃铛时光标所在行的快捷设置（5 分 / 30 分 / 1 小时 / 自定义）。
/// 返回 true 表示应关闭窗口。
pub fn show_list(
    ui: &mut Ui,
    notes: &[crate::note::Note],
    state: &ReminderListState,
    actions: &mut Vec<NoteAction>,
) -> bool {
    let now = crate::note::now_sec();
    let entries = crate::reminder::collect_inline_reminders(notes, now);
    let mut close = false;
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        close = true;
    }

    ui.set_min_width(LIST_WIDTH - LIST_MARGIN_X * 2.0);
    ui.set_max_width(LIST_WIDTH - LIST_MARGIN_X * 2.0);

    // ---- 标题行 ----
    ui.horizontal(|ui| {
        ui.label(RichText::new(crate::i18n::t("提醒清单")).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("×").on_hover_text(crate::i18n::t("关闭")).clicked() {
                close = true;
            }
        });
    });
    ui.label(RichText::new(crate::i18n::fmt(
        "共 {} 条提醒 · 按到期时间排序",
        &[&entries.len()],
    )).small().weak());

    if entries.is_empty() {
        ui.add_space(6.0);
        ui.label(RichText::new(crate::i18n::t("暂无提醒")).strong());
        ui.label(RichText::new(crate::i18n::t("在任意行尾写 @HH:MM，或用下方快捷设置")).small().weak());
    } else {
        let max_h = (entries.len() as f32 * 78.0).clamp(0.0, 300.0);
        egui::ScrollArea::vertical().max_height(max_h).show(ui, |ui| {
            for (i, e) in entries.iter().enumerate() {
                if i > 0 {
                    ui.separator();
                }
                let when = crate::platform::win32::format_local_datetime(e.due);
                ui.label(RichText::new(format!(
                    "{}  ·  {}",
                    when,
                    crate::reminder::format_remaining(e.due),
                )).small().strong());
                ui.label(RichText::new(e.note_title.clone()).small().weak());
                let snippet: String = e.text.chars().take(28).collect();
                ui.label(RichText::new(snippet).small());
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(crate::i18n::t("清除")).clicked() {
                            actions.push(NoteAction::ClearLineReminder(
                                e.note_id.clone(), e.line,
                            ));
                        }
                        if ui.small_button(crate::i18n::t("跳转")).clicked() {
                            actions.push(NoteAction::FocusReminder(
                                e.note_id.clone(), e.line,
                            ));
                            close = true;
                        }
                    });
                });
            }
        });
    }

    ui.separator();
    ui.label(RichText::new(crate::i18n::t("为当前行设置提醒")).small().strong());
    if let Some(owner) = notes.iter().find(|n| n.id == state.owner) {
        let line_label = crate::i18n::fmt("第 {} 行", &[&(state.line + 1)]);
        ui.label(RichText::new(format!("{} · {}", owner.title, line_label)).small().weak());
        let has_marker = crate::reminder::line_reminder(owner.text(), state.line, now).is_some();
        let w = (LIST_WIDTH - LIST_MARGIN_X * 2.0 - 8.0) / 2.0;
        for pair in [
            [(300u64, "5 分钟后"), (1800, "30 分钟后")],
            [(3600, "1 小时后"), (0, "自定义…")],
        ] {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (secs, key) in pair {
                    if ui.add_sized([w, 24.0], egui::Button::new(crate::i18n::t(key))).clicked() {
                        if secs == 0 {
                            actions.push(NoteAction::OpenCustomReminder(
                                state.owner.clone(), state.line,
                            ));
                        } else {
                            actions.push(NoteAction::SetLineReminder(
                                state.owner.clone(), state.line, Some(now + secs),
                            ));
                        }
                        close = true;
                    }
                }
            });
        }
        if has_marker && ui.button(crate::i18n::t("清除本行提醒")).clicked() {
            actions.push(NoteAction::SetLineReminder(
                state.owner.clone(), state.line, None,
            ));
            close = true;
        }
    }
    close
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
        let st = ReminderListState::new("n1".to_owned(), 0);
        let notes = vec![n];
        let mut actions = Vec::new();
        egui::__run_test_ui(|ui| {
            assert!(!show_list(ui, &notes, &st, &mut actions));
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
}
