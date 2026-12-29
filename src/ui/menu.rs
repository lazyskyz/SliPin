//! 右键菜单：展示态没有任何可见按钮，所有操作都从这里进入。

use crate::note::{now_sec, Mode, Note};
use crate::ui::{editor_view, EditCommand, NoteAction};
use egui::{Context, RichText, Ui};

/// 所有浮层白卡统一的圆角与内边距：弹出菜单 / 二级子菜单 / 提醒清单 /
/// 回收站 / 删除提示条 / 快捷键设置行内选择面板共用，避免风格漂移。
pub(crate) const POPUP_CORNER: u8 = 8;
pub(crate) const POPUP_MARGIN_X: i8 = 8;
pub(crate) const POPUP_MARGIN_Y: i8 = 6;
/// 菜单行统一高度与左右文字缩进。
pub(crate) const MENU_ROW_H: f32 = 24.0;
pub(crate) const MENU_TEXT_PAD: f32 = 2.0;
/// 右列弱色提示透明度与矢量勾描边，全菜单共用。
pub(crate) const HINT_GAMMA: f32 = 0.6;
pub(crate) const CHECK_STROKE_W: f32 = 1.4;
pub(crate) const CHECK_STROKE_GAMMA: f32 = 0.75;

/// 菜单视口比内容区多出的宽度：恰好等于白卡左右内边距，使白卡铺满视口无透明边。
pub(crate) const VIEWPORT_PAD: f32 = (POPUP_MARGIN_X * 2) as f32;
/// 主文字与右列提示之间的最小留白。
const GUTTER: f32 = 20.0;
/// 二级子菜单统一宽度，使矢量勾右列对齐。
pub(crate) const SUBMENU_W: f32 = 180.0;

/// 统一的浮层白卡外框（白色）。
pub(crate) fn popup_frame() -> egui::Frame {
    popup_frame_with_fill(egui::Color32::WHITE)
}

/// 带自定义底色的浮层白卡外框（删除提示条保留暖黄警示底色）。
pub(crate) fn popup_frame_with_fill(fill: egui::Color32) -> egui::Frame {
    egui::Frame::NONE
        .fill(fill)
        .corner_radius(egui::CornerRadius::same(POPUP_CORNER))
        .inner_margin(egui::Margin::symmetric(POPUP_MARGIN_X, POPUP_MARGIN_Y))
}

/// 右列弱色提示（改绑捕获/展开态用松石青强调）。
pub(crate) fn hint_color(ink: egui::Color32, active: bool) -> egui::Color32 {
    if active {
        egui::Color32::from_rgb(0x0B, 0x6E, 0x7A)
    } else {
        ink.gamma_multiply(HINT_GAMMA)
    }
}

fn measure(ctx: &Context, s: &str, font: &egui::FontId) -> f32 {
    ctx.fonts_mut(|f| f.layout_no_wrap(s.to_owned(), font.clone(), egui::Color32::WHITE).size().x)
}

/// 右键菜单视口宽度按当前语言的内容自适应：固定 340px 会让短标签与右侧
/// 快捷键之间留出大片空白。测量表覆盖所有状态（编辑态 / 锁定 / 置顶 / 临时提起态），
/// 因此宽度不随便签状态跳动，右列提示始终对齐。
pub(crate) fn content_width(ctx: &Context) -> f32 {
    let style = ctx.style_of(ctx.theme());
    let main_font = egui::TextStyle::Button.resolve(&style);
    let small_font = egui::TextStyle::Small.resolve(&style);
    let main_labels = [
        "编辑内容…", "完成编辑（保存）", "复制", "剪切", "粘贴", "全选",
        "重命名便签…", "隐藏到托盘", "取消钉到桌面", "钉到桌面", "退回桌面",
        "取消窗口置顶", "窗口置顶", "便签颜色", "添加到便签场景",
        "便签中心（搜索）", "删除此便签",
    ];
    let max_main = main_labels
        .iter()
        .map(|s| measure(ctx, &crate::i18n::t(s), &main_font))
        .fold(0.0_f32, f32::max);
    let hints = [
        "Ctrl+E", "Ctrl+C", "Ctrl+X", "Ctrl+V", "Ctrl+A", "Ctrl+S",
        "Ctrl+H", "Ctrl+L", "Ctrl+T", "Alt+C", "Ctrl+F", "Ctrl+Shift+Del",
    ];
    let max_hint = hints
        .iter()
        .map(|s| measure(ctx, s, &small_font))
        .fold(0.0_f32, f32::max);
    // 弱色信息行独占整行，不占右列，只需保证自身完整显示。
    let weak = [
        crate::i18n::fmt("行内提醒：{} · 共 {} 条", &[&"2 小时 15 分后", &3]),
    ];
    let max_weak = weak
        .iter()
        .map(|s| measure(ctx, s, &small_font))
        .fold(0.0_f32, f32::max);
    (max_main + GUTTER + max_hint + 6.0).max(max_weak + 4.0).clamp(192.0, 312.0)
}

pub(crate) fn viewport_width(ctx: &Context) -> f32 {
    content_width(ctx) + VIEWPORT_PAD
}

/// 统一的菜单行：整行等宽命中、左绘主文字、右列弱色提示，行高固定 MENU_ROW_H。
/// 右键菜单、齿轮菜单、二级子菜单与快捷键设置行全部复用此绘制规则。
pub(crate) fn menu_row(
    ui: &mut Ui,
    text: &str,
    hint: &str,
    row_w: f32,
    enabled: bool,
    active: bool,
) -> egui::Response {
    let resp = ui.add_enabled(
        enabled,
        egui::Button::selectable(active, "").min_size(egui::vec2(row_w, MENU_ROW_H)),
    );
    let ink = if enabled {
        ui.visuals().text_color()
    } else {
        ui.visuals().widgets.inactive.fg_stroke.color
    };
    let rect = resp.rect;
    ui.painter().text(
        egui::pos2(rect.min.x + MENU_TEXT_PAD, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text.to_owned(),
        egui::TextStyle::Button.resolve(ui.style()),
        ink,
    );
    if !hint.is_empty() {
        ui.painter().text(
            egui::pos2(rect.max.x - MENU_TEXT_PAD, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            hint.to_owned(),
            egui::TextStyle::Small.resolve(ui.style()),
            hint_color(ink, active),
        );
    }
    resp
}

/// 子菜单项：选中态由背景高亮 + 行尾矢量勾共同表达，三组统一。
/// 勾用线段绘制，不依赖字体是否含 U+2713/2714 字形。
pub(crate) fn checked_menu_row(
    ui: &mut Ui, text: &str, checked: bool, enabled: bool, row_w: f32,
) -> egui::Response {
    let resp = menu_row(ui, text, "", row_w, enabled, checked);
    if checked {
        let ink = if enabled {
            ui.visuals().text_color()
        } else {
            ui.visuals().widgets.inactive.fg_stroke.color
        };
        let cx = resp.rect.max.x - 10.0;
        let cy = resp.rect.center().y;
        let stroke = egui::Stroke::new(CHECK_STROKE_W, ink.gamma_multiply(CHECK_STROKE_GAMMA));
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
/// `menu_origin` 为本菜单视口的屏幕左上角，供二级子菜单定位独立视口。
pub fn show(
    ui: &mut Ui,
    note: &mut Note,
    _index: usize,
    _total: usize,
    peek_raised: bool,
    menu_origin: [f32; 2],
    submenu_open: &mut Option<crate::ui::SubmenuTarget>,
    actions: &mut Vec<NoteAction>,
) -> bool {
    let id = note.id.clone();
    let ctx = ui.ctx().clone();
    let row_w = content_width(&ctx);
    let row = |ui: &mut Ui, text: &str, hint: &str, enabled: bool| {
        menu_row(ui, text, hint, row_w, enabled, false)
    };

    // 编辑 / 完成编辑
    if note.mode == Mode::Editor {
        let has_sel = editor_view::has_selection(&ctx, &id);
        if row(ui, &crate::i18n::t("复制"), "Ctrl+C", has_sel).clicked() {
            actions.push(NoteAction::EditCommand(id.clone(), EditCommand::Copy));
            return true;
        }
        if row(ui, &crate::i18n::t("剪切"), "Ctrl+X", has_sel).clicked() {
            actions.push(NoteAction::EditCommand(id.clone(), EditCommand::Cut));
            return true;
        }
        if row(ui, &crate::i18n::t("粘贴"), "Ctrl+V", true).clicked() {
            actions.push(NoteAction::EditCommand(id.clone(), EditCommand::Paste));
            return true;
        }
        if row(ui, &crate::i18n::t("全选"), "Ctrl+A", true).clicked() {
            actions.push(NoteAction::EditCommand(id.clone(), EditCommand::SelectAll));
            return true;
        }
        ui.separator();
        if row(ui, &crate::i18n::t("完成编辑（保存）"), "Ctrl+S", true).clicked() {
            actions.push(NoteAction::FinishEdit(id.clone()));
            return true;
        }
    } else if row(ui, &crate::i18n::t("编辑内容…"), "Ctrl+E", true).clicked() {
        actions.push(NoteAction::Edit(id.clone()));
        return true;
    }

    // 重命名便签：关闭菜单并让左上角名字进入原地输入态。
    if row(ui, &crate::i18n::t("重命名便签…"), "", true).clicked() {
        actions.push(NoteAction::StartRename(id.clone()));
        return true;
    }

    // 行内 @时间 提醒：显示最近一条与总数，标记直接在正文里编辑。
    let inline = crate::reminder::parse_inline_reminders(note.text(), now_sec());
    if !inline.is_empty() {
        let upcoming = inline.iter().filter(|r| r.due >= now_sec()).min_by_key(|r| r.due);
        if let Some(next) = upcoming {
            ui.label(RichText::new(crate::i18n::fmt(
                "行内提醒：{} · 共 {} 条",
                &[
                    &crate::reminder::format_remaining(next.due),
                    &inline.len(),
                ],
            )).small().weak());
        }
    }

    if row(ui, &crate::i18n::t("隐藏到托盘"), "Ctrl+H", true).clicked() {
        actions.push(NoteAction::Hide(id.clone()));
        return true;
    }

    ui.separator();

    // 临时提起态：复用这一行给出「退回桌面」入口，不显示快捷键，也不改 locked 存档。
    // 平时仍是「钉到桌面 / 取消钉到桌面」，Win+D 说明退到悬停提示。
    if peek_raised {
        if row(ui, &crate::i18n::t("退回桌面"), "", true).clicked() {
            actions.push(NoteAction::ExitPeek);
            return true;
        }
    } else {
        let lock_label = if note.locked { crate::i18n::t("取消钉到桌面") } else { crate::i18n::t("钉到桌面") };
        let lock_btn = row(ui, &lock_label, "Ctrl+L", true);
        if !note.locked {
            lock_btn.clone().on_hover_text(crate::i18n::t("钉到桌面后 Win+D 不隐藏"));
        }
        if lock_btn.clicked() {
            actions.push(NoteAction::SetLocked(id.clone(), !note.locked));
            return true;
        }
    }

    // 窗口置顶。置顶会自动解除锁定，所以锁定态下也一直显示，
    // 与顶部工具栏菱形按钮行为一致。
    let top_label = if note.topmost { crate::i18n::t("取消窗口置顶") } else { crate::i18n::t("窗口置顶") };
    if row(ui, &top_label, "Ctrl+T", true).clicked() {
        actions.push(NoteAction::SetTopmost(id.clone(), !note.topmost));
        return true;
    }

    // 三色便签：与语言子菜单同构，用独立视口白卡 + 矢量勾（避免内置弹层被裁切）。
    let color_row = row(ui, &crate::i18n::t("便签颜色"), "Alt+C", true);
    if color_row.clicked() {
        *submenu_open = Some(crate::ui::SubmenuTarget {
            kind: crate::ui::SubmenuKind::Color,
            note_id: id.clone(),
            pos: [
                menu_origin[0] + color_row.rect.max.x + 2.0,
                menu_origin[1] + color_row.rect.min.y - POPUP_MARGIN_Y as f32,
            ],
        });
        return true;
    }

    // 添加到便签场景：勾选 = 当前便签已在该组；点一下加入，再点移出。
    let scene_row = row(ui, &crate::i18n::t("添加到便签场景"), "", true);
    if scene_row.clicked() {
        *submenu_open = Some(crate::ui::SubmenuTarget {
            kind: crate::ui::SubmenuKind::Scene,
            note_id: id.clone(),
            pos: [
                menu_origin[0] + scene_row.rect.max.x + 2.0,
                menu_origin[1] + scene_row.rect.min.y - POPUP_MARGIN_Y as f32,
            ],
        });
        return true;
    }

    ui.separator();

    // 便签中心搜索（原在设置面板，齿轮移除后迁入右键菜单）。
    if row(ui, &crate::i18n::t("便签中心（搜索）"), "Ctrl+F", true).clicked() {
        actions.push(NoteAction::OpenFinder);
        return true;
    }

    ui.separator();

    // 「显示全部 / 全部隐藏 / 退出」统一由系统托盘菜单提供，便签右键菜单不再重复。
    if row(ui, &crate::i18n::t("删除此便签"), "Ctrl+Shift+Del", true).clicked() {
        actions.push(NoteAction::DeleteImmediate(id.clone()));
        return true;
    }
    false
}
