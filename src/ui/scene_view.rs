//! 「便签场景」管理窗口：5 组场景，每组可改名 + 勾选便签（最多 9）+ 打开/刷新/清空。
//!
//! 勾选即把该便签**当前状态**快照进场景（颜色 / 位置 / 大小 / 锁定 / 置顶）；
//! 想更新已勾选便签的状态，点「刷新状态」。
//! 呼出/收起同键切换；收起时若组内状态变化会询问是否更新快照。
//! 变更即时写盘 + 重建托盘菜单（通过 NoteAction::SaveScene / RenameScene / ClearScene）。

use crate::note::Note;
use crate::scene::{self, SceneConfig, SceneItem, MAX_SCENE_ITEMS, MAX_SCENE_GROUPS};
use crate::ui::NoteAction;
use egui::{Id, Ui};
use std::collections::{BTreeMap, BTreeSet};

/// 场景改名的「本次输入态」：改名仍逐字即时写盘，但记住聚焦瞬间的原名，
/// 供 Esc 撤销本次连续输入（跨视口 lost_focus 不可靠，不能改成失焦提交）。
#[derive(Clone, Default)]
struct SceneRenameState {
    focus_start: BTreeMap<usize, String>,
    edited: BTreeSet<usize>,
}

fn rename_state_id() -> Id {
    Id::unique("slipin_scene_rename")
}

/// 是否存在「已改动但未结束」的场景改名输入态；此时 Esc 应先撤销改名而非关闭窗口。
pub fn rename_active(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<SceneRenameState>(rename_state_id()))
        .map_or(false, |s| !s.edited.is_empty())
}

/// 渲染场景管理窗口内容。关闭统一走标题栏的 ×，内容里不再放关闭按钮。
pub fn show(
    ui: &mut Ui,
    scenes: &mut SceneConfig,
    notes: &[Note],
    actions: &mut Vec<NoteAction>,
) {
    let ctx = ui.ctx().clone();
    let rsid = rename_state_id();
    let mut rename = ctx.data(|d| d.get_temp::<SceneRenameState>(rsid)).unwrap_or_default();
    ui.vertical(|ui| {
        scenes.ensure_groups(MAX_SCENE_GROUPS);

        // 呼出选项：P1 开关，默认关（叠加显示）；勾上后呼出只留该组便签。
        let mut hide_others = scenes.hide_others_on_open;
        let cb = ui.checkbox(
            &mut hide_others,
            crate::i18n::t("呼出场景时隐藏其他便签"),
        ).on_hover_text(crate::i18n::t("先隐藏当前可见的其他便签，只显示该组便签"));
        if cb.clicked() {
            actions.push(NoteAction::SetHideOthersOnOpen(hide_others));
        }
        ui.add(egui::Separator::default().horizontal().grow(5.0));

        for gi in 0..MAX_SCENE_GROUPS {
            let name = scenes.numbered_name(gi);
            let group = &mut scenes.groups[gi];
            let hint = format!("Ctrl+Alt+{}", gi + 1);
            // 折叠标题统一 15px 加粗 + 横线；快捷键提示 12px 弱色右对齐成列。
            let family = ui.style().text_styles
                .get(&egui::TextStyle::Button)
                .map(|f| f.family.clone())
                .unwrap_or_default();
            let title_font = egui::FontId::new(15.0, family);
            let hint_font = egui::TextStyle::Small.resolve(ui.style());
            let ink = ui.visuals().text_color();
            let main_w = ui.fonts_mut(|f| f.layout_no_wrap(name.clone(), title_font.clone(), ink).size().x);
            let hint_w = ui.fonts_mut(|f| f.layout_no_wrap(hint.clone(), hint_font.clone(), ink).size().x);
            let hspace = (ui.available_width() - 34.0 - main_w - hint_w).max(8.0);
            let mut title = egui::text::LayoutJob::default();
            title.append(&name, 0.0, egui::TextFormat {
                font_id: title_font,
                color: ink,
                ..Default::default()
            });
            title.append(&hint, hspace, egui::TextFormat {
                font_id: hint_font,
                color: ink.gamma_multiply(0.6),
                ..Default::default()
            });

            // 标题随改名而变，必须给固定 id_salt，否则改名会换 ID、
            // 折叠状态被重置并把正在输入的 TextEdit 卸载（只写入第一个字符）。
            egui::CollapsingHeader::new(title)
                .id_salt(("slipin_scene_group", gi))
                .show(ui, |ui| {
                ui.add(egui::Separator::default().horizontal().grow(5.0));
                // 改名框：占位提示已说明用途，去掉多余的「名称」标签；
                // 输入变化即写盘 + 重建托盘菜单（不用 lost_focus：跨视口不可靠）。
                // Esc 撤销本次输入态内的所有改动，恢复聚焦前的名称并写盘。
                let before = group.name.clone();
                let name_id = egui::Id::unique(("scene_name", gi));
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut group.name)
                        .id(name_id)
                        .desired_width(150.0)
                        .hint_text(crate::i18n::t("新场景 —— 点此改名")),
                );
                if resp.has_focus() {
                    rename.focus_start.entry(gi).or_insert(before);
                } else {
                    rename.focus_start.remove(&gi);
                    rename.edited.remove(&gi);
                }
                if resp.changed() {
                    rename.edited.insert(gi);
                    actions.push(NoteAction::RenameScene(gi, group.name.clone()));
                }
                if resp.has_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                    rename.focus_start.remove(&gi);
                    rename.edited.remove(&gi);
                }
                if resp.has_focus() && ctx.input(|i| i.key_pressed(egui::Key::Escape))
                    && rename.edited.contains(&gi)
                {
                    if let Some(orig) = rename.focus_start.get(&gi).cloned() {
                        if group.name != orig {
                            group.name = orig;
                            actions.push(NoteAction::RenameScene(gi, group.name.clone()));
                        }
                    }
                    rename.focus_start.remove(&gi);
                    rename.edited.remove(&gi);
                }

                // 便签勾选列表：勾选 = 记入当前快照，取消 = 移出。
                // 上限 9 是真实约束，放悬浮提示里，不再占一整行。
                ui.label(crate::i18n::t("勾选便签")).on_hover_text(crate::i18n::fmt(
                    "最多 {} 张；勾选即记录当前颜色/位置/大小/置顶/锁定",
                    &[&MAX_SCENE_ITEMS],
                ));
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                    for n in notes {
                        let checked = group.items.iter().any(|it| it.id == n.id);
                        let mut c = checked;
                        let label = if n.title.is_empty() {
                            n.summary()
                        } else {
                            format!("{} — {}", n.title, n.summary())
                        };
                        let cb = ui.checkbox(&mut c, label);
                        if cb.clicked() {
                            if c {
                                if group.items.len() < MAX_SCENE_ITEMS {
                                    group.items.push(SceneItem::from_note(n));
                                }
                            } else {
                                group.items.retain(|it| it.id != n.id);
                            }
                            actions.push(NoteAction::SaveScene(gi));
                        }
                    }
                });

                ui.horizontal(|ui| {
                    if ui.button(crate::i18n::t("打开")).on_hover_text(
                        crate::i18n::t("打开 / 收起（同键切换）"),
                    ).clicked() {
                        actions.push(NoteAction::OpenScene(gi));
                    }
                    if ui.button(crate::i18n::t("刷新状态")).on_hover_text(crate::i18n::t("用当前状态覆盖已勾选便签的快照")).clicked() {
                        // 用当前便签状态覆盖已勾选项的快照（复用 snapshot 纯函数）。
                        let ids: Vec<String> = group.items.iter().map(|it| it.id.clone()).collect();
                        group.items = scene::snapshot(notes, &ids);
                        actions.push(NoteAction::SaveScene(gi));
                    }
                    if ui.button(crate::i18n::t("清空")).clicked() {
                        actions.push(NoteAction::ClearScene(gi));
                        // 清空动作在 app 层会清 name/items；这里同步清内存，避免本帧残留。
                        group.items.clear();
                    }
                });
            });
        }
    });
    ctx.data_mut(|d| d.insert_temp(rsid, rename));
}
