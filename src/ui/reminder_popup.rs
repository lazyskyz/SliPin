//! 自绘到期提醒弹窗：替代 Win32 原生消息框，提供「知道了」与「稍后提醒」。
//!
//! - 运行期单条/多条同时到期：标题「便签提醒」，底部两按钮；
//! - 启动补弹（程序关闭期间漏掉的 + 稍后提醒到点的）：标题「错过的提醒」，
//!   合并为一条汇总弹窗，每条右侧可单独「稍后提醒」，底部「知道了」一次确认全部；
//! - 稍后提醒时长为 0 时隐藏所有「稍后提醒」按钮，等同关闭贪睡。

use crate::reminder::{FiredKey, PopupItem};
use crate::ui::NoteAction;
use egui::{RichText, Ui};

pub const POPUP_WIDTH: f32 = 380.0;
pub const POPUP_MARGIN_X: f32 = 10.0;
pub const POPUP_MARGIN_Y: f32 = 8.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReminderPopupState {
    pub items: Vec<PopupItem>,
    /// 是否为启动补弹的「错过的提醒」汇总窗口。
    pub missed: bool,
}

impl ReminderPopupState {
    pub fn new(items: Vec<PopupItem>, missed: bool) -> Self {
        Self { items, missed }
    }

    pub fn contains(&self, key: &FiredKey) -> bool {
        self.items.iter().any(|p| &p.key() == key)
    }
}

/// 按条目数估算弹窗高度（用于视口初始尺寸，实际高度由内容收紧）。
pub fn estimate_height(count: usize) -> f32 {
    let list_h = (count as f32 * 66.0).clamp(0.0, 360.0);
    56.0 + list_h + POPUP_MARGIN_Y * 2.0
}

/// 渲染提醒弹窗；返回 true 表示应关闭窗口。
pub fn show(
    ui: &mut Ui,
    state: &mut ReminderPopupState,
    snooze_minutes: u32,
    actions: &mut Vec<NoteAction>,
) -> bool {
    let mut close = false;
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        // Esc 等同「知道了」：用户主动关掉提示即视为已接收，避免反复弹出。
        actions.push(NoteAction::ReminderAcknowledge);
        return true;
    }

    ui.set_min_width(POPUP_WIDTH - POPUP_MARGIN_X * 2.0);
    ui.set_max_width(POPUP_WIDTH - POPUP_MARGIN_X * 2.0);

    let title = if state.missed {
        crate::i18n::t("错过的提醒")
    } else {
        crate::i18n::t("便签提醒")
    };
    ui.label(RichText::new(title).strong());
    if state.items.is_empty() {
        return true;
    }

    let max_h = (state.items.len() as f32 * 66.0).clamp(0.0, 360.0);
    egui::ScrollArea::vertical().max_height(max_h).show(ui, |ui| {
        for (i, item) in state.items.iter().enumerate() {
            if i > 0 {
                ui.separator();
            }
            let when = crate::platform::win32::format_local_datetime(item.due);
            ui.label(RichText::new(when).small().weak());
            let where_label = if item.hidden {
                crate::i18n::fmt("{}（隐藏）", &[&item.note_title])
            } else {
                item.note_title.clone()
            };
            ui.label(RichText::new(where_label).small().weak());
            ui.label(RichText::new(item.text.clone()).small());
            // 汇总弹窗才需要逐条贪睡；单条弹窗用底部按钮即可。
            if state.items.len() > 1 && snooze_minutes > 0 {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(crate::i18n::t("稍后提醒")).clicked() {
                            actions.push(NoteAction::ReminderSnoozeOne(
                                item.note_id.clone(), item.due, item.line,
                            ));
                        }
                    });
                });
            }
        }
    });

    ui.separator();
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if snooze_minutes > 0
            && ui.add_sized(
                [116.0, 24.0],
                egui::Button::new(crate::i18n::fmt(
                    "稍后提醒（{} 分钟）", &[&snooze_minutes],
                )),
            ).clicked()
        {
            actions.push(NoteAction::ReminderSnooze);
            close = true;
        }
        if ui.add_sized([70.0, 24.0], egui::Button::new(crate::i18n::t("知道了"))).clicked() {
            actions.push(NoteAction::ReminderAcknowledge);
            close = true;
        }
    });
    close
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_show_renders_and_acknowledges_without_panic() {
        let item = PopupItem {
            note_id: "n1".into(),
            note_title: "工作".into(),
            line: 0,
            text: "交报表".into(),
            due: crate::note::now_sec() - 10,
            recurrence: None,
            hidden: true,
        };
        let mut st = ReminderPopupState::new(vec![item.clone()], true);
        assert!(st.contains(&item.key()));
        let mut actions = Vec::new();
        egui::__run_test_ui(|ui| {
            assert!(!show(ui, &mut st, 9, &mut actions));
        });
        assert!(actions.is_empty());
    }

    #[test]
    fn snooze_zero_hides_snooze_buttons_and_renders() {
        let items = vec![
            PopupItem {
                note_id: "n1".into(), note_title: "A".into(), line: 0,
                text: "第一条".into(), due: 1, recurrence: None, hidden: false,
            },
            PopupItem {
                note_id: "n2".into(), note_title: "B".into(), line: 1,
                text: "第二条".into(), due: 2, recurrence: None, hidden: true,
            },
        ];
        let mut st = ReminderPopupState::new(items, true);
        let mut actions = Vec::new();
        egui::__run_test_ui(|ui| {
            assert!(!show(ui, &mut st, 0, &mut actions));
        });
        assert!(actions.is_empty());
    }
}
