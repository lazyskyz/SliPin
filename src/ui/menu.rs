//! 右键菜单：展示态没有任何可见按钮，所有操作都从这里进入。

use crate::note::{now_sec, Mode, Note, NoteColor};
use crate::scene::{SceneConfig, MAX_SCENE_GROUPS, MAX_SCENE_ITEMS};
use crate::ui::{editor_view, EditCommand, NoteAction};
use egui::{Id, RichText, Ui};

/// 右键菜单里「重命名页面」的输入状态：immediate 视口每帧重建，
/// 输入缓冲必须存 ctx data 才能跨帧保留。key 带便签 id 避免多便签串台。
#[derive(Clone, Default)]
struct RenameState {
    owner: String,
    tab_idx: usize,
    buffer: String,
}

fn rename_state_id() -> Id {
    Id::unique("slipin_menu_rename")
}

/// 把提醒时间格式化成「X 分钟后 / X 小时后 / 已到期」。
fn reminder_label(when: u64) -> String {
    let now = now_sec();
    if when <= now {
        crate::i18n::t("提醒已到期").to_owned()
    } else {
        let secs = when - now;
        if secs < 3600 {
            crate::i18n::fmt("{} 分钟后", &[&((secs + 59) / 60)])
        } else {
            crate::i18n::fmt("{} 小时后", &[&((secs + 1799) / 3600)])
        }
    }
}

/// 右列提示按此宽度对齐：视口宽 340 - 左右内边距 16 - item_spacing 8 - 余量 4。
const MENU_CONTENT_W: f32 = 312.0;
/// 二级子菜单统一宽度，使矢量勾右列对齐。
const SUBMENU_W: f32 = 180.0;

fn text_width(ui: &Ui, s: &str, font: &egui::FontId) -> f32 {
    ui.fonts_mut(|f| f.layout_no_wrap(s.to_owned(), font.clone(), egui::Color32::WHITE).size().x)
}

/// 菜单项文字 + 右对齐弱色提示（12px）。提示既用于快捷键，也用于「点击取消」等说明，
/// 一律收进同一条右列，不随主文字长短漂移。
fn labeled(ui: &Ui, text: &str, key: &str) -> egui::WidgetText {
    let mut job = egui::text::LayoutJob::default();
    job.wrap = egui::text::TextWrapping::no_max_width();
    let main_font = egui::TextStyle::Button.resolve(ui.style());
    let hint_font = egui::TextStyle::Small.resolve(ui.style());
    let ink = ui.visuals().text_color();
    let normal = egui::TextFormat {
        font_id: main_font.clone(),
        color: ink,
        ..Default::default()
    };
    job.append(text, 0.0, normal);
    if !key.is_empty() {
        let hspace = (MENU_CONTENT_W - text_width(ui, text, &main_font)
            - text_width(ui, key, &hint_font) - 2.0).max(4.0);
        job.append(key, hspace, egui::TextFormat {
            font_id: hint_font,
            color: ink.gamma_multiply(0.6),
            ..Default::default()
        });
    }
    job.into()
}

/// 子菜单项：选中态由背景高亮 + 行尾矢量勾共同表达，三组统一。
/// 勾用线段绘制，不依赖字体是否含 U+2713/2714 字形。
pub(crate) fn checked_menu_row(ui: &mut Ui, text: &str, checked: bool, enabled: bool) -> egui::Response {
    let resp = ui.add_enabled(
        enabled,
        egui::Button::selectable(checked, "").min_size(egui::vec2(SUBMENU_W, 24.0)),
    );
    let ink = if enabled {
        ui.visuals().text_color()
    } else {
        ui.visuals().widgets.inactive.fg_stroke.color
    };
    let rect = resp.rect;
    ui.painter().text(
        egui::pos2(rect.min.x + 2.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text.to_owned(),
        egui::TextStyle::Button.resolve(ui.style()),
        ink,
    );
    if checked {
        let cx = rect.max.x - 12.0;
        let cy = rect.center().y;
        let stroke = egui::Stroke::new(1.4, ink.gamma_multiply(0.75));
        ui.painter().line_segment(
            [egui::pos2(cx - 4.0, cy), egui::pos2(cx - 1.0, cy + 3.0)],
            stroke,
        );
        ui.painter().line_segment(
            [egui::pos2(cx - 1.0, cy + 3.0), egui::pos2(cx + 5.0, cy - 4.0)],
            stroke,
        );
    }
    resp
}

/// 渲染一张便签的上下文菜单。
pub fn show(
    ui: &mut Ui,
    note: &mut Note,
    index: usize,
    total: usize,
    scenes: &SceneConfig,
    actions: &mut Vec<NoteAction>,
) {
    let id = note.id.clone();

    // 重命名态：菜单切换成单行输入框，回车/「确定」提交，「取消」放弃。
    // 输入缓冲存 ctx data，跨 immediate 视口的逐帧重建保留。
    let ctx = ui.ctx().clone();
    let rsid = rename_state_id();
    let rename = ctx.data(|d| d.get_temp::<RenameState>(rsid));
    if let Some(mut rs) = rename {
        if rs.owner == id {
            ui.label(RichText::new(crate::i18n::t("重命名页面")).strong());
            ui.separator();
            let resp = ui.text_edit_singleline(&mut rs.buffer);
            resp.request_focus();
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
            let mut submit = false;
            let mut cancel = false;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_sized([60.0, 24.0], egui::Button::new(crate::i18n::t("确定"))).clicked() { submit = true; }
                if ui.add_sized([60.0, 24.0], egui::Button::new(crate::i18n::t("取消"))).clicked() { cancel = true; }
            });
            if enter || submit {
                let title = rs.buffer.trim().to_owned();
                if !title.is_empty() {
                    actions.push(NoteAction::RenameTab(id.clone(), rs.tab_idx, title));
                }
                ctx.data_mut(|d| d.remove_temp::<RenameState>(rsid));
                ui.close();
                return;
            }
            if esc || cancel {
                ctx.data_mut(|d| d.remove_temp::<RenameState>(rsid));
                ui.close();
                return;
            }
            ctx.data_mut(|d| d.insert_temp(rsid, rs));
            return;
        }
    }

    ui.label(
        RichText::new(crate::i18n::fmt("便签 {} / {}", &[&(index + 1), &total])).strong(),
    );
    ui.separator();

    // 编辑 / 完成编辑
    if note.mode == Mode::Editor {
        let has_sel = editor_view::has_selection(&ctx, &id, note.active_tab);
        if ui
            .add_enabled(has_sel, egui::Button::new(labeled(ui, crate::i18n::t("复制"), "Ctrl+C")))
            .clicked()
        {
            actions.push(NoteAction::EditCommand(id.clone(), EditCommand::Copy));
            ui.close();
        }
        if ui
            .add_enabled(has_sel, egui::Button::new(labeled(ui, crate::i18n::t("剪切"), "Ctrl+X")))
            .clicked()
        {
            actions.push(NoteAction::EditCommand(id.clone(), EditCommand::Cut));
            ui.close();
        }
        if ui.button(labeled(ui, crate::i18n::t("粘贴"), "Ctrl+V")).clicked() {
            actions.push(NoteAction::EditCommand(id.clone(), EditCommand::Paste));
            ui.close();
        }
        if ui.button(labeled(ui, crate::i18n::t("全选"), "Ctrl+A")).clicked() {
            actions.push(NoteAction::EditCommand(id.clone(), EditCommand::SelectAll));
            ui.close();
        }
        ui.separator();
        if ui.button(labeled(ui, crate::i18n::t("完成编辑（保存）"), "Ctrl+S")).clicked() {
            actions.push(NoteAction::FinishEdit(id.clone()));
            ui.close();
        }
    } else if ui.button(labeled(ui, crate::i18n::t("编辑内容…"), "Ctrl+E")).clicked() {
        actions.push(NoteAction::Edit(id.clone()));
        ui.close();
    }

    // 重命名当前页面：点后菜单切换成输入框（下一帧检测到 ctx data 状态）。
    if ui.button(crate::i18n::t("重命名页面…")).clicked() {
        let cur = note.tabs.get(note.active_tab)
            .map(|t| t.title.clone())
            .unwrap_or_default();
        ctx.data_mut(|d| d.insert_temp(rsid, RenameState {
            owner: id.clone(),
            tab_idx: note.active_tab,
            buffer: cur,
        }));
        ctx.request_repaint();
    }

    // 提醒状态可见：设了提醒才能看到剩余时间，点一下取消。
    if let Some(when) = note.tab().reminder {
        let text = crate::i18n::fmt("⏰ 提醒：{}", &[&reminder_label(when)]);
        if ui.button(labeled(ui, &text, crate::i18n::t("点击取消"))).clicked() {
            actions.push(NoteAction::SetReminder(id.clone(), None));
            ui.close();
        }
    }
    // 行内 @时间 提醒：显示最近一条与总数，标记直接在正文里编辑。
    let inline = crate::reminder::parse_inline_reminders(&note.tab().text, now_sec());
    if !inline.is_empty() {
        let upcoming = inline.iter().filter(|r| r.due >= now_sec()).min_by_key(|r| r.due);
        if let Some(next) = upcoming {
            ui.label(RichText::new(crate::i18n::fmt(
                "行内提醒：{} · 共 {} 条",
                &[&reminder_label(next.due), &inline.len()],
            )).small().weak());
        }
    }

    if ui.button(labeled(ui, crate::i18n::t("隐藏到托盘"), "Ctrl+H")).clicked() {
        actions.push(NoteAction::Hide(id.clone()));
        ui.close();
    }

    ui.separator();

    // 锁定到桌面 / 解除锁定
    let lock_label = if note.locked { crate::i18n::t("取消钉到桌面") } else { crate::i18n::t("钉到桌面上（Win+D 不隐藏）") };
    if ui.button(labeled(ui, lock_label, "Ctrl+L")).clicked()
    {
        actions.push(NoteAction::SetLocked(id.clone(), !note.locked));
        ui.close();
    }

    // 窗口置顶。置顶会自动解除锁定，所以锁定态下也一直显示，
    // 与顶部工具栏菱形按钮行为一致。
    let top_label = if note.topmost { crate::i18n::t("取消窗口置顶") } else { crate::i18n::t("窗口置顶") };
    if ui.button(labeled(ui, top_label, "Ctrl+T")).clicked()
    {
        actions.push(NoteAction::SetTopmost(id.clone(), !note.topmost));
        ui.close();
    }

    // 三色便签
    ui.menu_button(labeled(ui, crate::i18n::t("便签颜色"), "Alt+C"), |ui| {
        ui.set_min_width(SUBMENU_W);
        for c in NoteColor::all() {
            let selected = note.color == c;
            if checked_menu_row(ui, c.label(), selected, true).clicked() {
                actions.push(NoteAction::SetColor(id.clone(), c));
                ui.close();
            }
        }
    });

    // 便签页面：一张便签内的多个页面，切换/新建/关闭从这里进入。
    ui.menu_button(crate::i18n::t("便签页面"), |ui| {
        ui.set_min_width(SUBMENU_W);
        for (i, tab) in note.tabs.iter().enumerate() {
            let title = if tab.title.is_empty() { crate::i18n::t("无标题") } else { &tab.title };
            let active = i == note.active_tab;
            if checked_menu_row(ui, title, active, true).clicked() {
                actions.push(NoteAction::SwitchTab(id.clone(), i));
                ui.close();
            }
        }
        ui.separator();
        if ui.button(crate::i18n::t("新建页面")).clicked() {
            actions.push(NoteAction::AddTab(id.clone()));
            ui.close();
        }
        if note.tabs.len() > 1 && ui.button(crate::i18n::t("关闭当前页面")).clicked() {
            actions.push(NoteAction::CloseTab(id.clone(), note.active_tab));
            ui.close();
        }
    });

    // 添加到便签场景：勾选 = 当前便签已在该组；点一下加入，再点移出。
    // 满员且未加入的组灰掉，避免点了没反应的困惑。
    ui.menu_button(crate::i18n::t("添加到便签场景"), |ui| {
        ui.set_min_width(SUBMENU_W);
        for gi in 0..MAX_SCENE_GROUPS {
            let in_group = scenes.groups.get(gi)
                .map(|g| g.items.iter().any(|it| it.id == id))
                .unwrap_or(false);
            let full = scenes.groups.get(gi)
                .map(|g| g.items.len() >= MAX_SCENE_ITEMS)
                .unwrap_or(false);
            let name = scenes.display_name(gi);
            let enabled = in_group || !full;
            let resp = checked_menu_row(ui, &name, in_group, enabled);
            if resp.clicked() {
                actions.push(NoteAction::ToggleNoteInScene(id.clone(), gi));
                ui.close();
            }
        }
    });

    ui.separator();

    // 便签中心搜索（原在设置面板，齿轮移除后迁入右键菜单）。
    if ui.button(labeled(ui, crate::i18n::t("便签中心（搜索）"), "Ctrl+F")).clicked() {
        actions.push(NoteAction::OpenFinder);
        ui.close();
    }

    ui.separator();

    // 「显示全部 / 全部隐藏 / 退出」统一由系统托盘菜单提供，便签右键菜单不再重复。
    if ui.button(labeled(ui, crate::i18n::t("删除此便签"), "Ctrl+Shift+Del")).clicked() {
        actions.push(NoteAction::Delete(id.clone()));
        ui.close();
    }
}
