//! 「便签场景」管理窗口：4 组场景，每组可改名 + 勾选便签（最多 9）+ 打开/刷新/清空。
//!
//! 勾选即把该便签**当前状态**快照进场景（颜色 / 位置 / 大小 / 锁定 / 置顶）；
//! 想更新已勾选便签的状态，点「刷新状态」。
//! 变更即时写盘 + 重建托盘菜单（通过 NoteAction::SaveScene / RenameScene / ClearScene）。

use crate::note::Note;
use crate::scene::{self, SceneConfig, SceneItem, MAX_SCENE_ITEMS, MAX_SCENE_GROUPS};
use crate::ui::NoteAction;
use egui::Ui;

/// 渲染场景管理窗口内容。关闭统一走标题栏的 ×，内容里不再放关闭按钮。
pub fn show(
    ui: &mut Ui,
    scenes: &mut SceneConfig,
    notes: &[Note],
    actions: &mut Vec<NoteAction>,
) {
    ui.vertical(|ui| {
        // 功能说明与快捷键均冗余：快捷键已在每组标题、功能由按钮自解释，不再占正文。
        scenes.ensure_groups(MAX_SCENE_GROUPS);

        for gi in 0..MAX_SCENE_GROUPS {
            let group = &mut scenes.groups[gi];
            let name = if group.name.trim().is_empty() {
                crate::i18n::fmt("场景 {}", &[&(gi + 1)])
            } else {
                group.name.clone()
            };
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

            egui::CollapsingHeader::new(title).show(ui, |ui| {
                ui.add(egui::Separator::default().horizontal().grow(5.0));
                // 改名框：占位提示已说明用途，去掉多余的「名称」标签；
                // 输入变化即写盘 + 重建托盘菜单（不用 lost_focus：跨视口不可靠）。
                let name_id = egui::Id::unique(("scene_name", gi));
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut group.name)
                        .id(name_id)
                        .desired_width(150.0)
                        .hint_text(crate::i18n::fmt("场景 {} —— 点此改名", &[&(gi + 1)])),
                );
                if resp.changed() {
                    actions.push(NoteAction::RenameScene(gi, group.name.clone()));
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
                        let label = if n.tab().title.is_empty() {
                            n.summary()
                        } else {
                            format!("{} — {}", n.tab().title, n.summary())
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
                    if ui.button(crate::i18n::t("打开")).clicked() {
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
}
