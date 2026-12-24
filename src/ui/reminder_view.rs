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
pub fn show(ui: &mut Ui, state: &mut CustomReminderState, actions: &mut Vec<NoteAction>) -> bool {
    let mut close = false;
    let mut submit = false;

    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        close = true;
    }

    // ---- 月份切换 ----
    ui.horizontal(|ui| {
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
        ui.label(RichText::new(format!("{:04}-{:02}", state.year, state.month)).strong());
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

    // ---- 星期表头 + 日期网格 ----
    let weekdays = crate::i18n::t("日 一 二 三 四 五 六");
    let (now_y, now_m, now_d, _, _) = crate::platform::win32::local_now_parts();
    let first_wd = (crate::platform::win32::civil_days(state.year, state.month, 1) + 4)
        .rem_euclid(7) as usize;
    let dim = days_in_month(state.year, state.month);

    egui::Grid::new("slipin_reminder_calendar")
        .num_columns(7)
        .spacing([4.0, 2.0])
        .show(ui, |ui| {
            for w in weekdays.split_whitespace() {
                ui.add_sized([34.0, 20.0], egui::Label::new(
                    RichText::new(w).small().weak(),
                ));
            }
            ui.end_row();
            for _ in 0..first_wd {
                ui.add_sized([34.0, 24.0], egui::Label::new(""));
            }
            for d in 1..=dim {
                let selected = d == state.day;
                let today = state.year == now_y && state.month == now_m && d == now_d;
                let text = if today {
                    RichText::new(d.to_string()).strong()
                } else {
                    RichText::new(d.to_string())
                };
                if ui.add_sized([34.0, 24.0], egui::Button::selectable(selected, text)).clicked() {
                    state.day = d;
                }
            }
            ui.end_row();
        });

    ui.separator();

    // ---- 时 / 分 ----
    ui.horizontal(|ui| {
        ui.label(crate::i18n::t("时间"));
        ui.add_sized([52.0, 24.0], egui::DragValue::new(&mut state.hour).range(0..=23).speed(0.5));
        ui.label(":");
        ui.add_sized([52.0, 24.0], egui::DragValue::new(&mut state.minute).range(0..=59).speed(0.5));
    });
    ui.horizontal(|ui| {
        for (h, m) in [(9, 0), (12, 0), (18, 0), (21, 0)] {
            if ui.small_button(format!("{h:02}:{m:02}")).clicked() {
                state.hour = h;
                state.minute = m;
            }
        }
    });

    // ---- 校验：必须选未来时刻 ----
    let ts = crate::platform::win32::local_datetime_to_unix(
        state.year, state.month, state.day, state.hour, state.minute,
    );
    let valid = ts.is_some_and(|t| t > crate::note::now_sec());
    if !valid {
        ui.label(RichText::new(crate::i18n::t("请选择未来的时间")).small().color(ui.visuals().error_fg_color));
    }

    ui.separator();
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

    if submit {
        if let Some(t) = ts {
            actions.push(NoteAction::SetLineReminder(
                state.owner.clone(), state.line, Some(t),
            ));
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
        let now = crate::note::now_sec();
        let ts = crate::platform::win32::local_datetime_to_unix(2026, 12, 25, 9, 30).unwrap();
        let formatted = crate::platform::win32::format_local_datetime(ts);
        assert_eq!(formatted, "2026/12/25 9:30");
        assert!(formatted.starts_with("2026/12/25"));
        assert!(ts > now || now == 0);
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
    fn local_datetime_to_unix_rejects_invalid_dates() {
        assert!(crate::platform::win32::local_datetime_to_unix(2026, 2, 30, 9, 0).is_none());
        assert!(crate::platform::win32::local_datetime_to_unix(2026, 13, 1, 9, 0).is_none());
        assert!(crate::platform::win32::local_datetime_to_unix(2026, 12, 1, 24, 0).is_none());
        assert!(crate::platform::win32::local_datetime_to_unix(2026, 12, 1, 9, 60).is_none());
    }
}
