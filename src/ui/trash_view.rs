//! 回收站窗口：每条便签信息归一行，复选框支持单个/批量还原与彻底删除。
//! 与「提醒清单」同款白卡 + 细灰描边，固定宽度、高度随内容自适应。

use crate::store::{TrashEntry, TRASH_TTL_SECS};
use crate::ui::NoteAction;
use egui::{Color32, RichText, Ui};

/// 回收站固定宽度（比提醒清单略宽，保证一行放得下复选框 / 标题 / 删除时间 / 剩余天数）。
pub const TRASH_WIDTH: f32 = 340.0;
pub const TRASH_MARGIN_X: f32 = 12.0;
pub const TRASH_MARGIN_Y: f32 = 10.0;
/// 列表最大滚动高度，超过时滚动而不撑爆屏幕。
const MAX_LIST_H: f32 = 360.0;
/// 单条回收站条目占用高度（含分隔留白），用于滚动区高度与窗口估算。
const ROW_H: f32 = 40.0;

const COBALT: Color32 = Color32::from_rgb(0, 72, 155);
const BERRY: Color32 = Color32::from_rgb(166, 43, 67);
const AMBER: Color32 = Color32::from_rgb(192, 123, 42);
const BORDER: Color32 = Color32::from_rgb(216, 221, 227);
const MUTED: Color32 = Color32::from_rgb(154, 163, 173);

/// 回收站窗口状态：勾选项跨 immediate 视口逐帧保留，last_pos 用于贴靠避让。
#[derive(Clone, Debug, Default)]
pub struct TrashState {
    pub selected: std::collections::HashSet<String>,
    pub last_pos: Option<[f32; 2]>,
}

impl TrashState {
    pub fn new() -> Self {
        Self::default()
    }

    /// 条目被还原/删除后清掉失效的勾选。
    pub fn retain(&mut self, entries: &[TrashEntry]) {
        self.selected.retain(|id| entries.iter().any(|e| &e.note.id == id));
    }
}

/// `2026/12/24 16:40` → `12-24 16:40`
fn short_deleted_at(unix: u64) -> String {
    let s = crate::platform::win32::format_local_datetime(unix);
    let mut it = s.splitn(3, '/');
    let _year = it.next();
    let month = it.next();
    let day_hm = it.next();
    match (month, day_hm) {
        (Some(m), Some(dhm)) => format!("{m}-{dhm}"),
        _ => s,
    }
}

/// 距离自动彻底删除还剩几天（向上取整，最少 1 天、最多 7 天）。
pub fn remaining_days(deleted_at: u64) -> i64 {
    let elapsed = crate::note::now_sec().saturating_sub(deleted_at) as i64;
    let left = TRASH_TTL_SECS as i64 - elapsed;
    if left <= 0 {
        0
    } else {
        ((left + 86399) / 86400).clamp(1, 7)
    }
}

/// 按条目数估算窗口高度，用于首帧视口尺寸与贴靠避让。
pub fn estimate_height(entries: &[TrashEntry]) -> f32 {
    28.0 + 18.0 + 30.0 + 44.0
        + (entries.len() as f32 * ROW_H).clamp(0.0, MAX_LIST_H)
        + TRASH_MARGIN_Y * 2.0
}

/// 渲染回收站窗口；返回 true 表示应关闭。
pub fn show(
    ui: &mut Ui,
    entries: &[TrashEntry],
    state: &mut TrashState,
    actions: &mut Vec<NoteAction>,
) -> bool {
    let mut close = false;
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        close = true;
    }

    let inner_w = TRASH_WIDTH - TRASH_MARGIN_X * 2.0;
    ui.set_min_width(inner_w);
    ui.set_max_width(inner_w);

    // ---- 标题行 ----
    ui.horizontal(|ui| {
        ui.label(RichText::new(crate::i18n::t("回收站")).strong().size(15.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("×").on_hover_text(crate::i18n::t("关闭")).clicked() {
                close = true;
            }
        });
    });
    ui.label(RichText::new(crate::i18n::fmt(
        "共 {} 条 · {} 天后自动彻底删除",
        &[&entries.len(), &(TRASH_TTL_SECS / 86400)],
    )).small().color(MUTED));
    ui.separator();

    // ---- 单套操作按钮：勾选后单个或批量还原 / 彻底删除 ----
    let selected: Vec<String> = entries
        .iter()
        .filter(|e| state.selected.contains(&e.note.id))
        .map(|e| e.note.id.clone())
        .collect();
    let all_selected = !entries.is_empty() && selected.len() == entries.len();
    let mut sel_all = all_selected;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
        if ui.checkbox(&mut sel_all, crate::i18n::t("全选")).clicked() {
            if sel_all {
                for e in entries {
                    state.selected.insert(e.note.id.clone());
                }
            } else {
                state.selected.clear();
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
            let del = ui.add_enabled(
                !selected.is_empty(),
                egui::Button::new(
                    RichText::new(crate::i18n::t("彻底删除"))
                        .size(12.0)
                        .color(if selected.is_empty() { MUTED } else { BERRY }),
                )
                .fill(Color32::WHITE)
                .stroke(egui::Stroke::new(1.0, BORDER))
                .corner_radius(5.0)
                .min_size([76.0, 24.0].into()),
            );
            if del.clicked() {
                actions.push(NoteAction::PurgeTrash(selected.clone()));
            }
            let restore = ui.add_enabled(
                !selected.is_empty(),
                egui::Button::new(RichText::new(crate::i18n::t("还原")).size(12.0).color(Color32::WHITE))
                    .fill(COBALT)
                    .stroke(egui::Stroke::new(1.0, COBALT))
                    .corner_radius(5.0)
                    .min_size([58.0, 24.0].into()),
            );
            if restore.clicked() {
                actions.push(NoteAction::RestoreTrash(selected.clone()));
            }
        });
    });

    // ---- 条目列表：每条一行（复选框 + 标题 + 删除时间 + 剩余天数）----
    if entries.is_empty() {
        ui.add_space(12.0);
        ui.label(RichText::new(crate::i18n::t("回收站为空")).small().color(MUTED));
    } else {
        let max_h = (entries.len() as f32 * ROW_H).clamp(0.0, MAX_LIST_H);
        egui::ScrollArea::vertical().max_height(max_h).show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            for (i, e) in entries.iter().enumerate() {
                if i > 0 {
                    ui.add_space(3.0);
                    ui.separator();
                    ui.add_space(3.0);
                }
                let mut checked = state.selected.contains(&e.note.id);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
                    let cb = ui.checkbox(&mut checked, "");
                    if cb.clicked() {
                        if checked {
                            state.selected.insert(e.note.id.clone());
                        } else {
                            state.selected.remove(&e.note.id);
                        }
                    }
                    let title_w = inner_w - 16.0 - 122.0 - 58.0 - 18.0;
                    let title = if e.note.title.trim().is_empty() {
                        crate::i18n::t("无标题")
                    } else {
                        &e.note.title
                    };
                    // 三列统一左对齐、定宽截断，避免短标题在列中居中导致列线不齐。
                    ui.allocate_ui_with_layout(
                        egui::vec2(title_w, 22.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add(egui::Label::new(RichText::new(title).size(12.5).strong()).truncate())
                                .on_hover_text(title);
                        },
                    );
                    ui.allocate_ui_with_layout(
                        egui::vec2(122.0, 22.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add(egui::Label::new(
                                RichText::new(format!(
                                    "{} {}",
                                    crate::i18n::t("删除于"),
                                    short_deleted_at(e.deleted_at),
                                )).size(11.0).color(MUTED),
                            ));
                        },
                    );
                    ui.allocate_ui_with_layout(
                        egui::vec2(58.0, 22.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add(egui::Label::new(
                                RichText::new(crate::i18n::fmt(
                                    "剩余 {} 天",
                                    &[&remaining_days(e.deleted_at)],
                                )).size(11.0).color(AMBER),
                            ));
                        },
                    );
                });
            }
        });
    }

    ui.separator();
    // 关闭入口只保留标题栏右上角 ×，底部不再重复「关闭」。
    if ui.add(egui::Button::new(
        RichText::new(crate::i18n::t("清空回收站")).size(12.0).color(BERRY),
    ).fill(Color32::WHITE).stroke(egui::Stroke::NONE)).clicked() {
        actions.push(NoteAction::ClearTrash);
    }

    close
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_deleted_at_formats_month_day_time() {
        let ts = crate::platform::win32::local_datetime_to_unix(2026, 12, 24, 16, 40).unwrap();
        assert_eq!(short_deleted_at(ts), "12-24 16:40");
    }

    #[test]
    fn remaining_days_counts_down_within_week() {
        let now = crate::note::now_sec();
        assert_eq!(remaining_days(now), 7);
        assert_eq!(remaining_days(now - 86400), 6);
        assert_eq!(remaining_days(now - 6 * 86400 - 3600), 1);
        assert_eq!(remaining_days(now - 8 * 86400), 0);
    }
}
