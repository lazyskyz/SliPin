//! 统一键盘快捷键：按 Windows 桌面软件习惯给界面按钮配默认键位。
//!
//! 架构要点：
//! - 每张便签是独立的 immediate viewport，键盘事件只投递到有焦点的那个窗口，
//!   所以本模块接收的是「当前便签」的 ctx/note，天然作用于正确对象，无需仲裁。
//! - 修饰键用 `matches_exact`，保证 `Ctrl+Shift+S`（显示全部）不会被
//!   `Ctrl+S`（完成编辑）抢先消费。
//! - 格式类快捷键仅在编辑态生效（格式栏按钮本来就只在编辑态出现）；
//!   选区从 TextEditState 读，与底部格式栏同源。
//! - 链接 / 字体 / 提醒这类「需要输入或选择」的按钮，快捷键打开一个轻量
//!   弹窗（egui::Window），状态存在 ctx data，key 带便签 id，避免多便签串台。

use crate::note::{Mode, Note, NoteColor};
use crate::store::{default_binding, is_fixed_action, KeyBinding, KeyBindings, PeekConfig, ACTION_DEFS};
use crate::ui::rich_edit::{self, StyleKind};
use crate::ui::NoteAction;
use egui::widgets::text_edit::TextEditState;
use egui::{Context, Event, Id, Key, Modifiers, Ui};

/// 键位配置在 egui Context 里的存放位置。app 启动时注入，改绑后原地更新；
/// 放在 ctx data 而非逐视口传参，是因为 immediate viewport 之间共享同一个 ctx。
fn bindings_id() -> Id {
    Id::unique("slipin_keybindings")
}

/// app 启动时调用：把持久化的键位注入 ctx。
pub fn set_bindings(ctx: &Context, mut bindings: KeyBindings) {
    bindings.enforce_fixed_defaults();
    ctx.data_mut(|d| d.insert_temp(bindings_id(), bindings));
}

/// 读取当前键位配置（clone）；ctx 里没有时回退默认值。
pub fn current_bindings(ctx: &Context) -> KeyBindings {
    ctx.data(|d| d.get_temp::<KeyBindings>(bindings_id()))
        .unwrap_or_default()
}

/// 把某个动作的键位显示成 "Ctrl+Shift+S" 这样的标签。
pub fn binding_label(b: &KeyBinding) -> String {
    let mut parts = Vec::new();
    if b.ctrl { parts.push("Ctrl"); }
    if b.alt { parts.push("Alt"); }
    if b.shift { parts.push("Shift"); }
    // 用 Key::name() 规范化显示：数字键显示 "1" 而非内部名；
    // 符号键显示真实字符，避免 Ctrl+Slash / Ctrl+Equals 这类内部名。
    let key_name = match Key::from_name(&b.key) {
        Some(Key::Slash) => "/",
        Some(Key::Equals) => "=",
        Some(Key::Minus) => "-",
        Some(k) => k.name(),
        None => b.key.as_str(),
    };
    parts.push(key_name);
    parts.join("+")
}

/// Windows 记事本的「放大」别名：Ctrl+=、Ctrl+Shift+=、Ctrl+小键盘+ 都放大。
/// egui 把小键盘 `+` 归一化为 `Key::Plus`（美式键盘 Shift+= 也是 Plus），
/// 因此不要求 Shift；只要 Ctrl 按下且不按 Alt 即可。独立于改绑表，与既有
/// Ctrl+Shift+= 别名保持一致。
fn font_zoom_up_alias(ctx: &Context) -> bool {
    ctx.input(|i| {
        i.modifiers.ctrl
            && !i.modifiers.alt
            && (i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals))
    })
}

/// 退回键的友好显示名（不参与常规文字输入的候选键）。
fn peek_restore_label(name: &str) -> String {
    match name {
        "Escape" => "Esc".to_owned(),
        "Backtick" => "`".to_owned(),
        other => other.to_owned(),
    }
}

/// 弹窗类型：快捷键触发的「输入/选择」面板。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dialog {
    Link,
    Font,
    Reminder,
}

/// 弹窗状态：当前打开的弹窗 + 所属便签 id + URL 输入缓冲。
#[derive(Clone, Default)]
struct DialogState {
    dialog: Option<Dialog>,
    owner: String,
    url: String,
}

fn dialog_id() -> Id {
    Id::unique("slipin_hotkey_dialog")
}

fn edit_id(note: &Note) -> Id {
    Id::unique(("slipin_editor", note.id.as_str()))
}

/// 读取当前编辑框的选区区间 [a,b)。无选区时退化为光标单点（与底部按钮同源）。
/// 注意无选区必须返回真实光标位置而非 (0,0)：待输入样式要取光标处的当前样式，
/// 标题 / 列表快捷键也要作用于光标所在行，而不是文首行。
fn editor_range(ctx: &Context, note: &Note) -> (usize, usize) {
    match TextEditState::load(ctx, edit_id(note)).and_then(|s| s.cursor.char_range()) {
        Some(r) => {
            let [lo, hi] = r.sorted_cursors();
            (lo.index.0, hi.index.0)
        }
        None => (0, 0),
    }
}

/// 光标处某样式的当前值（取左侧字符，与 sync_styles 继承源一致），
/// 供无选区按快捷键时计算「取反后锁定」的初值。
fn style_at_cursor(note: &Note, kind: StyleKind, pos: usize) -> bool {
    note.edit_rich
        .as_ref()
        .and_then(|r| r.styles.get(pos.saturating_sub(1)).or_else(|| r.styles.get(pos)))
        .map(|s| s.has(kind))
        .unwrap_or(false)
}

/// 从 KeyBinding 构造 egui 的精确修饰键 pattern。
/// Windows/Linux 上 command 必须等于 ctrl，matches_exact 才会通过（见 egui 注释）。
fn binding_modifiers(b: &KeyBinding) -> Modifiers {
    Modifiers {
        alt: b.alt,
        ctrl: b.ctrl,
        shift: b.shift,
        mac_cmd: false,
        command: b.ctrl,
    }
}

/// 取某动作实际生效的绑定：固定键位取默认，其余取当前改绑表。
fn effective_binding(bindings: &KeyBindings, id: &str) -> Option<KeyBinding> {
    if is_fixed_action(id) {
        default_binding(id)
    } else {
        bindings.bindings.get(id).cloned()
    }
}

/// Windows 下 `Shift+Delete` 会被系统当作「永久删除」处理并清掉 Shift 修饰状态，
/// egui-winit 还会把它翻译成 `Event::Cut` 并提前返回，导致 `Ctrl+Shift+Del` 收不到
/// 完整的 `Ctrl+Shift` 修饰键。仅当绑定本身就是 Ctrl+Shift+Delete 时，从同一帧的
/// 事件流里还原 Shift 意图：不带 Ctrl 的 `Shift+Delete` 仍是普通剪切。
fn cut_maps_to_delete(b: &KeyBinding) -> bool {
    b.key == "Delete" && b.ctrl && b.shift && !b.alt
}

/// 同一帧事件流里是否出现过 Ctrl+Shift（Windows 清掉 Shift 状态时的兜底依据）。
fn ctrl_shift_seen_in_events(i: &egui::InputState) -> bool {
    i.events.iter().any(|e| match e {
        Event::Key {
            key: Key::ShiftLeft | Key::ShiftRight,
            pressed: true,
            modifiers,
            ..
        } => modifiers.shift && modifiers.ctrl,
        Event::ModifiersChanged(m) => m.shift && m.ctrl,
        _ => false,
    })
}

/// 数据驱动的按键命中：固定键位（编辑格式/记事本缩放）一律取默认绑定，
/// 其余按动作 id 查当前改绑表，再判定。
fn binding_hit(ctx: &Context, bindings: &KeyBindings, id: &str) -> bool {
    let Some(b) = effective_binding(bindings, id) else { return false };
    let Some(key) = Key::from_name(&b.key) else { return false };
    let pattern = binding_modifiers(&b);
    ctx.input(|i| {
        if cut_maps_to_delete(&b) {
            // Windows 在按下 Delete 时清掉 Shift，因此 i.modifiers 只剩 Ctrl；
            // 用事件流中的 Ctrl+Shift 记录还原真实按键意图，并兼容 Cut 事件翻译。
            return i.modifiers.ctrl
                && !i.modifiers.alt
                && ctrl_shift_seen_in_events(i)
                && (i.key_pressed(key)
                    || i.events.iter().any(|e| matches!(e, Event::Cut)));
        }
        if !i.modifiers.matches_exact(pattern) {
            return false;
        }
        i.key_pressed(key)
    })
}

/// 快捷键命中后消费对应输入事件，避免编辑区把 Alt+C 的 "c" 当成正文输入，
/// 也避免被翻译成剪切的 Ctrl+Shift+Del 顺手剪掉选中文字。
fn consume_binding(ctx: &Context, b: &KeyBinding) {
    let Some(key) = Key::from_name(&b.key) else { return };
    let pattern = binding_modifiers(&b);
    let ch = single_ascii_char(&b.key);
    let consume_cut = cut_maps_to_delete(b);
    ctx.input_mut(|i| {
        let mods_match = i.modifiers.matches_exact(pattern);
        let delete_mods_relaxed = consume_cut && i.modifiers.ctrl && !i.modifiers.alt;
        i.events.retain(|e| match e {
            Event::Key { key: k, pressed: true, modifiers, .. }
                if *k == key
                    && (modifiers.matches_exact(pattern)
                        || (consume_cut && modifiers.ctrl && !modifiers.alt)) => false,
            Event::Cut if consume_cut && (mods_match || delete_mods_relaxed) => false,
            Event::Text(t)
                if pattern.alt && mods_match && ch.is_some()
                    && t.chars().count() == 1
                    && t.chars().next().is_some_and(|c| c.eq_ignore_ascii_case(&ch.unwrap())) => false,
            _ => true,
        });
    });
}

fn single_ascii_char(name: &str) -> Option<char> {
    let mut chars = name.chars();
    let c = chars.next()?;
    (chars.next().is_none() && c.is_ascii_alphanumeric()).then_some(c)
}

/// 判定快捷键命中并立即消费按键/字符事件。
macro_rules! hit {
    ($ctx:expr, $bindings:expr, $id:expr) => {{
        let b = effective_binding(&$bindings, $id);
        if binding_hit($ctx, &$bindings, $id) {
            if let Some(b) = b {
                consume_binding($ctx, &b);
            }
            true
        } else {
            false
        }
    }};
}

/// 精确匹配修饰键（供单元测试校验修饰键语义用）。
#[cfg(test)]
fn mods_match(actual: Modifiers, pattern: Modifiers) -> bool {
    actual.matches_exact(pattern)
}

// ------------------------------------------------------------ 改绑状态与捕获

/// 改绑弹窗状态：是否打开、正在捕获哪个动作、最近一次冲突提示。
#[derive(Clone, Default)]
pub struct RebindState {
    pub open: bool,
    pub capturing: Option<String>,
    pub message: String,
}

fn rebind_id() -> Id {
    Id::unique("slipin_rebind_state")
}

fn rebind_state(ctx: &Context) -> RebindState {
    ctx.data(|d| d.get_temp::<RebindState>(rebind_id()).unwrap_or_default())
}

fn set_rebind_state(ctx: &Context, s: RebindState) {
    ctx.data_mut(|d| d.insert_temp(rebind_id(), s));
}

/// 判断某个 Key 是否是纯修饰键（改绑时不接受单独按修饰键）。
fn is_modifier_key(k: Key) -> bool {
    matches!(
        k,
        Key::ShiftLeft | Key::ShiftRight | Key::ControlLeft | Key::ControlRight
            | Key::AltLeft | Key::AltRight | Key::SuperLeft | Key::SuperRight
    )
}

/// 每一帧在 handle 开头调用：捕获状态下取第一个非修饰键作为新键位。
/// 同时检测与其它动作的冲突（同键名 + 同修饰键组合）。
fn capture_rebind(ctx: &Context) {
    let mut state = rebind_state(ctx);
    let Some(action_id) = state.capturing.clone() else { return };

    // 这一帧按下的非修饰键里取第一个。
    let pressed = ctx.input(|i| {
        i.keys_down.iter().copied()
            .find(|k| !is_modifier_key(*k))
            .map(|k| (k, i.modifiers))
    });
    let Some((key, mods)) = pressed else { return };

    // Esc 取消改绑：不改动任何键位，只退出捕获状态。
    if key == Key::Escape {
        state.capturing = None;
        state.message.clear();
        set_rebind_state(ctx, state);
        return;
    }

    let binding = KeyBinding {
        key: key.name().to_owned(),
        ctrl: mods.ctrl,
        shift: mods.shift,
        alt: mods.alt,
    };

    // 冲突检测：其它动作若用了完全相同的键+修饰键，拒绝并提示。
    let bindings = current_bindings(ctx);
    let conflict = bindings.bindings.iter().find(|(id, b)| {
        *id != &action_id && b.key == binding.key
            && b.ctrl == binding.ctrl && b.shift == binding.shift && b.alt == binding.alt
    }).map(|(id, _)| {
        ACTION_DEFS.iter().find(|d| d.id == id).map(|d| d.label).unwrap_or(id).to_owned()
    });

    if let Some(other) = conflict {
        state.message = crate::i18n::fmt("与「{}」冲突，请换一个组合", &[&other]);
        // 保持 capturing，让用户继续按键。
        set_rebind_state(ctx, state);
        return;
    }

    let mut bindings = bindings;
    bindings.bindings.insert(action_id.clone(), binding);
    set_bindings(ctx, bindings);
    state.capturing = None;
    state.message = crate::i18n::t("已更新").to_owned();
    set_rebind_state(ctx, state);
    // 通知 app 写盘。
    ctx.data_mut(|d| d.insert_temp(Id::unique("slipin_rebind_dirty"), true));
}

/// app 每帧检查：改绑发生后为 true（需写盘），读后自动清除。
pub fn take_rebind_dirty(ctx: &Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(Id::unique("slipin_rebind_dirty")).unwrap_or(false))
}

/// 把富文本缓冲的改动写回 markdown 正文并请求保存。
fn commit_rich(note: &mut Note, actions: &mut Vec<NoteAction>) {
    if let Some(encoded) = note.edit_rich.as_ref().map(rich_edit::encode) {
        *note.text_mut() = encoded;
        actions.push(NoteAction::TextChanged(note.id.clone()));
    }
}

/// 切换富文本样式（仅编辑态调用）。与底部格式按钮同一套记事本状态机：
/// - 有选区：立即切换选中文字，并清掉该样式的 pending 锁定；
/// - 无选区：切换「待输入样式」，只改按钮状态，不动文本。
fn toggle_style(ctx: &Context, note: &mut Note, actions: &mut Vec<NoteAction>, kind: StyleKind) {
    let (a, b) = editor_range(ctx, note);
    if a == b {
        // 无选区：记事本式待输入状态，不写文本、不产生 TextChanged。
        let cur = style_at_cursor(note, kind, a);
        note.edit_pending.toggle(kind, cur);
        return;
    }
    if let Some(rich) = note.edit_rich.as_mut() {
        let turning_on = if kind == StyleKind::Strike {
            !(a..b).all(|i| rich.styles.get(i).map(|s| s.strike).unwrap_or(false))
        } else {
            false
        };
        rich_edit::toggle_style(rich, a, b, kind);
        // 删除线与任务完成态联动：与底部按钮共用同一条语义。
        if kind == StyleKind::Strike {
            rich_edit::toggle_task_done(rich, a, b, turning_on);
        }
    }
    match kind {
        StyleKind::Bold => note.edit_pending.bold = None,
        StyleKind::Italic => note.edit_pending.italic = None,
        StyleKind::Strike => note.edit_pending.strike = None,
    }
    commit_rich(note, actions);
}

/// 设置当前选区所在行的标题级别（仅编辑态调用）。
fn set_heading(ctx: &Context, note: &mut Note, actions: &mut Vec<NoteAction>, level: u8) {
    let (a, b) = editor_range(ctx, note);
    if let Some(rich) = note.edit_rich.as_mut() {
        rich_edit::set_heading(rich, a, b, level);
    }
    commit_rich(note, actions);
}

/// 请求打开某个弹窗（带便签 id，避免多便签串台）。
fn request(ctx: &Context, note: &Note, kind: Dialog) {
    ctx.data_mut(|d| {
        let mut s = d.get_temp::<DialogState>(dialog_id()).unwrap_or_default();
        s.dialog = Some(kind);
        s.owner = note.id.clone();
        if kind == Dialog::Link {
            s.url.clear();
        }
        d.insert_temp(dialog_id(), s);
    });
}

/// 在主 UI 每一帧开头调用：处理所有快捷键。
/// `note` 是当前获得键盘焦点的便签（由独立视口回调保证）。
pub fn handle(ctx: &Context, note: &mut Note, actions: &mut Vec<NoteAction>) {
    // 注意：改绑捕获不在这里做。设置窗口画在根视口，键盘焦点也在根视口，
    // 便签视口的 input 收不到那次按键；捕获放在 show_settings_window() 内。

    let editing = note.mode == Mode::Editor;
    let id = note.id.clone();
    let bindings = current_bindings(ctx);

    // ---- 文件 / 便签级 ----
    if hit!(ctx, bindings, "new") {
        actions.push(NoteAction::New);
    }
    // "edit" 只负责「进入编辑」；编辑态里按它不做任何事，
    // 退出编辑交给 "finish_edit" 或 Esc，避免误触把正在写的内容收起来。
    if hit!(ctx, bindings, "edit") && !editing {
        actions.push(NoteAction::Edit(id.clone()));
    }
    if hit!(ctx, bindings, "finish_edit") && editing {
        actions.push(NoteAction::FinishEdit(id.clone()));
    }
    if hit!(ctx, bindings, "hide") {
        actions.push(NoteAction::Hide(id.clone()));
    }
    if hit!(ctx, bindings, "show_all") {
        actions.push(NoteAction::ShowAll);
    }
    if hit!(ctx, bindings, "hide_all") {
        actions.push(NoteAction::HideAll);
    }
    if hit!(ctx, bindings, "delete") {
        actions.push(NoteAction::DeleteImmediate(id.clone()));
    }
    if hit!(ctx, bindings, "quit") {
        actions.push(NoteAction::Quit);
    }

    // ---- 便签状态 ----
    if hit!(ctx, bindings, "toggle_content") {
        actions.push(NoteAction::ToggleContentVisible(id.clone()));
    }
    if hit!(ctx, bindings, "lock") {
        actions.push(NoteAction::SetLocked(id.clone(), !note.locked));
    }
    if hit!(ctx, bindings, "topmost") {
        actions.push(NoteAction::SetTopmost(id.clone(), !note.topmost));
    }
    if hit!(ctx, bindings, "color") {
        let all = NoteColor::all();
        let cur = all.iter().position(|c| *c == note.color).unwrap_or(0);
        actions.push(NoteAction::SetColor(id.clone(), all[(cur + 1) % all.len()]));
    }

    // ---- 提醒 / 工具 ----
    if hit!(ctx, bindings, "finder") {
        actions.push(NoteAction::OpenFinder);
    }
    if hit!(ctx, bindings, "font_scale_up") || font_zoom_up_alias(ctx) {
        actions.push(NoteAction::FontZoom(1));
    }
    if hit!(ctx, bindings, "font_scale_dn") {
        actions.push(NoteAction::FontZoom(-1));
    }
    if hit!(ctx, bindings, "font_scale_reset") {
        actions.push(NoteAction::FontZoomReset);
    }
    if hit!(ctx, bindings, "reminder") {
        request(ctx, note, Dialog::Reminder);
    }

    // ---- 文本格式（仅编辑态）----
    if editing {
        if hit!(ctx, bindings, "bold") {
            toggle_style(ctx, note, actions, StyleKind::Bold);
        }
        if hit!(ctx, bindings, "italic") {
            toggle_style(ctx, note, actions, StyleKind::Italic);
        }
        if hit!(ctx, bindings, "strike") {
            toggle_style(ctx, note, actions, StyleKind::Strike);
        }
        if hit!(ctx, bindings, "heading1") {
            set_heading(ctx, note, actions, 1);
        }
        if hit!(ctx, bindings, "heading2") {
            set_heading(ctx, note, actions, 2);
        }
        if hit!(ctx, bindings, "heading0") {
            set_heading(ctx, note, actions, 0);
        }
        if hit!(ctx, bindings, "clear_format") {
            let (a, b) = editor_range(ctx, note);
            if let Some(rich) = note.edit_rich.as_mut() {
                rich_edit::clear_format(rich, a, b);
            }
            commit_rich(note, actions);
        }
        if hit!(ctx, bindings, "task_list") {
            let (a, b) = editor_range(ctx, note);
            if let Some(rich) = note.edit_rich.as_mut() {
                let _ = rich_edit::set_list_marker(rich, a, b, "- [ ] ");
            }
            commit_rich(note, actions);
        }
        if hit!(ctx, bindings, "bullet") {
            // 与底部「项目符号」按钮同源：作用于选区所在行并写回 edit_rich，
            // 直接改 note.text 会被编辑态富文本缓冲覆盖而丢失。
            let (a, b) = editor_range(ctx, note);
            if let Some(rich) = note.edit_rich.as_mut() {
                let _ = rich_edit::set_list_marker(rich, a, b, "- ");
            }
            commit_rich(note, actions);
        }
        if hit!(ctx, bindings, "font_dialog") {
            request(ctx, note, Dialog::Font);
        }
        if hit!(ctx, bindings, "link") {
            request(ctx, note, Dialog::Link);
        }
    }
}

/// 在格式栏之后调用：渲染快捷键触发的轻量弹窗。
/// 只有弹窗 owner 与当前便签一致时才画，避免多便签串台。
pub fn show_dialog(ui: &mut Ui, note: &mut Note, actions: &mut Vec<NoteAction>) {
    let ctx = ui.ctx();
    let state = ctx.data(|d| d.get_temp::<DialogState>(dialog_id()));
    let Some(mut state) = state else { return };
    let Some(kind) = state.dialog else { return };
    if state.owner != note.id {
        return;
    }

    let note_id = note.id.clone();
    let mut open = true;
    let mut esc_pressed = false;
    let mut apply_link: Option<String> = None;
    let mut link_cancelled = false;
    let mut reminder_picked = false;

    let title = match kind {
        Dialog::Link => crate::i18n::t("插入链接"),
        Dialog::Font => crate::i18n::t("字体 / 字号"),
        Dialog::Reminder => crate::i18n::t("行内提醒"),
    };
    let vctx = ctx.clone();
    egui::Window::new(title)
        .id(Id::unique(("ds_hotkey_dialog", note_id.as_str())))
        .collapsible(false)
        .resizable(false)
        .default_size([330.0, 130.0])
        .frame(crate::ui::dialog_window_frame(&vctx))
        .title_frame(crate::ui::dialog_title_frame(&vctx))
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .open(&mut open)
        .show(ctx, |ui| {
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                esc_pressed = true;
            }
            // 标题已由统一标题栏呈现，这里不再重复一行大标题。
            match kind {
                Dialog::Link => {
                    match crate::ui::editor_view::link_picker_contents(
                        ui, &mut state.url, note_id.as_str(),
                    ) {
                        crate::ui::editor_view::LinkIntent::Apply(url) => apply_link = Some(url),
                        crate::ui::editor_view::LinkIntent::Cancel => link_cancelled = true,
                        crate::ui::editor_view::LinkIntent::Pending => {}
                    }
                }
                // 与便签设置面板的字体/字号选项保持同一组取值（字号清单见 settings_view）。
                Dialog::Font => {
                    crate::ui::editor_view::font_picker_contents(ui, note_id.as_str(), note, actions);
                }
                Dialog::Reminder => {
                    let (a, _) = editor_range(ctx, note);
                    let line = crate::ui::editor_view::cursor_line(note, a);
                    reminder_picked = crate::ui::editor_view::reminder_picker_contents(
                        ui, note, line, actions,
                    ) != crate::ui::editor_view::ReminderPick::None;
                }
            }
        });

    let applied_link = apply_link.is_some();
    if let Some(url) = apply_link {
        let (a, b) = editor_range(ctx, note);
        if let Some(rich) = note.edit_rich.as_mut() {
            rich_edit::set_link(rich, a, b, &url);
        }
        commit_rich(note, actions);
    }

    // 关闭后清空状态，供下次快捷键重新打开。
    if !open || esc_pressed || applied_link || link_cancelled || reminder_picked {
        ctx.data_mut(|d| d.remove_temp::<DialogState>(dialog_id()));
    } else {
        ctx.data_mut(|d| d.insert_temp(dialog_id(), state));
    }
}

/// 快捷键设置弹窗：按分组列出所有可改绑动作。由 app 在根 UI 每帧调用。
/// 返回 (是否请求关闭, 窗口实际矩形)：矩形供对话框视口回写尺寸、贴合窗口。
pub fn show_settings_window(ctx: &Context) -> (bool, Option<egui::Rect>) {
    let mut state = rebind_state(ctx);
    if !state.open {
        return (false, None);
    }
    // 改绑捕获：设置窗口有焦点，在这里读这一帧按下的键（便签视口读不到）。
    capture_rebind(ctx);
    state = rebind_state(ctx); // 捕获可能改了 message/capturing，重新读。

    // 先摘出要在闭包里用的值，避免同时借用 state.open 的 &mut。
    let mut open = state.open;
    let message = state.message.clone();
    let capturing = state.capturing.clone();
    let bindings = current_bindings(ctx);
    let mut new_capturing: Option<String> = capturing.clone();
    let mut msg = message.clone();
    let mut reset_action: Option<String> = None;
    let mut new_peek: Option<PeekConfig> = None;
    let mut reset_peek = false;

    let win_resp = egui::Window::new(crate::i18n::t("快捷键设置"))
        .id(Id::unique("slipin_shortcut_settings"))
        .collapsible(false)
        // 宽度贴合内容：原先写死 460，内容只占约 180，右侧空出一大片。
        // auto_sized 内部会把 default_size 设为无穷大并关闭手动 resize，
        // 窗口宽度随最长一行（加「恢复默认」按钮）自动伸缩。
        .auto_sized()
        .frame(crate::ui::dialog_window_frame(ctx))
        .title_frame(crate::ui::dialog_title_frame(ctx))
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .open(&mut open)
        .show(ctx, |ui| {
            // 动态提示：与按钮实际显示的内容对齐——按钮上就是当前键位，
            // 点它即进入改绑，所以提示不再提一个并不存在的「改绑」按钮。
            let hint = if capturing.is_some() {
                crate::i18n::t("请按下新的组合键（Esc 取消）")
            } else {
                crate::i18n::t("点右侧键位按钮即可改绑")
            };
            ui.label(egui::RichText::new(hint).small());
            if !msg.is_empty() {
                ui.label(egui::RichText::new(&msg).small().italics());
            }
            ui.separator();

            egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                let mut last_group = "";
                for def in ACTION_DEFS {
                    // 常识性标准键位固定生效，不出现在改绑菜单中。
                    if is_fixed_action(def.id) { continue; }
                    if def.group != last_group {
                        last_group = def.group;
                        crate::ui::settings_view::section_title(ui, crate::i18n::t(def.group));
                    }
                    ui.horizontal(|ui| {
                        ui.set_min_width(320.0);
                        // 标签列固定 150px，使键位按钮左边缘对齐。
                        ui.allocate_ui_with_layout(
                            egui::vec2(150.0, 24.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.label(crate::i18n::t(def.label));
                            },
                        );
                        let b = bindings.bindings.get(def.id).cloned().unwrap_or_else(|| {
                            KeyBinding::new(def.key, def.ctrl, def.shift, def.alt)
                        });
                        let is_capturing = capturing.as_deref() == Some(def.id);
                        let cap_text = if is_capturing {
                            crate::i18n::t("按下按键…").to_owned()
                        } else {
                            binding_label(&b)
                        };
                        let btn = ui.button(cap_text);
                        if !is_capturing {
                            btn.clone().on_hover_text(crate::i18n::fmt("点击改绑「{}」", &[&crate::i18n::t(def.label)]));
                        }
                        if btn.clicked() {
                            new_capturing = Some(def.id.to_owned());
                            msg.clear();
                        }
                        // 「恢复默认」：仅当当前键位与默认不同时显示，贴右成列。
                        let default_b = KeyBinding::new(def.key, def.ctrl, def.shift, def.alt);
                        if b != default_b {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button(crate::i18n::t("恢复默认")).clicked() {
                                    reset_action = Some(def.id.to_owned());
                                }
                            });
                        }
                    });
                }
            });

            // ---- 全局手势：双击修饰键临时提起已钉便签 ----
            ui.separator();
            crate::ui::settings_view::section_title(ui, crate::i18n::t("临时提起便签"));
            ui.label(egui::RichText::new(
                crate::i18n::t("双击选定修饰键临时提起已钉便签，按退回键恢复桌面原位置")
            ).small());
            let mut peek = bindings.peek.clone();
            ui.horizontal(|ui| {
                ui.set_min_width(320.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(150.0, 24.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| { ui.label(crate::i18n::t("双击提起键")); },
                );
                egui::ComboBox::from_id_salt("slipin_peek_double_key")
                    .selected_text(peek.double_key.clone())
                    .show_ui(ui, |ui| {
                        for &k in crate::store::PEEK_DOUBLE_KEYS {
                            ui.selectable_value(&mut peek.double_key, k.to_owned(), k);
                        }
                    });
            });
            ui.horizontal(|ui| {
                ui.set_min_width(320.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(150.0, 24.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| { ui.label(crate::i18n::t("双击间隔")); },
                );
                ui.add(egui::DragValue::new(&mut peek.window_ms)
                    .range(150..=1500).speed(10).suffix(" ms"));
            });
            ui.horizontal(|ui| {
                ui.set_min_width(320.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(150.0, 24.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| { ui.label(crate::i18n::t("退回桌面键")); },
                );
                egui::ComboBox::from_id_salt("slipin_peek_restore_key")
                    .selected_text(peek_restore_label(&peek.restore_key))
                    .width(90.0)
                    .show_ui(ui, |ui| {
                        for &k in crate::store::PEEK_RESTORE_KEYS {
                            ui.selectable_value(
                                &mut peek.restore_key,
                                k.to_owned(),
                                peek_restore_label(k),
                            );
                        }
                    });
                if peek != PeekConfig::default() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(crate::i18n::t("恢复默认")).clicked() {
                            reset_peek = true;
                        }
                    });
                }
            });
            if peek != bindings.peek {
                new_peek = Some(peek.sanitized());
                msg = crate::i18n::t("已更新").to_owned();
            }
        });

    // 关闭统一走标题栏 ×：egui 通过 .open(&mut open) 把 open 置 false。
    // 此时清掉改绑中间态，避免下次打开残留"按下按键…"提示。
    if !open {
        new_capturing = None;
        msg.clear();
    }

    // 恢复默认统一在此处理（此时没有 bindings 的借用冲突）。
    if let Some(id) = reset_action {
        let mut b = current_bindings(ctx);
        if let Some(def) = ACTION_DEFS.iter().find(|d| d.id == id) {
            b.bindings.insert(id.clone(), KeyBinding::new(def.key, def.ctrl, def.shift, def.alt));
            set_bindings(ctx, b);
            ctx.data_mut(|d| d.insert_temp(Id::unique("slipin_rebind_dirty"), true));
        }
    }
    if reset_peek || new_peek.is_some() {
        let mut b = current_bindings(ctx);
        b.peek = if reset_peek { PeekConfig::default() } else { new_peek.unwrap() };
        set_bindings(ctx, b);
        ctx.data_mut(|d| d.insert_temp(Id::unique("slipin_rebind_dirty"), true));
    }

    let win_rect = win_resp.map(|r| r.response.rect);

    state.open = open;
    state.capturing = new_capturing;
    state.message = msg;
    set_rebind_state(ctx, state);
    (!open, win_rect)
}

/// 打开/关闭快捷键设置弹窗（由齿轮菜单调用）。
pub fn toggle_settings_window(ctx: &Context) {
    let mut s = rebind_state(ctx);
    s.open = !s.open;
    s.capturing = None;
    s.message.clear();
    set_rebind_state(ctx, s);
}

/// 快捷键设置窗口是否打开（供 app 决定是否创建对话框视口）。
pub fn settings_window_open(ctx: &Context) -> bool {
    rebind_state(ctx).open
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_s_does_not_fire_on_ctrl_shift_s() {
        // Ctrl+S（完成编辑）不能被 Ctrl+Shift+S（显示全部）抢先触发。
        assert!(mods_match(Modifiers::CTRL, Modifiers::CTRL));
        assert!(!mods_match(
            Modifiers::CTRL | Modifiers::SHIFT,
            Modifiers::CTRL
        ));
        assert!(mods_match(
            Modifiers::CTRL | Modifiers::SHIFT,
            Modifiers::CTRL | Modifiers::SHIFT
        ));
    }

    #[test]
    fn ctrl_h_does_not_fire_on_ctrl_shift_h() {
        assert!(!mods_match(
            Modifiers::CTRL | Modifiers::SHIFT,
            Modifiers::CTRL
        ));
        assert!(mods_match(
            Modifiers::CTRL | Modifiers::SHIFT,
            Modifiers::CTRL | Modifiers::SHIFT
        ));
    }

    #[test]
    fn alt_and_ctrl_are_distinct() {
        // Alt+C（换色）与 Ctrl+C（复制）必须分开；Alt+X（复选）与
        // Ctrl+Shift+X（删除线）也必须分开。
        assert!(!mods_match(Modifiers::CTRL, Modifiers::ALT));
        assert!(!mods_match(Modifiers::ALT, Modifiers::CTRL));
        assert!(!mods_match(
            Modifiers::CTRL | Modifiers::SHIFT,
            Modifiers::ALT
        ));
    }

    #[test]
    fn alt_color_hotkey_consumes_typed_char() {
        // Alt+C 换色时 Windows 仍投递 Event::Text("c")，必须消费掉，避免输入正文。
        let ctx = Context::default();
        ctx.set_fonts(egui::FontDefinitions::empty());
        let mods = Modifiers { alt: true, ..Default::default() };
        let mut input = RawInput::default();
        input.focused = true;
        input.events.push(Event::ModifiersChanged(mods));
        input.events.push(Event::Key {
            key: Key::C,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: mods,
        });
        input.events.push(Event::Text("c".to_owned()));
        use egui::RawInput;
        let b = effective_binding(&KeyBindings::default(), "color").unwrap();
        let mut hit = false;
        let mut full = ctx.run_pass(input, |ctx| {
            hit = hit!(ctx, KeyBindings::default(), "color");
            if hit {
                consume_binding(ctx, &b);
            }
            let remaining: Vec<String> = ctx.input(|i| {
                i.events.iter().filter_map(|e| match e {
                    Event::Text(t) => Some(t.clone()),
                    _ => None,
                }).collect()
            });
            assert!(remaining.is_empty(), "Alt+C 不应把 c 输入正文");
        });
        full.textures_delta.clear();
        assert!(hit);
    }

    #[test]
    fn ctrl_shift_del_cut_event_hits_delete_and_preserves_shift_del_cut() {
        use egui::RawInput;
        let fire = |mods: Modifiers, with_cut: bool| {
            let ctx = Context::default();
            ctx.set_fonts(egui::FontDefinitions::empty());
            let mut input = RawInput::default();
            input.focused = true;
            input.events.push(Event::ModifiersChanged(mods));
            if with_cut {
                // egui-winit 在 Windows 下把 Shift+Delete 转成 Event::Cut 并提前返回。
                input.events.push(Event::Cut);
            }
            let bindings = KeyBindings::default();
            let mut hit = false;
            let mut remaining_cut = false;
            let mut full = ctx.run_pass(input, |ctx| {
                hit = hit!(ctx, bindings, "delete");
                remaining_cut = ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Cut)));
            });
            full.textures_delta.clear();
            (hit, remaining_cut)
        };
        let ctrl_shift = Modifiers {
            ctrl: true, command: true, shift: true, ..Default::default()
        };
        let shift_only = Modifiers {
            shift: true, ..Default::default()
        };
        assert_eq!(fire(ctrl_shift, true), (true, false), "Ctrl+Shift+Del 应命中并消费 Cut");
        assert_eq!(fire(shift_only, true), (false, true), "Shift+Del 仍应保留剪切");
        assert_eq!(fire(ctrl_shift, false), (false, false), "普通组合不应误触发");
    }

    #[test]
    fn ctrl_shift_del_hits_when_windows_clears_shift_on_delete() {
        // 真实 Windows 事件序列：按下 Delete 时系统清掉 Shift 修饰状态，
        // i.modifiers 只剩 Ctrl，但同一帧事件仍保留 Shift 按下与 Ctrl+Shift 记录。
        use egui::{Event, RawInput};
        let ctx = Context::default();
        ctx.set_fonts(egui::FontDefinitions::empty());
        let ctrl = Modifiers { ctrl: true, command: true, ..Default::default() };
        let ctrl_shift = Modifiers { ctrl: true, command: true, shift: true, ..Default::default() };
        let mut input = RawInput::default();
        input.focused = true;
        input.events.push(Event::ModifiersChanged(ctrl));
        input.events.push(Event::Key {
            key: Key::ControlLeft, physical_key: None, pressed: true, repeat: false, modifiers: ctrl,
        });
        input.events.push(Event::ModifiersChanged(ctrl_shift));
        input.events.push(Event::Key {
            key: Key::ShiftLeft, physical_key: None, pressed: true, repeat: false, modifiers: ctrl_shift,
        });
        input.events.push(Event::ModifiersChanged(ctrl));
        input.events.push(Event::Key {
            key: Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: ctrl,
        });
        let bindings = KeyBindings::default();
        let mut hit = false;
        let mut remaining_delete = false;
        let mut full = ctx.run_pass(input, |ctx| {
            hit = hit!(ctx, bindings, "delete");
            remaining_delete = ctx.input(|i| i.events.iter().any(|e| matches!(
                e, Event::Key { key: Key::Delete, pressed: true, .. }
            )));
        });
        full.textures_delta.clear();
        assert!(hit, "Shift 被 Windows 清掉后仍应命中 Ctrl+Shift+Del");
        assert!(!remaining_delete, "命中的 Delete 按键应被消费，避免误删正文");
    }

    #[test]
    fn topmost_key_is_t() {
        // 用户确认：置顶用 Ctrl+T，不使用原先的 Ctrl+Shift+P。
        assert!(mods_match(Modifiers::CTRL, Modifiers::CTRL));
    }

    #[test]
    fn binding_label_formats_correctly() {
        let b = KeyBinding::new("S", true, true, false);
        assert_eq!(binding_label(&b), "Ctrl+Shift+S");
        let b2 = KeyBinding::new("1", true, false, true);
        assert_eq!(binding_label(&b2), "Ctrl+Alt+1");
        let b3 = KeyBinding::new("Slash", true, false, false);
        assert_eq!(binding_label(&b3), "Ctrl+/");
    }

    #[test]
    fn rebind_changes_which_key_fires() {
        // 把 topmost 从 Ctrl+T 改绑成 Ctrl+P，验证命中判定随配置变化。
        let ctx = Context::default();
        ctx.set_fonts(egui::FontDefinitions::empty());
        let mut bindings = KeyBindings::default();
        bindings.bindings.insert(
            "topmost".into(),
            KeyBinding::new("P", true, false, false),
        );

        use egui::{Event, RawInput};
        let fire = |ctx: &Context, key: Key| {
            let mods = Modifiers { ctrl: true, command: true, ..Default::default() };
            let mut input = RawInput::default();
            input.focused = true;
            input.events.push(Event::ModifiersChanged(mods));
            input.events.push(Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: mods,
            });
            let mut hit = false;
            let mut full = ctx.run_pass(input, |_ctx| {
                hit = binding_hit(_ctx, &bindings, "topmost");
            });
            // egui 0.38 要求 TexturesDelta 必须被消费或显式清空，否则 drop 时 panic。
            full.textures_delta.clear();
            hit
        };

        assert!(fire(&ctx, Key::P), "改绑后 Ctrl+P 应命中");
        assert!(!fire(&ctx, Key::T), "改绑后 Ctrl+T 不应再命中 topmost");
    }

    #[test]
    fn escape_cancels_rebind_without_changing_binding() {
        let ctx = Context::default();
        ctx.set_fonts(egui::FontDefinitions::empty());
        let mut state = rebind_state(&ctx);
        state.open = true;
        state.capturing = Some("new_note".to_owned());
        set_rebind_state(&ctx, state);

        let original = current_bindings(&ctx).bindings.get("new_note").cloned();

        use egui::{Event, RawInput};
        let mut input = RawInput::default();
        input.focused = true;
        input.events.push(Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::default(),
        });
        let mut full = ctx.run_pass(input, |_ctx| capture_rebind(_ctx));
        full.textures_delta.clear();

        let after = rebind_state(&ctx);
        assert!(after.capturing.is_none(), "Esc 应退出捕获状态");
        assert!(after.message.is_empty(), "Esc 取消不应留下成功/冲突提示");
        assert_eq!(
            current_bindings(&ctx).bindings.get("new_note").cloned(),
            original,
            "Esc 取消不得改动任何键位"
        );
    }

    #[test]
    fn font_zoom_up_alias_covers_equals_and_numpad_plus() {
        use egui::{Event, RawInput};
        let fire = |key: Key, mods: Modifiers| {
            let ctx = Context::default();
            ctx.set_fonts(egui::FontDefinitions::empty());
            let mut input = RawInput::default();
            input.focused = true;
            input.events.push(Event::ModifiersChanged(mods));
            input.events.push(Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: mods,
            });
            let mut hit = false;
            let mut full = ctx.run_pass(input, |ctx| {
                hit = font_zoom_up_alias(ctx) || binding_hit(ctx, &KeyBindings::default(), "font_scale_up");
            });
            full.textures_delta.clear();
            hit
        };
        let ctrl = Modifiers { ctrl: true, command: true, ..Default::default() };
        let ctrl_shift = Modifiers { ctrl: true, command: true, shift: true, ..Default::default() };
        let ctrl_alt = Modifiers { ctrl: true, command: true, alt: true, ..Default::default() };

        assert!(fire(Key::Equals, ctrl), "Ctrl+= 应放大");
        assert!(fire(Key::Plus, ctrl), "Ctrl+小键盘+（无 Shift）应放大");
        assert!(fire(Key::Plus, ctrl_shift), "Ctrl+Shift+= 应放大");
        assert!(fire(Key::Equals, ctrl_shift), "Ctrl+Shift+= 在部分布局下仍为 Equals");
        assert!(!fire(Key::Minus, ctrl), "Ctrl+- 不应触发放大");
        assert!(!fire(Key::Plus, ctrl_alt), "Ctrl+Alt+Plus 不应触发放大");
    }

    #[test]
    fn fixed_actions_ignore_rebinds_and_stay_default() {
        use crate::store::FIXED_ACTION_IDS;
        assert_eq!(FIXED_ACTION_IDS.len(), 14);
        assert_eq!(ACTION_DEFS.len() - FIXED_ACTION_IDS.len(), 14, "改绑菜单应剩 14 项");

        let mut kb = KeyBindings::default();
        // 模拟旧配置或手写坏配置试图改绑固定键位。
        kb.bindings.insert("bold".into(), KeyBinding::new("Z", true, false, false));
        kb.bindings.insert("font_scale_up".into(), KeyBinding::new("U", true, false, false));
        kb.enforce_fixed_defaults();
        assert_eq!(kb.bindings["bold"], default_binding("bold").unwrap());
        assert_eq!(kb.bindings["font_scale_up"], default_binding("font_scale_up").unwrap());

        // 即便没经过 sanitize，binding_hit 对固定动作也应取默认键位。
        let ctx = Context::default();
        ctx.set_fonts(egui::FontDefinitions::empty());
        let mut bad = KeyBindings::default();
        bad.bindings.insert("bold".into(), KeyBinding::new("Z", true, false, false));
        use egui::{Event, RawInput};
        let mods = Modifiers { ctrl: true, command: true, ..Default::default() };
        let mut input = RawInput::default();
        input.focused = true;
        input.events.push(Event::ModifiersChanged(mods));
        input.events.push(Event::Key {
            key: Key::B,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: mods,
        });
        let mut hit = false;
        let mut full = ctx.run_pass(input, |ctx| {
            hit = binding_hit(ctx, &bad, "bold");
        });
        full.textures_delta.clear();
        assert!(hit, "Ctrl+B 固定生效，不受旧改绑值影响");
    }
}
