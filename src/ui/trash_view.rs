//! 回收站窗口：每条便签信息归一行，复选框支持单个/批量还原与彻底删除。
//! 与「提醒清单」同款白卡 + 细灰描边，固定宽度、高度随内容自适应。

use crate::store::{TrashEntry, TRASH_TTL_SECS};
use crate::ui::NoteAction;
use egui::{Color32, RichText, Ui};
use std::time::{Duration, Instant};

/// 回收站固定宽度（比提醒清单略宽，保证一行放得下复选框 / 标题 / 删除时间 / 剩余天数）。
pub const TRASH_WIDTH: f32 = 340.0;
/// 与全局浮层白卡统一的内边距（见 ui::menu::POPUP_MARGIN_X/Y）。
pub const TRASH_MARGIN_X: f32 = 8.0;
pub const TRASH_MARGIN_Y: f32 = 6.0;
/// 列表最大滚动高度，超过时滚动而不撑爆屏幕。
const MAX_LIST_H: f32 = 360.0;
/// 单条回收站条目占用高度（含分隔留白），用于滚动区高度与窗口估算。
const ROW_H: f32 = 40.0;

const COBALT: Color32 = Color32::from_rgb(0, 72, 155);
const BERRY: Color32 = Color32::from_rgb(166, 43, 67);
const AMBER: Color32 = Color32::from_rgb(192, 123, 42);
const BORDER: Color32 = Color32::from_rgb(216, 221, 227);
const MUTED: Color32 = Color32::from_rgb(154, 163, 173);

/// 不可逆删除的二次确认目标；同一目标 3 秒内再点一次才执行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PurgeKind {
    Selected(Vec<String>),
    Clear,
}

/// 回收站窗口状态：勾选项跨 immediate 视口逐帧保留，last_pos 用于贴靠避让。
#[derive(Clone, Debug, Default)]
pub struct TrashState {
    pub selected: std::collections::HashSet<String>,
    pub last_pos: Option<[f32; 2]>,
    /// 待二次确认的不可逆删除（目标 + 首次点击时刻）。
    pending_purge: Option<(PurgeKind, Instant)>,
}

impl TrashState {
    pub fn new() -> Self {
        Self::default()
    }

    /// 条目被还原/删除后清掉失效的勾选与失效的待确认目标。
    pub fn retain(&mut self, entries: &[TrashEntry]) {
        self.selected.retain(|id| entries.iter().any(|e| &e.note.id == id));
        if let Some((kind, _)) = &self.pending_purge {
            let valid = match kind {
                PurgeKind::Clear => !entries.is_empty(),
                PurgeKind::Selected(ids) => {
                    ids.iter().all(|id| entries.iter().any(|e| &e.note.id == id))
                }
            };
            if !valid {
                self.pending_purge = None;
            }
        }
    }

    /// 首次点击只记录待确认；3 秒内同一目标再点一次返回 Some(kind)。
    pub fn confirm_purge(&mut self, kind: PurgeKind, now: Instant) -> Option<PurgeKind> {
        let same = match &self.pending_purge {
            Some((prev, at)) => prev == &kind && now.duration_since(*at) <= Duration::from_secs(3),
            None => false,
        };
        if same {
            self.pending_purge = None;
            Some(kind)
        } else {
            self.pending_purge = Some((kind, now));
            None
        }
    }

    pub fn pending_purge_kind(&self) -> Option<&PurgeKind> {
        self.pending_purge.as_ref().map(|(k, _)| k)
    }

    pub fn clear_pending_purge(&mut self) {
        self.pending_purge = None;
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
    let now = Instant::now();
    if let Some((_, at)) = &state.pending_purge {
        if now.duration_since(*at) > Duration::from_secs(3) {
            state.clear_pending_purge();
        }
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
            state.clear_pending_purge();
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
            let pending_selected = state.pending_purge_kind() == Some(&PurgeKind::Selected(selected.clone()));
            let del_label = if pending_selected {
                crate::i18n::t("再点一次彻底删除")
            } else {
                crate::i18n::t("彻底删除")
            };
            let del_text = if pending_selected {
                RichText::new(del_label).size(12.0).color(BERRY).strong()
            } else {
                RichText::new(del_label)
                    .size(12.0)
                    .color(if selected.is_empty() { MUTED } else { BERRY })
            };
            let del = ui.add_enabled(
                !selected.is_empty(),
                egui::Button::new(del_text)
                    .fill(Color32::WHITE)
                    .stroke(egui::Stroke::new(1.0, BORDER))
                    .corner_radius(5.0)
                    .min_size([76.0, 24.0].into()),
            );
            if del.clicked() {
                if let Some(PurgeKind::Selected(ids)) =
                    state.confirm_purge(PurgeKind::Selected(selected.clone()), now)
                {
                    actions.push(NoteAction::PurgeTrash(ids));
                }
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
                state.clear_pending_purge();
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
                        state.clear_pending_purge();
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
    let pending_clear = state.pending_purge_kind() == Some(&PurgeKind::Clear);
    let clear_label = if pending_clear {
        crate::i18n::t("再点一次清空回收站")
    } else {
        crate::i18n::t("清空回收站")
    };
    let clear_text = if pending_clear {
        RichText::new(clear_label).size(12.0).color(BERRY).strong()
    } else {
        RichText::new(clear_label).size(12.0).color(BERRY)
    };
    if ui.add(egui::Button::new(clear_text)
        .fill(Color32::WHITE)
        .stroke(egui::Stroke::NONE))
        .clicked()
        && !entries.is_empty()
    {
        if let Some(PurgeKind::Clear) = state.confirm_purge(PurgeKind::Clear, now) {
            actions.push(NoteAction::ClearTrash);
        }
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
    fn purge_requires_same_target_within_three_seconds() {
        let mut st = TrashState::new();
        let t0 = Instant::now();
        let target = PurgeKind::Selected(vec!["n1".to_owned()]);
        assert_eq!(st.confirm_purge(target.clone(), t0), None);
        // 3 秒内同目标再点一次才执行
        assert_eq!(
            st.confirm_purge(target.clone(), t0 + Duration::from_secs(2)),
            Some(target.clone())
        );
        // 超时后需重新两次点击
        assert_eq!(st.confirm_purge(PurgeKind::Clear, t0), None);
        assert_eq!(
            st.confirm_purge(PurgeKind::Clear, t0 + Duration::from_secs(4)),
            None
        );
        assert_eq!(
            st.confirm_purge(PurgeKind::Clear, t0 + Duration::from_secs(5)),
            Some(PurgeKind::Clear)
        );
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
