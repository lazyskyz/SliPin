//! 编辑态：顶部工具条（便签名 / 删除 / 齿轮设置 / 置顶 / 图钉 / 隐藏正文 / 关闭）
//! + Markdown 编辑区 + 底部格式栏（H1 H2 B I 调色盘 复选框 列表 铃铛 +）。

use crate::note::{now_sec, Note};
use crate::platform::win32;
use crate::ui::fonts;
use crate::ui::icons::{self, Icon};
use crate::ui::rich_edit;
use crate::ui::table_edit::{self, EditBlock, TableBlock};
use crate::ui::NoteAction;
use egui::text::{CCursor, CCursorRange};
use egui::widgets::text_edit::TextEditState;
use egui::{Color32, Frame, FontId, Pos2, Rect, Response, RichText, Ui, UiBuilder};
use std::time::{Duration, Instant};

/// 浅黄 chip 图标按钮：按钮本体只提供命中区与 hover，图标用 Painter 手绘覆盖其上。
/// 不用 Unicode 符号做字体文字——中文主字体不含符号字形会渲染成方框豆腐块。
fn icon_button(ui: &mut Ui, icon: Icon, chip: Color32, ink: Color32, tip: &str) -> Response {
    let btn = egui::Button::new("")
        .min_size(egui::vec2(26.0, 22.0))
        .fill(chip)
        .corner_radius(5.0);
    let resp = ui.add(btn);
    // 图钉帽按参考图放大后，整枚图标也单独放大一档（0.90 vs 0.68），
    // 保证 26×22 的顶栏 chip 里钉帽清晰可辨；其它图标保持原比例与对齐。
    let rect = if matches!(icon, Icon::Pin) {
        icons::icon_rect_xl(resp.rect)
    } else {
        icons::icon_rect(resp.rect)
    };
    icons::draw(ui.painter(), rect, icon, ink);
    resp.on_hover_text(tip)
}

/// 格式栏按钮：底色取便签同色系的 chip 色（与同栏调色盘/铃铛一致），
/// hover 时提亮一档。不再用系统灰底或透明底，整条格式栏配色统一。
/// 字号增大一号（微软雅黑 15），对齐用户「图标/文字都放大、含义看得清」的要求。
/// `active` 为锁定态（无选区点 B/I 后待输入样式开启）：按钮压暗并加描边，
/// 像记事本那样让用户看出「接下来输入会带这个样式」。
fn fmt_button(ui: &mut Ui, label: RichText, chip: Color32, ink: Color32, tip: &str, active: bool) -> Response {
    let saved_hover = ui.visuals().widgets.hovered.bg_fill;
    ui.visuals_mut().widgets.hovered.bg_fill = chip.lerp_to_gamma(Color32::WHITE, 0.16);
    let label = label.size(15.0).color(ink);
    let fill = if active { chip.gamma_multiply(0.78) } else { chip };
    let mut btn = egui::Button::new(label)
        .fill(fill)
        .corner_radius(4.0)
        .min_size(egui::vec2(28.0, 26.0));
    if active {
        btn = btn.stroke(egui::Stroke::new(1.2, Color32::from_gray(90)));
    }
    let resp = ui.add(btn).on_hover_text(tip);
    ui.visuals_mut().widgets.hovered.bg_fill = saved_hover;
    resp
}

/// 底部格式栏图标按钮：图标区用「大号」比例（0.86），命中区略放大。
fn bar_icon_button(ui: &mut Ui, icon: Icon, chip: Color32, ink: Color32, tip: &str) -> Response {
    let btn = egui::Button::new("")
        .min_size(egui::vec2(28.0, 26.0))
        .fill(chip)
        .corner_radius(5.0);
    let resp = ui.add(btn);
    icons::draw(ui.painter(), icons::icon_rect_lg(resp.rect), icon, ink);
    resp.on_hover_text(tip)
}

/// 底部格式栏「收敛版」图标按钮：命中区与配色不变，图标比例中等（0.76）。
/// 删除线用这一档——比其它图标小一号，仍清晰但不突兀。
fn bar_icon_button_compact(
    ui: &mut Ui,
    icon: Icon,
    chip: Color32,
    ink: Color32,
    tip: &str,
    active: bool,
) -> Response {
    let fill = if active { chip.gamma_multiply(0.78) } else { chip };
    let mut btn = egui::Button::new("")
        .min_size(egui::vec2(28.0, 26.0))
        .fill(fill)
        .corner_radius(5.0);
    if active {
        btn = btn.stroke(egui::Stroke::new(1.2, Color32::from_gray(90)));
    }
    let resp = ui.add(btn);
    icons::draw(ui.painter(), icons::icon_rect_md(resp.rect), icon, ink);
    resp.on_hover_text(tip)
}

/// 顶部工具条齿轮按钮：点击后由 App 开一个独立菜单视口。
/// 不能用 MenuButton 就地弹层——便签是小窗口，弹层会被窗口边界裁掉，菜单项点不到。
/// 图标画法与同栏其它按钮一致。
fn gear_menu_button(
    ui: &mut Ui,
    chip: Color32,
    ink: Color32,
    note_id: &str,
    actions: &mut Vec<NoteAction>,
) {
    let btn = egui::Button::new("")
        .min_size(egui::vec2(GEAR_BTN_W, TOOLBAR_BTN_H))
        .fill(chip)
        .corner_radius(5.0);
    let resp = ui.add(btn);
    icons::draw(ui.painter(), icons::icon_rect(resp.rect), Icon::Gear, ink);
    if resp.clicked() {
        actions.push(NoteAction::OpenGearMenu(note_id.to_owned()));
    }
    resp.on_hover_text(crate::i18n::t("设置"));
}

/// 底部格式栏带下拉的图标按钮：图标大一号、命中区放大。
fn bar_icon_menu_button(
    ui: &mut Ui,
    icon: Icon,
    chip: Color32,
    ink: Color32,
    tip: &str,
    add_menu: impl FnOnce(&mut Ui),
) -> Response {
    use egui::containers::menu::MenuButton;
    let btn = egui::Button::new("")
        .min_size(egui::vec2(28.0, 26.0))
        .fill(chip)
        .corner_radius(5.0);
    let (resp, _) = MenuButton::from_button(btn).ui(ui, add_menu);
    icons::draw(ui.painter(), icons::icon_rect_lg(resp.rect), icon, ink);
    resp.on_hover_text(tip)
}

/// 按给定字体逐字度量截断，给省略号预留宽度，避免长便签名撑破顶部工具条。
fn truncate_with_font(ui: &Ui, text: &str, font: &FontId, max_w: f32) -> String {
    if max_w <= 12.0 {
        return String::new();
    }
    let (widths, ellipsis_w) = ui.ctx().fonts_mut(|f| {
        (
            text.chars().map(|c| f.glyph_width(font, c)).collect::<Vec<_>>(),
            f.glyph_width(font, '…'),
        )
    });
    let ellipsis_w = if ellipsis_w > 0.0 { ellipsis_w } else { 12.0 };
    let mut w = 0.0;
    let mut out = String::new();
    for (ch, cw) in text.chars().zip(widths) {
        let cw = if cw > 0.0 { cw } else if ch.is_ascii() { 6.5 } else { 12.0 };
        if w + cw + ellipsis_w > max_w {
            return format!("{out}…");
        }
        w += cw;
        out.push(ch);
    }
    out
}

/// 顶部工具条按钮统一高度（与 icon_button 的 26×22 一致）。
const TOOLBAR_BTN_H: f32 = 22.0;
/// 齿轮按钮宽度，同时用于计算「删除」到「齿轮」的最小间距。
const GEAR_BTN_W: f32 = 26.0;
/// 长名字时「删除」与右侧「齿轮」之间至少保留两个齿轮按钮的宽度。
const TOOLBAR_MIN_GAP: f32 = 2.0 * GEAR_BTN_W;
/// 右侧图标组（齿轮 + 4 枚图标按钮 + 内部 item_spacing）的估算宽度，供弹性留白计算。
const TOOLBAR_RIGHT_W: f32 = 172.0;

/// 便签名原地重命名的跨帧输入态：Enter 提交，Esc 放弃；
/// 失焦 / 窗外单击进入约一个系统双击周期的宽限期，期内窗外双击确认，期满放弃且不写盘。
#[derive(Clone, Default)]
struct InlineRenameState {
    owner: String,
    buffer: String,
    armed: bool,
    /// 失焦后的放弃时刻；期内留待窗外双击确认。
    abandon_after: Option<Instant>,
}

fn inline_rename_id() -> egui::Id {
    egui::Id::unique("slipin_inline_rename")
}

fn rename_grace() -> Duration {
    Duration::from_millis(win32::double_click_time_ms())
}

/// 指定便签是否正处于原地重命名输入态（用于强制显示工具条、守卫正文 Esc）。
pub fn inline_rename_active(ctx: &egui::Context, id: &str) -> bool {
    ctx.data(|d| d.get_temp::<InlineRenameState>(inline_rename_id()))
        .map_or(false, |s| s.owner == id)
}

/// 进入原地重命名：预置当前标题，首帧请求输入焦点。
pub fn begin_rename(ctx: &egui::Context, id: &str, current: &str) {
    ctx.data_mut(|d| d.insert_temp(inline_rename_id(), InlineRenameState {
        owner: id.to_owned(),
        buffer: current.to_owned(),
        armed: false,
        abandon_after: None,
    }));
}

/// 取消原地重命名（不改动便签标题）。
pub fn cancel_rename(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove_temp::<InlineRenameState>(inline_rename_id()));
}

/// 每帧检查重命名宽限期：期满按放弃处理，与 Esc/失焦放弃一致、不写盘。
pub fn tick_rename_grace(ctx: &egui::Context) {
    let expired = ctx.data(|d| d.get_temp::<InlineRenameState>(inline_rename_id()))
        .and_then(|s| s.abandon_after)
        .map_or(false, |t| Instant::now() >= t);
    if expired {
        cancel_rename(ctx);
    }
}

/// 全局左键双击落在**所有便签窗口之外**时调用：确认提交，返回 `(note_id, new_title)`。
/// 双击时序由 win32 的 10ms 轮询线程按系统阈值判定，只旁听、不吞事件；
/// 空标题返回 None 并退出输入态。
pub fn confirm_rename_by_outside_double_click(ctx: &egui::Context) -> Option<(String, String)> {
    let rs = ctx.data(|d| d.get_temp::<InlineRenameState>(inline_rename_id()))?;
    cancel_rename(ctx);
    let title = rs.buffer.trim().to_owned();
    if title.is_empty() {
        None
    } else {
        Some((rs.owner, title))
    }
}

/// 顶部工具条：悬停态与编辑态共用。按钮浮在透明带上。
/// 底色必须与便签纸面**绝对一致**：取 `paper_with_opacity(false)`，与 note_view
/// 在悬停/编辑态绘制纸面用的颜色完全同源（含自定义纸面色与不透明度）。
/// 不用 `chip()`——那是向白色混合 60% 的浅色片，和纸面差了一整档。
/// `Button::fill` 会覆盖 egui 的悬停变色，所以 hover 时也不会偏色。
/// 图标为程序化矢量绘制，对齐原型 SVG；功能与中文 tooltip 保持不变。
pub fn toolbar(ui: &mut Ui, note: &mut Note, actions: &mut Vec<NoteAction>) {
    let id = note.id.clone();
    let ink = note.color.ink();
    let chip = note.paper_with_opacity(false);

    ui.horizontal(|ui| {
        let time = crate::platform::win32::format_local_datetime(note.modified / 1000);
        // 左上角显示便签名字，原「最后修改时间」改为悬停浮动提示。
        // 字体固定微软雅黑 12px + 加粗，不跟随便签正文的字体设置。
        let time_font = FontId::new(12.0, fonts::family("msyh"));
        let title = if note.title == "无标题" || note.title.trim().is_empty() {
            crate::i18n::t("无标题")
        } else {
            note.title.as_str()
        };
        // 右侧 5 枚图标 + 删除按钮 + 最小留白；长名字按像素截断，
        // 保证「删除」与「齿轮」之间始终有呼吸距离。
        let spacing = ui.spacing().item_spacing.x;
        let max_w = (ui.available_width()
            - TOOLBAR_RIGHT_W - 26.0 - 2.0 * spacing - TOOLBAR_MIN_GAP)
            .clamp(48.0, 210.0);

        let rsid = inline_rename_id();
        let inline = ui.ctx().data(|d| d.get_temp::<InlineRenameState>(rsid))
            .filter(|s| s.owner == id);
        if let Some(mut rs) = inline {
            // 原地重命名：在名字 chip 位置直接换成单行输入框，不弹独立视口。
            let edit_id = egui::Id::unique(("slipin_inline_rename_edit", &id));
            // 编辑态与正常 chip 同底色、同描边，不出现白底蓝框。
            let saved_selection = ui.visuals().selection.stroke;
            let saved_active = ui.visuals().widgets.active.bg_stroke;
            let flat = egui::Stroke::new(1.0, chip);
            ui.visuals_mut().selection.stroke = flat;
            ui.visuals_mut().widgets.active.bg_stroke = flat;
            let resp = ui.add_sized(
                egui::vec2(max_w, TOOLBAR_BTN_H),
                egui::TextEdit::singleline(&mut rs.buffer)
                    .id(edit_id)
                    .font(time_font)
                    .text_color(ink)
                    .background_color(chip)
                    .desired_width(max_w),
            );
            ui.visuals_mut().selection.stroke = saved_selection;
            ui.visuals_mut().widgets.active.bg_stroke = saved_active;
            resp.clone().on_hover_text(crate::i18n::t("回车生效，Esc 取消，窗外双击确认"));
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
            if enter {
                let new_title = rs.buffer.trim().to_owned();
                if !new_title.is_empty() {
                    actions.push(NoteAction::RenameNote(id.clone(), new_title));
                }
                cancel_rename(ui.ctx());
            } else if esc {
                // Esc 立即放弃：不改动标题，避免误改。
                cancel_rename(ui.ctx());
            } else {
                if rs.armed && resp.lost_focus() && rs.abandon_after.is_none() {
                    // 失焦不立即销毁，留一个系统双击周期等待窗外双击确认；期满按放弃处理。
                    rs.abandon_after = Some(Instant::now() + rename_grace());
                }
                if resp.has_focus() && rs.abandon_after.is_some() {
                    // 焦点回到输入框：继续编辑，取消宽限。
                    rs.abandon_after = None;
                }
                if !rs.armed {
                    resp.request_focus();
                    rs.armed = true;
                }
                ui.ctx().data_mut(|d| d.insert_temp(rsid, rs));
            }
        } else {
            let shown = truncate_with_font(ui, title, &time_font, max_w);
            let tip = format!(
                "{}\n{}",
                crate::i18n::fmt("最后修改时间：{}", &[&time]),
                crate::i18n::t("点击可重命名"),
            );
            let resp = ui.add(
                egui::Button::new(
                    RichText::new(shown).font(time_font).strong().color(ink),
                )
                .min_size(egui::vec2(0.0, TOOLBAR_BTN_H))
                .fill(chip)
                .corner_radius(5.0),
            );
            if resp.clicked() {
                actions.push(NoteAction::StartRename(id.clone()));
            }
            resp.on_hover_text(tip);
        }

        // 删除按钮移到左侧，紧挨在名字后面。
        if icon_button(ui, Icon::Trash, chip, ink, crate::i18n::t("删除此便签")).clicked() {
            actions.push(NoteAction::Delete(id.clone()));
        }

        // 弹性留白：名字短时右侧图标组仍贴最右，长到上限时至少留 TOOLBAR_MIN_GAP。
        let slack = (ui.available_width() - TOOLBAR_RIGHT_W).max(TOOLBAR_MIN_GAP);
        ui.add_space(slack);

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // right_to_left：先加的排在最右。最右=关闭（✕，隐藏到托盘保留数据），
            // 往左依次是 眼睛斜线（正文可见）/ 锁定(图钉) / 置顶(三层棱形)。
            // 关闭与删除语义不同：关闭只隐藏、数据还在，可从托盘/场景重新打开；
            // 删除会连 .md 一起删掉。两者都用图标，靠 tooltip 区分。
            if icon_button(ui, Icon::Close, chip, ink, crate::i18n::t("关闭此便签（隐藏到托盘，数据保留）")).clicked() {
                actions.push(NoteAction::Hide(id.clone()));
            }
            if icon_button(
                ui,
                if note.content_visible { Icon::EyeOff } else { Icon::Eye },
                chip, ink,
                if note.content_visible { crate::i18n::t("隐藏正文") } else { crate::i18n::t("显示正文") },
            ).clicked() {
                actions.push(NoteAction::ToggleContentVisible(id.clone()));
            }
            // 图钉（偏右）：功能改为锁定到桌面（Win+D 不隐藏）。
            // 锁定态把墨色压暗一档作为状态提示，避免和解锁态完全看不出差别。
            if icon_button(
                ui,
                Icon::Pin,
                chip,
                if note.locked { ink.gamma_multiply(0.6) } else { ink },
                if note.locked { crate::i18n::t("取消钉到桌面") } else { crate::i18n::t("钉到桌面") },
            ).clicked() {
                actions.push(NoteAction::SetLocked(id.clone(), !note.locked));
            }
            // 三层棱形（偏左）：功能改为窗口置顶。
            if icon_button(
                ui,
                Icon::Layers,
                chip, ink,
                if note.topmost { crate::i18n::t("当前置顶，点击取消") } else { crate::i18n::t("窗口置顶") },
            ).clicked() {
                actions.push(NoteAction::SetTopmost(id.clone(), !note.topmost));
            }
            // 齿轮（最左）：设置菜单。right_to_left 里后加的排在置顶左侧。
            gear_menu_button(ui, chip, ink, &id, actions);
        });
    });
}

/// 渲染编辑态正文（顶部工具条、底部格式栏都由 note_view 按纸面几何单独定位）。
/// 整块黄区都是 Markdown 编辑区——照原型，没有标签页栏和分隔横线。
///
/// 返回 TextEdit 渲染前的选区快照，供底部 B/I 按钮使用：按钮点击会让 TextEdit
/// 失焦，egui 在失焦帧把选区折叠成单光标，按钮回调里再也读不到真实选区。
pub fn render(
    ui: &mut Ui,
    note: &mut Note,
    _index: usize,
    font_scale: f32,
    actions: &mut Vec<NoteAction>,
) -> Option<CCursorRange> {
    let id = note.id.clone();
    let ink = note.text_color();
    let pending_edit_cmd = take_edit_command(ui.ctx(), &id);
    let focus_requested = take_editor_focus(ui.ctx(), &id);

    // IME 拼音组合态会吞掉 Ctrl+V（egui 收不到 Paste/Key 事件）。用硬件轮询
    // 捕获按下沿：仅当本便签在前台且确实有组合串时，取消组合、读系统剪贴板，
    // 再向本视口投递一次 Event::Paste；同时清掉本帧可能重复到达的 Paste/Ctrl+V。
    // 每帧都先调用 ctrl_v_edge() 以维持按下沿状态，不受条件分支影响。
    if win32::ctrl_v_edge() {
        let hwnd = win32::find_window(&note.window_title());
        if win32::is_foreground(hwnd) && win32::is_ime_composing(hwnd) {
            win32::cancel_ime_composition(hwnd);
            if let Some(text) = win32::clipboard_text() {
                ui.ctx().input_mut(|i| {
                    i.events.retain(|e| {
                        !matches!(e, egui::Event::Paste(_))
                            && !matches!(
                                e,
                                egui::Event::Key { key: egui::Key::V, modifiers, .. }
                                    if modifiers.ctrl
                            )
                    });
                    i.events.push(egui::Event::Paste(text));
                });
            }
        }
    }

    // 所见即所得：首次进入编辑态时把 markdown 解析成「纯文本 + 逐字符样式」，
    // 之后 TextEdit 只编辑 plain，格式按钮只改 styles，看不到 * / # 标记符。
    if note.edit_rich.is_none() {
        note.edit_rich = Some(rich_edit::parse(note.text()));
    }
    let rich = note.edit_rich.as_mut().expect("edit_rich 已在上面初始化");

    // 含 Markdown 表格时走块级所见即所得：表格以网格渲染、单元格直接填写。
    // 无表格时保持原有单一 TextEdit 路径，零回归。
    if table_edit::split_blocks(rich)
        .iter()
        .any(|b| matches!(b, EditBlock::Table(_)))
    {
        return render_blocks(ui, note, font_scale, actions, ink, pending_edit_cmd, focus_requested);
    }

    // ---- 正文编辑区（占满黄块，无标签栏/分隔线）----
    let avail = ui.available_rect_before_wrap();
    let font_id = FontId::new(
        note.style.font_size * font_scale,
        fonts::family(&note.style.font_family),
    );
    // TextEdit 取「可用高度」与「文本真实高度」的较大值：文本少时填满可用区，
    // 点下方空白也能聚焦；文本多时按真实高度撑开，让外层 ScrollArea 的
    // content_size 反映真实内容，供滚动条和自动增高使用（否则恒定填满会让
    // content_size 永远等于窗口高度，自动增高形成正反馈直到占满屏幕）。
    let wrap_width = (avail.width() - 12.0).max(40.0);
    let row_ratio = ui.fonts_mut(|f| f.row_height(&FontId::new(100.0, font_id.family.clone())) / 100.0);
    let line_spacing = note.style.line_spacing;
    let probe_job = rich_edit::edit_job(
        rich,
        font_id.clone(),
        ink,
        wrap_width,
        line_spacing,
        row_ratio,
    );
    let natural_h = ui.fonts_mut(|f| f.layout_job(probe_job)).size().y + 12.0;
    let edit_h = avail.height().max(natural_h).max(60.0);
    let edit_id = egui::Id::unique(("slipin_editor", id.as_str()));
    // egui 的 widget focus 按 viewport_id 隔离：NoteAction::Edit 在根视口处理，
    // 必须把焦点请求排到便签自己的 immediate viewport 里，TextEdit 才会吃到键盘。
    if focus_requested {
        ui.memory_mut(|m| m.request_focus(edit_id));
    }
    let jump_line = take_editor_jump(ui.ctx(), &id);
    let format_key = format_selection_id(id.as_str());
    // 选区快照：TextEdit 失焦帧 egui 会把选区折叠成单光标，点格式栏按钮正是失焦帧，
    // 所以要在渲染前读取上一帧的真实选区，供按钮回调使用。索引现在对应 plain 字符。
    let selection_snapshot = TextEditState::load(ui.ctx(), edit_id)
        .and_then(|s| s.cursor.char_range())
        .filter(|r| !r.is_empty());
    if let Some(r) = selection_snapshot.clone() {
        let [lo, hi] = r.sorted_cursors();
        store_format_selection(ui.ctx(), format_key, (lo.index.0, hi.index.0));
    }
    // 右键菜单来自独立视口，点击会抢走 egui 焦点；先把焦点还给 TextEdit，
    // 再投递与快捷键同源的 Event，保证复制/剪切/粘贴/全选都走同一条路径。
    if let Some(cmd) = pending_edit_cmd {
        ui.memory_mut(|mem| mem.request_focus(edit_id));
        // 右键和点菜单项都会折叠 TextEdit 选区，而菜单的「复制/剪切」启用状态
        // 来自失焦前的选区快照；投递事件前按同一快照恢复选区，避免点了没反应。
        if matches!(cmd, crate::ui::EditCommand::Copy | crate::ui::EditCommand::Cut) {
            let collapsed = TextEditState::load(ui.ctx(), edit_id)
                .and_then(|s| s.cursor.char_range())
                .is_none_or(|r| r.is_empty());
            if collapsed {
                if let Some((a, b)) = ui.ctx().data(|d| d.get_temp::<(usize, usize)>(format_key)) {
                    if a < b {
                        restore_selection(ui.ctx(), edit_id, format_key, (a, b));
                    }
                }
            }
        }
        let event = match cmd {
            crate::ui::EditCommand::Copy => Some(egui::Event::Copy),
            crate::ui::EditCommand::Cut => Some(egui::Event::Cut),
            crate::ui::EditCommand::Paste => win32::clipboard_text().map(egui::Event::Paste),
            crate::ui::EditCommand::SelectAll => Some(egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }),
        };
        if let Some(event) = event {
            ui.ctx().input_mut(|i| i.events.push(event));
            ui.ctx().request_repaint();
        }
    }
    // 按逐字符样式渲染编辑区：显示的是纯文本，标记符不再出现。
    let styles = rich.styles.clone();
    let layouter_font = font_id.clone();
    let mut layouter = move |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap_width: f32| {
        let snapshot = rich_edit::RichText {
            plain: buf.as_str().to_owned(),
            styles: styles.clone(),
        };
        let job = rich_edit::edit_job(
            &snapshot,
            layouter_font.clone(),
            ink,
            wrap_width,
            line_spacing,
            row_ratio,
        );
        ui.fonts_mut(|f| f.layout_job(job))
    };
    // TextEdit 直接编辑 plain（不再带 markdown 标记符）。
    // 先存一份旧 plain，changed 时用它和 rich.plain 做 diff，把样式对齐到新字符。
    let old_plain = rich.plain.clone();
    let resp = ui.add_sized(
        egui::vec2(avail.width(), edit_h),
        egui::TextEdit::multiline(&mut rich.plain)
            .id(edit_id)
            .desired_width(f32::INFINITY)
            .frame(Frame::NONE.inner_margin(6.0))
            .font(font_id)
            .text_color(ink)
            .layouter(&mut layouter)
            .hint_text(crate::i18n::t("在此输入内容 …")),
    );
    if let Some(line) = jump_line {
        apply_editor_jump(ui.ctx(), edit_id, &rich.plain, line);
    }
    if resp.changed() {
        // 用户输入只改了 plain；styles 要按公共前/后缀对齐到新字符，再编码回 markdown。
        // 无选区按 B/I/删除线锁定的样式在这里覆盖到新字符（记事本式待输入状态）。
        let pending = note.edit_pending;
        sync_styles(&old_plain, rich, &pending);
        // 回车时按记事本习惯自动续写列表标记（1. → 2.，- → -，- [ ] → - [ ]），
        // 保证编辑态就显示正确的下一编号，且写盘后不会与展示态解析冲突。
        let inserted_marker = rich_edit::continue_list_on_enter(rich, &old_plain);
        let plain_len = rich.plain.chars().count();
        let encoded = rich_edit::encode(rich);
        *note.text_mut() = encoded;
        actions.push(NoteAction::TextChanged(id.clone()));
        if let Some(marker_len) = inserted_marker {
            if let Some(mut state) = TextEditState::load(ui.ctx(), edit_id) {
                if let Some(range) = state.cursor.char_range() {
                    let [_, hi] = range.sorted_cursors();
                    let pos = (hi.index.0 + marker_len).min(plain_len);
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(
                        egui::text::CCursor::new(pos),
                    )));
                    state.store(ui.ctx(), edit_id);
                }
            }
        }
    }
    // 用户打字后，之前记住的选区不再有效。
    // 注意不能在这里按 resp.clicked() 清理：拖拽选区结束时也会带 clicked，
    // 会把刚选好的行清掉，连续点列表按钮又只剩第一行。
    if resp.changed() {
        ui.ctx().data_mut(|d| d.remove_temp::<(usize, usize)>(format_key));
    }
    if !inline_rename_active(ui.ctx(), &id)
        && ui.input(|i| i.key_pressed(egui::Key::Escape))
    {
        actions.push(NoteAction::FinishEdit(id.clone()));
    }
    // Ctrl+滚轮缩放由 note_view 在 ScrollArea 之前统一处理（记事本规则，展示/编辑态都生效）。

    selection_snapshot
}

/// 块级所见即所得编辑：正文按 Markdown 表格切成「文本段 + 表格段」分别渲染。
/// 表格段显示成与展示态一致的网格，每格独立输入，Tab / 方向键切格，末格 Tab 或
/// Enter 追加新行；下方提供 +行/+列/-行/-列 微调。改动即时编码回 Markdown 写盘。
fn render_blocks(
    ui: &mut Ui,
    note: &mut Note,
    font_scale: f32,
    actions: &mut Vec<NoteAction>,
    ink: Color32,
    pending_edit_cmd: Option<crate::ui::EditCommand>,
    focus_requested: bool,
) -> Option<CCursorRange> {
    let id = note.id.clone();
    let mut blocks = table_edit::split_blocks(note.edit_rich.as_ref().expect("edit_rich 已初始化"));
    let avail = ui.available_rect_before_wrap();
    let font_id = FontId::new(
        note.style.font_size * font_scale,
        fonts::family(&note.style.font_family),
    );
    let row_ratio = ui.fonts_mut(|f| f.row_height(&FontId::new(100.0, font_id.family.clone())) / 100.0);
    let line_spacing = note.style.line_spacing;
    let edit_id = egui::Id::unique(("slipin_editor", id.as_str()));
    if focus_requested {
        ui.memory_mut(|m| m.request_focus(edit_id));
    }
    let jump_line = take_editor_jump(ui.ctx(), &id);
    let mut changed = false;

    // 右键菜单命令：Copy/Cut/Paste/SelectAll 都是全局事件，由当前聚焦的 TextEdit 处理。
    if let Some(cmd) = pending_edit_cmd {
        let event = match cmd {
            crate::ui::EditCommand::Copy => Some(egui::Event::Copy),
            crate::ui::EditCommand::Cut => Some(egui::Event::Cut),
            crate::ui::EditCommand::Paste => win32::clipboard_text().map(egui::Event::Paste),
            crate::ui::EditCommand::SelectAll => Some(egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }),
        };
        if let Some(event) = event {
            ui.ctx().input_mut(|i| i.events.push(event));
            ui.ctx().request_repaint();
        }
    }

    let total_blocks = blocks.len();
    for (bi, block) in blocks.iter_mut().enumerate() {
        match block {
            EditBlock::Text { plain, styles } => {
                let mut rich = rich_edit::RichText {
                    plain: std::mem::take(plain),
                    styles: std::mem::take(styles),
                };
                let old_plain = rich.plain.clone();
                let wrap_width = (avail.width() - 12.0).max(40.0);
                let job = rich_edit::edit_job(
                    &rich,
                    font_id.clone(),
                    ink,
                    wrap_width,
                    line_spacing,
                    row_ratio,
                );
                let mut h = ui.fonts_mut(|f| f.layout_job(job)).size().y + 12.0;
                // 末块补足剩余高度，点下方空白也能继续输入；中间块按内容高度，不撑爆。
                if bi + 1 == total_blocks {
                    h = h.max(avail.height());
                }
                let blk_id = if bi == 0 {
                    edit_id
                } else {
                    egui::Id::unique(("slipin_block", id.as_str(), bi))
                };
                let styles_snap = rich.styles.clone();
                let layouter_font = font_id.clone();
                let mut layouter = move |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap_width: f32| {
                    let snapshot = rich_edit::RichText {
                        plain: buf.as_str().to_owned(),
                        styles: styles_snap.clone(),
                    };
                    let job = rich_edit::edit_job(
                        &snapshot,
                        layouter_font.clone(),
                        ink,
                        wrap_width,
                        line_spacing,
                        row_ratio,
                    );
                    ui.fonts_mut(|f| f.layout_job(job))
                };
                let resp = ui.add_sized(
                    egui::vec2(avail.width(), h.max(24.0)),
                    egui::TextEdit::multiline(&mut rich.plain)
                        .id(blk_id)
                        .desired_width(f32::INFINITY)
                        .frame(Frame::NONE.inner_margin(6.0))
                        .font(font_id.clone())
                        .text_color(ink)
                        .layouter(&mut layouter)
                        .hint_text(if bi == 0 { crate::i18n::t("在此输入内容 …") } else { "" }),
                );
                if resp.changed() {
                    let pending = note.edit_pending;
                    sync_styles(&old_plain, &mut rich, &pending);
                    rich_edit::continue_list_on_enter(&mut rich, &old_plain);
                    changed = true;
                }
                *plain = rich.plain;
                *styles = rich.styles;
            }
            EditBlock::Table(table) => {
                if draw_table_editor(ui, &id, bi, table, &font_id, ink, row_ratio, line_spacing) {
                    changed = true;
                }
            }
        }
    }

    if changed {
        let md = table_edit::encode_blocks(&blocks);
        *note.text_mut() = md;
        note.edit_rich = Some(table_edit::blocks_to_rich(&blocks));
        actions.push(NoteAction::TextChanged(id.clone()));
    }
    if let Some(line) = jump_line {
        let plain = note.edit_rich.as_ref().map(|r| r.plain.as_str()).unwrap_or("");
        apply_editor_jump(ui.ctx(), edit_id, plain, line);
    }
    if !inline_rename_active(ui.ctx(), &id)
        && ui.input(|i| i.key_pressed(egui::Key::Escape))
    {
        actions.push(NoteAction::FinishEdit(id.clone()));
    }
    TextEditState::load(ui.ctx(), edit_id)
        .and_then(|s| s.cursor.char_range())
        .filter(|r| !r.is_empty())
}

/// 绘制可填写表格网格：视觉参数与展示态 markdown::draw_table 一致，
/// 每格为独立 TextEdit；Tab / Shift+Tab / Enter / 上下方向键在格间移动。
fn draw_table_editor(
    ui: &mut Ui,
    note_id: &str,
    bi: usize,
    table: &mut TableBlock,
    font_id: &FontId,
    ink: Color32,
    row_ratio: f32,
    line_spacing: f32,
) -> bool {
    let mut changed = false;
    let cols = table.rows.first().map_or(1, Vec::len).max(1);
    let pad_x = 10.0;
    let pad_y = 4.0;
    let row_h = (font_id.size * row_ratio * line_spacing.max(1.0) + pad_y * 2.0).max(24.0);
    let avail_w = ui.available_width().max(80.0);
    let col_w = (avail_w / cols as f32).max(44.0);
    let total_w = col_w * cols as f32;
    let total_h = row_h * table.rows.len() as f32;
    // 只按光标定位表格矩形并推进光标；不要对整个表格先 allocate_exact_size，
    // 否则它的交互层会盖住下方单元格 TextEdit，导致点击单元格无法聚焦。
    let rect = Rect::from_min_size(ui.available_rect_before_wrap().min, egui::vec2(total_w, total_h));
    ui.advance_cursor_after_rect(rect);

    let stroke = egui::Stroke::new(1.0, ink.gamma_multiply(0.45));
    ui.painter().rect_filled(
        Rect::from_min_size(rect.min, egui::vec2(total_w, row_h)),
        0.0,
        Color32::from_black_alpha(18),
    );
    ui.painter().rect(rect, 0.0, Color32::TRANSPARENT, stroke, egui::StrokeKind::Inside);
    for c in 1..cols {
        let x = rect.min.x + col_w * c as f32;
        ui.painter().line_segment(
            [Pos2::new(x, rect.min.y), Pos2::new(x, rect.max.y)],
            stroke,
        );
    }
    for r in 1..table.rows.len() {
        let y = rect.min.y + row_h * r as f32;
        ui.painter().line_segment(
            [Pos2::new(rect.min.x, y), Pos2::new(rect.min.x + total_w, y)],
            stroke,
        );
    }

    let cell_id = |r: usize, c: usize| {
        egui::Id::unique(("slipin_cell", note_id, bi, r, c))
    };
    let mut focus_target: Option<egui::Id> = None;
    let mut append_row = false;
    let row_count = table.rows.len();
    for (r, row) in table.rows.iter_mut().enumerate() {
        for c in 0..cols {
            if row.len() <= c {
                row.push(String::new());
                changed = true;
            }
            let cid = cell_id(r, c);
            let cell_rect = Rect::from_min_size(
                Pos2::new(rect.min.x + col_w * c as f32, rect.min.y + row_h * r as f32),
                egui::vec2(col_w, row_h),
            );
            let resp = ui.scope_builder(UiBuilder::new().max_rect(cell_rect), |ui| {
                ui.add_sized(
                    cell_rect.size(),
                    egui::TextEdit::singleline(&mut row[c])
                        .id(cid)
                        // Frame::NONE 会覆盖 .margin()，必须把内边距写进 frame 才生效。
                        .frame(Frame::NONE.inner_margin(egui::vec2(pad_x, pad_y)))
                        .font(font_id.clone())
                        .text_color(ink)
                        .desired_width(f32::INFINITY),
                )
            }).inner;
            if resp.changed() {
                changed = true;
            }
            if ui.memory(|m| m.focused()) == Some(cid) {
                let shift = ui.input(|i| i.modifiers.shift);
                let tab = ui.input_mut(|i| {
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)
                        || i.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab)
                });
                if tab {
                    if !shift {
                        if c + 1 < cols {
                            focus_target = Some(cell_id(r, c + 1));
                        } else if r + 1 < row_count {
                            focus_target = Some(cell_id(r + 1, 0));
                        } else {
                            append_row = true;
                        }
                    } else if c > 0 {
                        focus_target = Some(cell_id(r, c - 1));
                    } else if r > 0 {
                        focus_target = Some(cell_id(r - 1, cols - 1));
                    }
                } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
                    if r + 1 < row_count {
                        focus_target = Some(cell_id(r + 1, c));
                    } else {
                        append_row = true;
                    }
                } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
                    if r > 0 {
                        focus_target = Some(cell_id(r - 1, c));
                    }
                } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
                    if r + 1 < row_count {
                        focus_target = Some(cell_id(r + 1, c));
                    }
                }
            }
        }
    }
    if append_row {
        table.rows.push(vec![String::new(); cols]);
        focus_target = Some(cell_id(table.rows.len() - 1, 0));
        changed = true;
    }
    if let Some(target) = focus_target {
        ui.memory_mut(|m| m.request_focus(target));
        ui.ctx().request_repaint();
    }

    ui.horizontal(|ui| {
        if ui.small_button(crate::i18n::t("+ 行")).clicked() {
            table.rows.push(vec![String::new(); cols]);
            changed = true;
        }
        if ui.small_button(crate::i18n::t("+ 列")).clicked() {
            for row in &mut table.rows {
                row.push(String::new());
            }
            changed = true;
        }
        if table.rows.len() > 1 && ui.small_button(crate::i18n::t("- 行")).clicked() {
            table.rows.pop();
            changed = true;
        }
        if cols > 1 && ui.small_button(crate::i18n::t("- 列")).clicked() {
            for row in &mut table.rows {
                row.pop();
            }
            changed = true;
        }
    });
    changed
}

/// 用户增删字符后，用编辑前/后的 plain 做公共前后缀 diff，把样式数组对齐到新字符。
/// - 公共前缀、公共后缀保留原样式；
/// - 中间新增的字符继承「插入点左侧」的样式（新行首则继承右侧或默认）；
/// - 中间被删除的字符其样式随之丢弃。
fn sync_styles(
    old_plain: &str,
    rich: &mut rich_edit::RichText,
    pending: &rich_edit::PendingStyle,
) {
    let old: Vec<char> = old_plain.chars().collect();
    let new: Vec<char> = rich.plain.chars().collect();
    let old_styles = std::mem::take(&mut rich.styles);

    let mut pre = 0usize;
    while pre < old.len() && pre < new.len() && old[pre] == new[pre] {
        pre += 1;
    }
    let mut suf = 0usize;
    while suf < old.len() - pre
        && suf < new.len() - pre
        && old[old.len() - 1 - suf] == new[new.len() - 1 - suf]
    {
        suf += 1;
    }

    let old_mid = old.len() - pre - suf;
    let new_mid = new.len() - pre - suf;
    // 插入点左侧样式：优先取前缀末字符，否则取后缀首字符，再否则默认。
    let mut inherit = old_styles
        .get(pre.wrapping_sub(1))
        .or_else(|| old_styles.get(pre + old_mid))
        .cloned()
        .unwrap_or_default();
    // 记事本式待输入样式：无选区按 B/I/删除线锁定的位覆盖到新字符。
    // 未锁定的位保持继承值，故默认行为与以前完全一致。
    pending.apply_to(&mut inherit);

    let mut out = Vec::with_capacity(new.len());
    out.extend_from_slice(&old_styles[..pre.min(old_styles.len())]);
    // 换行是「链接 / 标题」的样式重置点：在链接末尾回车、再输入下一行时，
    // 新行不能沿用上一行的 link / heading，否则整行都会变成链接（用户反馈）。
    // 粗体 / 斜体 / 删除线按 Windows 记事本习惯延续，唯独链接和标题按行清零。
    let mut plain_inherit = inherit.clone();
    plain_inherit.link.clear();
    plain_inherit.heading = 0;
    let mut seen_newline = false;
    for &ch in &new[pre..pre + new_mid] {
        let st = if ch == '\n' {
            seen_newline = true;
            let mut nl = inherit.clone();
            nl.link.clear();
            nl.heading = 0;
            nl
        } else if seen_newline {
            plain_inherit.clone()
        } else {
            inherit.clone()
        };
        out.push(st);
    }
    let tail_start = pre + old_mid;
    if tail_start <= old_styles.len() {
        out.extend_from_slice(&old_styles[tail_start..]);
    }
    out.resize(new.len(), plain_inherit);
    rich.styles = out;
}

/// 格式栏记住的「上一次有效选区」跨帧保留。
/// egui 的 TextEdit 每帧都会把存进去的选区折叠成单光标（见 builder.rs），
/// 所以只写回 TextEditState 撑不到用户点开菜单的那一帧；必须另存一份。
fn format_selection_id(note_id: &str) -> egui::Id {
    egui::Id::unique(("slipin_format_selection", note_id))
}

/// 跨视口编辑命令的暂存槽：右键菜单视口写，便签视口下一帧读走执行。
fn pending_edit_command_id() -> egui::Id {
    egui::Id::unique("slipin_pending_edit_command")
}

fn editor_focus_request_id() -> egui::Id {
    egui::Id::unique("slipin_editor_focus_request")
}

/// 请求便签正文 TextEdit 在「便签自己的视口」里获得 egui 焦点。
/// egui 的 Memory::focus 按 viewport_id 隔离，根视口里的 request_focus 对
/// immediate viewport 不生效；必须由 editor_view 在便签视口帧内消费。
pub fn queue_editor_focus(ctx: &egui::Context, note_id: &str) {
    ctx.data_mut(|d| d.insert_temp(editor_focus_request_id(), note_id.to_owned()));
}

fn take_editor_focus(ctx: &egui::Context, note_id: &str) -> bool {
    ctx.data_mut(|d| {
        let hit = d.get_temp::<String>(editor_focus_request_id()).as_deref() == Some(note_id);
        if hit {
            d.remove_temp::<String>(editor_focus_request_id());
        }
        hit
    })
}

/// 跨视口正文光标定位目标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorJump {
    /// 落到指定正文行行首（提醒清单「跳转」用）。
    LineStart(usize),
    /// 选中指定正文行 `@时间` 标记里的两位分钟，直接输入即可改分钟。
    MinuteDigits(usize),
}

impl Default for EditorJump {
    fn default() -> Self {
        Self::LineStart(0)
    }
}

/// 请求便签正文视口把光标落到指定位置，由便签视口消费。
pub fn queue_editor_jump(ctx: &egui::Context, note_id: &str, jump: EditorJump) {
    ctx.data_mut(|d| d.insert_temp(editor_jump_request_id(), (note_id.to_owned(), jump)));
}

fn editor_jump_request_id() -> egui::Id {
    egui::Id::unique("slipin_editor_jump_request")
}

fn take_editor_jump(ctx: &egui::Context, note_id: &str) -> Option<EditorJump> {
    ctx.data_mut(|d| {
        let hit = d.get_temp::<(String, EditorJump)>(editor_jump_request_id());
        match hit {
            Some((owner, jump)) if owner == note_id => {
                d.remove_temp::<(String, EditorJump)>(editor_jump_request_id());
                Some(jump)
            }
            _ => None,
        }
    })
}

/// 第 `line` 行（0 起）行首的字符索引；超出行数时落到文末。
pub fn line_start_char_idx(plain: &str, line: usize) -> usize {
    let byte_idx = if line == 0 {
        0
    } else {
        plain
            .char_indices()
            .filter(|&(_, c)| c == '\n')
            .nth(line - 1)
            .map(|(i, _)| i + 1)
            .unwrap_or(plain.len())
    };
    plain[..byte_idx].chars().count()
}

/// 在编辑缓冲 plain 的指定行中找出 `@HH:MM` 末尾两位分钟的字符区间 [a, b)。
/// 复用提醒标记解析器定位合法 `@时间`，行内其它冒号（如 `说明:12`）不会误命中。
pub fn minute_char_range(plain: &str, line: usize) -> Option<(usize, usize)> {
    let line_start = if line == 0 {
        0
    } else {
        plain
            .char_indices()
            .filter(|&(_, c)| c == '\n')
            .nth(line - 1)
            .map(|(i, _)| i + 1)
            .unwrap_or(plain.len())
    };
    let line_end = plain[line_start..]
        .find('\n')
        .map(|i| line_start + i)
        .unwrap_or(plain.len());
    let content = plain[line_start..line_end].trim_end_matches('\r');
    let marker = crate::reminder::first_stamp_in_line(content, crate::note::now_sec())?;
    let base = plain[..line_start].chars().count();
    let a = base + content[..marker.end - 2].chars().count();
    Some((a, a + 2))
}

/// 按跳转目标设置 TextEdit 选区，并让 TextEdit 获得焦点。
fn apply_editor_jump(ctx: &egui::Context, edit_id: egui::Id, plain: &str, jump: EditorJump) {
    let (a, b) = match jump {
        EditorJump::LineStart(line) => {
            let char_idx = line_start_char_idx(plain, line);
            (char_idx, char_idx)
        }
        EditorJump::MinuteDigits(line) => minute_char_range(plain, line)
            .unwrap_or_else(|| {
                let char_idx = line_start_char_idx(plain, line);
                (char_idx, char_idx)
            }),
    };
    if let Some(mut state) = TextEditState::load(ctx, edit_id) {
        state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(a),
            CCursor::new(b),
        )));
        state.store(ctx, edit_id);
    }
    ctx.memory_mut(|m| m.request_focus(edit_id));
    ctx.request_repaint();
}

pub fn queue_edit_command(ctx: &egui::Context, note_id: &str, cmd: crate::ui::EditCommand) {
    ctx.data_mut(|d| {
        d.insert_temp(
            pending_edit_command_id(),
            (note_id.to_owned(), cmd),
        );
    });
}

pub fn take_edit_command(
    ctx: &egui::Context,
    note_id: &str,
) -> Option<crate::ui::EditCommand> {
    ctx.data_mut(|d| {
        let entry = d.get_temp::<(String, crate::ui::EditCommand)>(pending_edit_command_id());
        match entry {
            Some((owner, cmd)) if owner == note_id => {
                d.remove_temp::<(String, crate::ui::EditCommand)>(pending_edit_command_id());
                Some(cmd)
            }
            _ => None,
        }
    })
}

/// 右键菜单视口判断当前便签是否有非空的文本选区（复用格式栏的选区快照）。
pub fn has_selection(ctx: &egui::Context, note_id: &str) -> bool {
    ctx.data(|d| d.get_temp::<(usize, usize)>(format_selection_id(note_id)))
        .is_some_and(|(a, b)| a < b)
}

fn store_format_selection(ctx: &egui::Context, key: egui::Id, range: (usize, usize)) {
    ctx.data_mut(|d| d.insert_temp(key, range));
}

/// 从 TextEdit 选区快照取出 [a,b) 字符区间（对应所见即所得 plain 的索引）。
/// 按钮点击帧选区已被 egui 折叠，先用渲染前抓的快照；快照也没有时用格式栏
/// 记住的选区（列表菜单跨多帧点击）；都没有才退化为当前光标单点。
fn range_from_snapshot(
    snapshot: Option<CCursorRange>,
    ctx: &egui::Context,
    edit_id: egui::Id,
    format_key: egui::Id,
) -> (usize, usize) {
    if let Some(r) = snapshot {
        let [lo, hi] = r.sorted_cursors();
        return (lo.index.0, hi.index.0);
    }
    if let Some(range) = ctx.data(|d| d.get_temp::<(usize, usize)>(format_key)) {
        return range;
    }
    // 无选区：取激活光标位置，形成空区间 [c,c)。格式按钮作用于「光标所在行」
    // （标题）或从光标起输入的新字符（粗/斜/删除线），而不是错误地落到文首。
    let c = TextEditState::load(ctx, edit_id)
        .and_then(|s| s.cursor.char_range())
        .map(|r| r.primary.index.0)
        .unwrap_or(0);
    (c, c)
}

/// 由 plain 字符索引换算出所在正文行号（0 起）。
/// 富文本编码逐行保真、不改变行数，所以该行号可直接用于 正文的行操作。
pub fn cursor_line(note: &Note, char_idx: usize) -> usize {
    let plain = note.edit_rich.as_ref().map(|r| r.plain.as_str()).unwrap_or("");
    let src = if plain.is_empty() { note.text() } else { plain };
    src.chars().take(char_idx).filter(|&c| c == '\n').count()
}

/// 列表格式改完文本后，把选区恢复到受影响的行。
/// 记事本会保留整段选中，这样连续点「项目符号 / 编号 / 任务」时每次都作用于同一批行；
/// 否则点开菜单会让 TextEdit 失焦、选区折叠，只剩下第一行被改。
fn restore_selection(ctx: &egui::Context, edit_id: egui::Id, key: egui::Id, range: (usize, usize)) {
    if let Some(mut state) = TextEditState::load(ctx, edit_id) {
        state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(range.0),
            CCursor::new(range.1),
        )));
        state.store(ctx, edit_id);
    }
    store_format_selection(ctx, key, range);
}

/// 链接输入弹窗状态：存 ctx data 跨帧保留，避免 TextEdit 每帧被重建清空。
/// 带 owner 便签 id，防止多张便签同时打开时串台。
///
/// `range` 是打开弹窗那一刻冻结的选区区间 [a,b)：链接弹窗跨越多帧，打字期间
/// TextEdit 早已失焦、选区被 egui 折叠成空。若等点「应用」时再读实时选区，
/// 只会得到光标单点，set_link 落在空区间 → 什么都没写进去（曾导致链接失效）。
#[derive(Clone, Default)]
struct LinkDialogState {
    open: bool,
    owner: String,
    url: String,
    range: (usize, usize),
}

fn link_dialog_id(note_id: &str) -> egui::Id {
    egui::Id::unique(("slipin_link_dialog", note_id))
}

/// 链接弹窗的用户意图。
pub enum LinkIntent {
    /// 尚未决定。
    Pending,
    /// 点了「应用」或回车，携带去空白后的地址。
    Apply(String),
    /// 点了「取消」或 Esc。
    Cancel,
}

/// 链接弹窗的公共内容渲染：底栏链接按钮与 Ctrl+K 快捷键共用同一份布局与交互，
/// 避免两处视觉/行为漂移。外框由调用方统一 using dialog_window_frame/dialog_title_frame。
///
/// 布局：简短说明 + 占满宽度的地址输入框 + 右对齐的「取消 / 应用」按钮行；
/// 回车提交、Esc 取消；地址为空时「应用」禁用。
pub fn link_picker_contents(ui: &mut Ui, url: &mut String, id_salt: &str) -> LinkIntent {
    // 弹窗画在便签 viewport 内（约 460px 宽），内容必须收窄以免被窗口边界裁切。
    // 用固定宽度的子 Ui，避免按钮行/说明文字把窗口撑宽。
    const W: f32 = 300.0_f32;
    let mut intent = LinkIntent::Pending;
    let old = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);

    ui.label(RichText::new(crate::i18n::t("为选中的文字添加超链接")).small().weak());
    let resp = ui.add_sized(
        [W, 24.0],
        egui::TextEdit::singleline(url)
            .id(egui::Id::unique(("slipin_link_input", id_salt)))
            .hint_text("https://example.com")
            .desired_width(W),
    );
    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        if !url.trim().is_empty() {
            intent = LinkIntent::Apply(url.trim().to_owned());
        }
    }
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        intent = LinkIntent::Cancel;
    }
    resp.request_focus();

    // right_to_left：先加的排最右。从右到左依次「应用、取消」，
    // 视觉顺序即「取消、应用」；不依赖 available_width，窗口不会被撑宽。
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui.add_enabled(!url.trim().is_empty(), egui::Button::new(crate::i18n::t("应用"))).clicked() {
            intent = LinkIntent::Apply(url.trim().to_owned());
        }
        if ui.button(crate::i18n::t("取消")).clicked() {
            intent = LinkIntent::Cancel;
        }
    });

    ui.spacing_mut().item_spacing = old;
    intent
}

/// 格式按钮高亮：有选区时反映选区是否全为对应样式；无选区时反映 pending 锁定态。
/// 这样用户一眼能看出「接下来输入会不会带这个样式」。
fn style_button_active(
    rich: &rich_edit::RichText,
    kind: rich_edit::StyleKind,
    a: usize,
    b: usize,
    pending: &rich_edit::PendingStyle,
) -> bool {
    if a != b {
        (a..b).all(|i| rich.styles.get(i).map(|s| s.has(kind)).unwrap_or(false))
    } else {
        pending.is_on(kind)
    }
}

/// 插入点处的当前样式（取左侧字符，与 sync_styles 的继承源一致）。
/// 无选区点按钮时用它计算「取反后锁定」的初值，保证第一次点击方向正确。
fn style_at_cursor(
    rich: &rich_edit::RichText,
    kind: rich_edit::StyleKind,
    pos: usize,
) -> bool {
    rich.styles
        .get(pos.saturating_sub(1))
        .or_else(|| rich.styles.get(pos))
        .map(|s| s.has(kind))
        .unwrap_or(false)
}

/// 生成 Markdown 表格源码：空表头行 + 分隔行 + (rows-1) 空数据行，均为 cols 列。
/// 与 Windows 11 记事本「插入表格」生成的语法一致。
pub fn markdown_table_source(cols: usize, rows: usize) -> String {
    let empty_row = format!("|{}|\n", vec!["  "; cols].join(" | "));
    let sep_row = format!("|{}|\n", vec!["---"; cols].join(" | "));
    format!("{empty_row}{sep_row}{}", empty_row.repeat(rows.saturating_sub(1)))
}

/// 在选区处插入 Markdown 表格：前后按需补换行，保证表格独占整行；
/// 同步样式后编码写回正文，并把光标移到表格末尾便于直接填内容。
fn insert_markdown_table(
    note: &mut Note,
    actions: &mut Vec<NoteAction>,
    sel_a: usize,
    sel_b: usize,
    cols: usize,
    rows: usize,
    edit_id: egui::Id,
    format_key: egui::Id,
    ctx: &egui::Context,
) {
    if let Some(rich) = note.edit_rich.as_mut() {
        let chars: Vec<char> = rich.plain.chars().collect();
        let a = sel_a.min(chars.len());
        let b = sel_b.min(chars.len()).max(a);
        let lead = if a > 0 && chars[a - 1] != '\n' { "\n" } else { "" };
        let table_src = markdown_table_source(cols, rows);
        let tail = if b < chars.len() { "\n" } else { "" };
        let mut new_plain: String = chars[..a].iter().collect();
        new_plain.push_str(lead);
        new_plain.push_str(&table_src);
        new_plain.push_str(tail);
        new_plain.extend(chars[b..].iter());
        let cursor = a + lead.chars().count() + table_src.chars().count() + tail.chars().count();
        let old_plain = std::mem::replace(&mut rich.plain, new_plain);
        let pending = note.edit_pending;
        sync_styles(&old_plain, rich, &pending);
        let encoded = rich_edit::encode(rich);
        *note.text_mut() = encoded;
        actions.push(NoteAction::TextChanged(note.id.clone()));
        restore_selection(ctx, edit_id, format_key, (cursor, cursor));
    }
}

/// 记事本风格 5×5 网格选择器：悬停高亮前 r+1 行 × c+1 列，点击插入对应表格。
/// 返回是否选中了某个格子（调用方据此关闭菜单）。
fn table_picker_contents(
    ui: &mut Ui,
    note: &mut Note,
    actions: &mut Vec<NoteAction>,
    sel_a: usize,
    sel_b: usize,
    edit_id: egui::Id,
    format_key: egui::Id,
) -> bool {
    ui.label(RichText::new(crate::i18n::t("插入表")).small().strong());
    let hover_pos = ui.input(|i| i.pointer.hover_pos());
    let mut cells: Vec<(usize, usize, egui::Rect, Response)> = Vec::new();
    egui::Grid::new("slipin_table_picker_grid")
        .spacing(egui::vec2(2.0, 2.0))
        .show(ui, |ui| {
            for r in 0..5 {
                for c in 0..5 {
                    let (rect, resp) = ui.allocate_exact_size(
                        egui::vec2(18.0, 18.0),
                        egui::Sense::click(),
                    );
                    cells.push((r, c, rect, resp));
                }
                ui.end_row();
            }
        });
    let hover = hover_pos.and_then(|p| {
        cells.iter().find(|(_, _, rect, _)| rect.contains(p)).map(|&(r, c, ..)| (r, c))
    });
    let ink = ui.visuals().text_color();
    for &(r, c, rect, _) in &cells {
        let active = hover.map_or(false, |(hr, hc)| r <= hr && c <= hc);
        let fill = if active {
            Color32::from_rgb(96, 165, 250)
        } else {
            Color32::from_gray(245)
        };
        let stroke = if active {
            Color32::from_rgb(37, 99, 235)
        } else {
            ink.gamma_multiply(0.35)
        };
        ui.painter().rect(
            rect.shrink(0.5),
            3.0,
            fill,
            egui::Stroke::new(1.0, stroke),
            egui::StrokeKind::Inside,
        );
    }
    let picked = cells.iter().find(|(_, _, _, resp)| resp.clicked()).map(|&(r, c, ..)| (r, c));
    ui.label(RichText::new(match hover {
        Some((r, c)) => crate::i18n::fmt("{} 列 × {} 行", &[&(c + 1), &(r + 1)]),
        None => crate::i18n::t("选择行列").to_owned(),
    }).small());
    if let Some((r, c)) = picked {
        let ctx = ui.ctx().clone();
        insert_markdown_table(note, actions, sel_a, sel_b, c + 1, r + 1, edit_id, format_key, &ctx);
        return true;
    }
    false
}

/// 工具条按钮/下拉菜单项的悬停或显示文案：名称 + 有效快捷键（无绑定则只有名称）。
/// 键位直接取自 ACTION_DEFS 默认绑定，避免文案里的快捷键与实际生效的绑定脱节。
fn bar_tip(name: &'static str, action_id: Option<&str>) -> String {
    let label = crate::i18n::t(name);
    match action_id.and_then(crate::store::default_binding) {
        Some(b) => crate::i18n::fmt("{} ({})", &[&label, &crate::ui::hotkeys::binding_label(&b)]),
        None => label.to_owned(),
    }
}

/// 底部通栏格式栏：只画按钮，画布底色与四角倒角由 note_view 统一绘制（这样
/// 左右下角能与便签折线精确对齐）。`bar_rect` 是已定位好的整条工具栏矩形。
/// H1/H2/B/I/+ 原型里本就是文字，保持；色/✓/≡/铃 换成矢量图标。
pub fn format_bar(
    ui: &mut Ui,
    note: &mut Note,
    actions: &mut Vec<NoteAction>,
    bar_rect: Rect,
    selection_snapshot: Option<CCursorRange>,
) {
    let id = note.id.clone();
    let bar_ink = note.color.ink();
    let bar_chip = note.color.chip();
    let edit_id = egui::Id::unique(("slipin_editor", id.as_str()));
    let format_key = format_selection_id(id.as_str());

    ui.scope_builder(UiBuilder::new().max_rect(bar_rect), |ui| {
        // 按钮整体放大一号后，压缩水平间距，避免默认 413px 宽的便签里按钮被挤出栏外。
        ui.spacing_mut().item_spacing.x = 2.0;
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(6, 3)).show(ui, |ui| {
            ui.horizontal(|ui| {
                // 选区区间（对应 plain 字符索引）。按钮点击帧 TextEdit 已失焦、
                // 选区被 egui 折叠，所以用渲染前抓的快照；没有快照时退化为当前光标。
                let (sel_a, sel_b) = range_from_snapshot(selection_snapshot.clone(), ui.ctx(), edit_id, format_key);

                // H1：按钮本身即下拉，点开选「标题 / 副标题 / 正文」。
                // 不再单独放 v 箭头按钮，省出的宽度留给按钮文字。
                let cur_level = note.edit_rich.as_ref().and_then(|r| r.styles.get(sel_a)).map(|s| s.heading).unwrap_or(0);
                let h_label = match cur_level { 1 => crate::i18n::t("标题"), 2 => crate::i18n::t("副标题"), _ => "H1" };
                let h_btn = egui::Button::new(RichText::new(h_label).size(15.0).color(bar_ink))
                    .min_size(egui::vec2(44.0, 26.0))
                    .fill(bar_chip)
                    .corner_radius(5.0);
                let (h_resp, _) = egui::containers::menu::MenuButton::from_button(h_btn)
                    .ui(ui, |ui| {
                        // 一/二级标题的默认 Ctrl+Alt+1/2 被系统全局场景热键优先消费，
                        // 并非有效快捷键，故括号里只显示真正生效的「清除标题」组合。
                        for (level, label) in [
                            (1u8, bar_tip("标题", None)),
                            (2u8, bar_tip("副标题", None)),
                            (0u8, bar_tip("正文", Some("heading0"))),
                        ] {
                            if ui.selectable_label(cur_level == level, label).clicked() {
                                if let Some(rich) = note.edit_rich.as_mut() {
                                    rich_edit::set_heading(rich, sel_a, sel_b, level);
                                    let encoded = rich_edit::encode(rich);
                                    *note.text_mut() = encoded;
                                    ui.close();
                                }
                                actions.push(NoteAction::TextChanged(id.clone()));
                            }
                        }
                    });
                let _ = h_resp.on_hover_text(bar_tip("样式", None));

                // 列表：紧随 H1，做成同类下拉菜单。「项目符号 / 编号」对齐 Windows 11
                // 记事本（- / 1.），「任务列表」用标准 - [ ] / - [x]，展示态据此画 ⭕ / ✔。
                bar_icon_menu_button(ui, Icon::List, bar_chip, bar_ink, &bar_tip("列表样式", None), |ui| {
                    let cur = note.edit_rich.as_ref()
                        .and_then(|r| rich_edit::list_marker_at(&r.plain, sel_a));
                    for (marker, label) in [
                        ("1. ", bar_tip("1.  编号列表", None)),
                        ("- ", bar_tip("•  项目符号列表", Some("bullet"))),
                        ("- [ ] ", bar_tip("○ 任务列表", Some("task_list"))),
                    ] {
                        let active = cur.as_deref() == Some(marker);
                        if ui.selectable_label(active, label).clicked() {
                            let restored = if let Some(rich) = note.edit_rich.as_mut() {
                                let kept = rich_edit::set_list_marker(rich, sel_a, sel_b, marker);
                                let encoded = rich_edit::encode(rich);
                                *note.text_mut() = encoded;
                                kept
                            } else {
                                None
                            };
                            actions.push(NoteAction::TextChanged(id.clone()));
                            if let Some(range) = restored {
                                restore_selection(ui.ctx(), edit_id, format_key, range);
                            }
                            ui.close();
                        }
                    }
                });

                let pending = note.edit_pending;
                let b_active = note.edit_rich.as_ref()
                    .map(|r| style_button_active(r, rich_edit::StyleKind::Bold, sel_a, sel_b, &pending))
                    .unwrap_or(false);
                if fmt_button(
                    ui, RichText::new("B").strong(), bar_chip, bar_ink,
                    &bar_tip("加粗", Some("bold")),
                    b_active,
                ).clicked() {
                    if sel_a != sel_b {
                        // 有选区：立即切换选中文字，并清掉该样式的 pending 锁定，
                        // 避免选区操作后残留的待输入状态与按钮高亮不一致。
                        if let Some(rich) = note.edit_rich.as_mut() {
                            rich_edit::toggle_style(rich, sel_a, sel_b, rich_edit::StyleKind::Bold);
                            let encoded = rich_edit::encode(rich);
                            *note.text_mut() = encoded;
                        }
                        note.edit_pending.bold = None;
                        actions.push(NoteAction::TextChanged(id.clone()));
                    } else {
                        let cur = note.edit_rich.as_ref()
                            .map(|r| style_at_cursor(r, rich_edit::StyleKind::Bold, sel_a))
                            .unwrap_or(false);
                        note.edit_pending.toggle(rich_edit::StyleKind::Bold, cur);
                    }
                }

                let i_active = note.edit_rich.as_ref()
                    .map(|r| style_button_active(r, rich_edit::StyleKind::Italic, sel_a, sel_b, &pending))
                    .unwrap_or(false);
                if fmt_button(
                    ui, RichText::new("I").italics(), bar_chip, bar_ink,
                    &bar_tip("斜体", Some("italic")),
                    i_active,
                ).clicked() {
                    if sel_a != sel_b {
                        if let Some(rich) = note.edit_rich.as_mut() {
                            rich_edit::toggle_style(rich, sel_a, sel_b, rich_edit::StyleKind::Italic);
                            let encoded = rich_edit::encode(rich);
                            *note.text_mut() = encoded;
                        }
                        note.edit_pending.italic = None;
                        actions.push(NoteAction::TextChanged(id.clone()));
                    } else {
                        let cur = note.edit_rich.as_ref()
                            .map(|r| style_at_cursor(r, rich_edit::StyleKind::Italic, sel_a))
                            .unwrap_or(false);
                        note.edit_pending.toggle(rich_edit::StyleKind::Italic, cur);
                    }
                }

                // 删除线：前两按钮同构的区间切换 / 待输入切换。
                // 有选区时额外联动任务列表完成态（加删除线=勾选 ✔，取消=退回 ⭕）。
                let s_active = note.edit_rich.as_ref()
                    .map(|r| style_button_active(r, rich_edit::StyleKind::Strike, sel_a, sel_b, &pending))
                    .unwrap_or(false);
                if bar_icon_button_compact(
                    ui, Icon::Strike, bar_chip, bar_ink,
                    &bar_tip("删除线", Some("strike")),
                    s_active,
                ).clicked() {
                    if sel_a != sel_b {
                        if let Some(rich) = note.edit_rich.as_mut() {
                            let turning_on = !(sel_a..sel_b).all(|i| {
                                rich.styles.get(i).map(|s| s.strike).unwrap_or(false)
                            });
                            let old_plain = rich.plain.clone();
                            rich_edit::toggle_style(rich, sel_a, sel_b, rich_edit::StyleKind::Strike);
                            rich_edit::toggle_task_done(rich, sel_a, sel_b, turning_on);
                            let p = note.edit_pending;
                            sync_styles(&old_plain, rich, &p);
                            let encoded = rich_edit::encode(rich);
                            *note.text_mut() = encoded;
                        }
                        note.edit_pending.strike = None;
                        actions.push(NoteAction::TextChanged(id.clone()));
                    } else {
                        let cur = note.edit_rich.as_ref()
                            .map(|r| style_at_cursor(r, rich_edit::StyleKind::Strike, sel_a))
                            .unwrap_or(false);
                        note.edit_pending.toggle(rich_edit::StyleKind::Strike, cur);
                    }
                }
                // 链接：普通按钮打开独立 Window 弹窗。不用 MenuButton——其 popup
                // 里放 TextEdit 时，点击输入框导致焦点转移会立刻关闭菜单（egui 的
                // close-on-click-outside 行为），表现为「一点输入框就消失」。
                if bar_icon_button(ui, Icon::Link, bar_chip, bar_ink, &bar_tip("链接", Some("link"))).clicked() {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(
                            link_dialog_id(&id),
                            LinkDialogState {
                                open: true,
                                owner: id.clone(),
                                url: String::new(),
                                // 冻结此刻的选区：打字期间选区会失效，必须用打开时的区间。
                                range: (sel_a, sel_b),
                            },
                        );
                    });
                }
                // 字体 / 字号已整合进齿轮 →「便签设置」面板；底部不再常驻 Aa 按钮。
                // 复选框按钮已移除，功能并入「列表 ▾ → 任务列表」；删除线即勾选。
                // 插入表格：记事本风格 5×5 网格选择器，插入 Markdown 表格语法。
                bar_icon_menu_button(ui, Icon::Table, bar_chip, bar_ink, &bar_tip("表", None), |ui| {
                    if table_picker_contents(ui, note, actions, sel_a, sel_b, edit_id, format_key) {
                        ui.close();
                    }
                });
                // 清除格式：去掉选中文字的粗/斜/删除线/标题/链接，恢复纯正文。
                if bar_icon_button(ui, Icon::ClearFormat, bar_chip, bar_ink, crate::i18n::t("清除格式设置")).clicked() {
                    if let Some(rich) = note.edit_rich.as_mut() {
                        rich_edit::clear_format(rich, sel_a, sel_b);
                        let encoded = rich_edit::encode(rich);
                        *note.text_mut() = encoded;
                    }
                    actions.push(NoteAction::TextChanged(id.clone()));
                }
                // 铃铛（提醒）与 + 号整体贴到工具栏最右侧：用 right_to_left 子布局
                // 吃掉前面按钮用剩的水平空间。right_to_left 里先添加的排最右，
                // 所以先放 + 号（最右）、再放铃铛（其左），视觉顺序仍是「铃铛、+」。
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // + 号：与托盘/右键菜单的「新建便签」一致，弹一张全新便签。
                    if fmt_button(ui, RichText::new("+"), bar_chip, bar_ink, crate::i18n::t("新建便签"), false).clicked() {
                        actions.push(NoteAction::New);
                    }
                    let line = cursor_line(note, sel_a);
                    // 铃铛打开独立的「提醒清单」窗口：集中列出全部待触发提醒，
                    // 并在窗口底部保留给当前行快捷设提醒的入口，避免小窗口裁掉弹层。
                    if bar_icon_button(ui, Icon::Bell, bar_chip, bar_ink, crate::i18n::t("提醒清单")).clicked() {
                        actions.push(NoteAction::OpenReminderList(id.clone(), line));
                    }
                });
            });
        });
    });

    // 链接输入弹窗：用 egui::Window（独立层，不受 bar_rect 裁剪，也不会因
    // TextEdit 抢焦点而关闭）。状态存 ctx data 跨帧保留输入内容。
    let ctx = ui.ctx();
    let did = link_dialog_id(&id);
    let state = ctx.data(|d| d.get_temp::<LinkDialogState>(did));
    if let Some(mut state) = state {
        if state.open && state.owner == id {
            let mut open = true;
            let mut apply: Option<String> = None;
            let mut cancelled = false;
            let vctx = ctx.clone();
            egui::Window::new(crate::i18n::t("插入链接"))
                .id(egui::Id::unique(("slipin_link_win", id.as_str())))
                .collapsible(false)
                .resizable(false)
                .default_size([330.0, 130.0])
                .frame(crate::ui::dialog_window_frame(&vctx))
                .title_frame(crate::ui::dialog_title_frame(&vctx))
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .open(&mut open)
                .show(ctx, |ui| {
                    match link_picker_contents(ui, &mut state.url, id.as_str()) {
                        LinkIntent::Apply(url) => apply = Some(url),
                        LinkIntent::Cancel => cancelled = true,
                        LinkIntent::Pending => {}
                    }
                });

            let applied = apply.is_some();
            if let Some(url) = apply {
                // 用打开弹窗那一刻冻结的选区，而不是本帧实时选区——打字期间
                // TextEdit 失焦、选区折叠成空，实时值只剩光标单点，链接会写不进去。
                let (a, b) = state.range;
                if let Some(rich) = note.edit_rich.as_mut() {
                    rich_edit::set_link(rich, a, b, &url);
                    let encoded = rich_edit::encode(rich);
                    *note.text_mut() = encoded;
                }
                actions.push(NoteAction::TextChanged(id.clone()));
            }

            if !open || applied || cancelled {
                ctx.data_mut(|d| d.remove_temp::<LinkDialogState>(did));
            } else {
                ctx.data_mut(|d| d.insert_temp(did, state));
            }
        }
    }
}

/// 字体 / 字号选择器的公共渲染：快捷键对话框（Ctrl+Shift+F）使用；
/// 便签设置面板内还提供字号与字体下拉，变化时都 push StyleChanged。
pub fn font_picker_contents(ui: &mut Ui, id: &str, note: &mut Note, actions: &mut Vec<NoteAction>) {
    let before_family = note.style.font_family.clone();
    let before_size = note.style.font_size;

    ui.label(RichText::new(crate::i18n::t("字体")).small().strong());
    egui::Grid::new(egui::Id::unique(("note_font_grid", id)))
        .num_columns(2)
        .spacing([8.0, 2.0])
        .show(ui, |ui| {
            let mut choices: Vec<(&str, &str)> = vec![("", crate::i18n::t("系统默认"))];
            choices.extend(fonts::available());
            for (i, (key, label)) in choices.iter().enumerate() {
                if ui.selectable_label(note.style.font_family == *key, *label).clicked() {
                    note.style.font_family = (*key).to_owned();
                }
                if i % 2 == 1 { ui.end_row(); }
            }
            if choices.len() % 2 == 1 { ui.end_row(); }
        });
    ui.separator();
    ui.label(RichText::new(crate::i18n::t("字号")).small().strong());
    // ComboBox 嵌在 MenuButton 菜单里会开第二层 popup，与 close-on-click-outside
    // 冲突，选项点不中。与字体一样直接铺 selectable_label（同一层交互）。
    egui::Grid::new(egui::Id::unique(("note_size_grid", id)))
        .num_columns(2)
        .spacing([8.0, 2.0])
        .show(ui, |ui| {
            let sizes = [8.0f32, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 32.0, 40.0];
            for (i, px) in sizes.iter().enumerate() {
                if ui.selectable_label(
                    (note.style.font_size - *px).abs() < 0.5,
                    format!("{} px", *px as i32),
                ).clicked() {
                    note.style.font_size = *px;
                }
                if i % 2 == 1 { ui.end_row(); }
            }
            if sizes.len() % 2 == 1 { ui.end_row(); }
        });

    if note.style.font_family != before_family
        || (note.style.font_size - before_size).abs() > f32::EPSILON
    {
        actions.push(NoteAction::StyleChanged(id.to_owned()));
    }
}

/// 提醒菜单的选择结果：直接设定 / 打开自定义日期时间选择器 / 未选择。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ReminderPick {
    None,
    Chosen,
    Custom,
}

/// 行内提醒的快捷写入菜单：底栏铃铛与快捷键对话框（Ctrl+Shift+Y）共用。
/// 所有选项都作用于光标所在行，写入或替换该行的 `@时间`；点已有提醒行可清除。
pub fn reminder_picker_contents(
    ui: &mut Ui,
    note: &Note,
    line: usize,
    actions: &mut Vec<NoteAction>,
) -> ReminderPick {
    let id = note.id.clone();
    let now = now_sec();
    let mut picked = ReminderPick::None;
    if ui.button(crate::i18n::t("提醒清单…")).clicked() {
        actions.push(NoteAction::OpenReminderList(id.clone(), line));
        picked = ReminderPick::Chosen;
    }
    ui.separator();
    if let Some(m) = crate::reminder::line_reminder(note.text(), line, now) {
        let label = crate::i18n::fmt(
            "本行提醒：{}",
            &[&crate::reminder::format_remaining(m.due)],
        );
        if ui.button(label).on_hover_text(crate::i18n::t("点击清除")).clicked() {
            actions.push(NoteAction::SetLineReminder(id.clone(), line, None, false, None));
            picked = ReminderPick::Chosen;
        }
        ui.separator();
    }
    for (secs, key) in [(300u64, "5 分钟后"), (1800, "30 分钟后"), (3600, "1 小时后")] {
        if ui.button(crate::i18n::t(key)).clicked() {
            actions.push(NoteAction::SetLineReminder(id.clone(), line, Some(now + secs), false, None));
            picked = ReminderPick::Chosen;
        }
    }
    if ui.button(crate::i18n::t("自定义…")).clicked() {
        actions.push(NoteAction::OpenCustomReminder(id, line));
        picked = ReminderPick::Custom;
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minute_char_range_selects_stamp_minutes_not_later_colon() {
        let plain = "第一行\n交报表 @19:45 说明:12\n";
        let (a, b) = minute_char_range(plain, 1).unwrap();
        let chars: Vec<char> = plain.chars().collect();
        assert_eq!(chars[a..b].iter().collect::<String>(), "45");
        assert!(minute_char_range("无提醒 说明:12", 0).is_none());
    }
}

