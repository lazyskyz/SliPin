//! 应用总控：`eframe::App` 实现。
//!
//! 架构：一个隐藏的「根视口」作为调度中心，每张便签用 `show_viewport_immediate`
//! 开一个独立原生窗口（单进程、单事件循环，状态无需 Arc<Mutex>）。
//! 非 UI 工作（托盘命令、单实例唤醒、Win+D 守护、防抖保存）放在 `App::logic`。

use crate::note::{self, Mode, Note, NoteColor};
use crate::platform::win32;
use crate::store::{self, Store, StyleDefaults};
use crate::ui::{self, NoteAction};
use eframe::{egui, Frame};
use egui::{Pos2, RichText, Vec2, ViewportBuilder, ViewportCommand, ViewportId, WindowLevel};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconEvent};

const HUB_TITLE: &str = "SliPin::Hub";
const GUARD_INTERVAL: Duration = Duration::from_millis(400);
const SAVE_DEBOUNCE: Duration = Duration::from_millis(700);
const TICK: Duration = Duration::from_millis(150);
/// 回收站过期扫描间隔：运行中每 2 小时清理一次 7 天前的条目。
const TRASH_SWEEP_INTERVAL: Duration = Duration::from_secs(2 * 3600);
/// 活动（未隐藏）便签数量上限；达到上限后新建入口只给托盘提示。
const MAX_ACTIVE_NOTES: usize = 24;
/// 全局文字缩放（Windows 记事本规则）：10%～500%，每格 10%，Ctrl+0 恢复 100%。
/// 只改文字渲染尺寸，不改窗体大小、不改存档字号。
const FONT_SCALE_PCT_MIN: i32 = 10;
const FONT_SCALE_PCT_MAX: i32 = 500;
const FONT_SCALE_STEP_PCT: i32 = 10;

/// 根据便签状态生成/更新视口参数。
///
/// `ViewportBuilder` 在 egui 中是「累积式」的：None 表示保持现值，`patch()` 只对
/// 变化的字段发命令。因此位置/尺寸只在 `needs_geometry` 时下发，避免和用户拖动打架。
fn viewport_builder(note: &Note, icon: &Arc<egui::IconData>) -> ViewportBuilder {
    let level = if note.locked {
        WindowLevel::AlwaysOnBottom
    } else if note.topmost {
        WindowLevel::AlwaysOnTop
    } else {
        WindowLevel::Normal
    };

    let mut b = ViewportBuilder::default()
        .with_title(note.window_title())
        .with_decorations(false)
        .with_resizable(true)
        // 注意：这里不能写 with_taskbar(false)。winit 在 Windows 上用
        // ITaskbarList::DeleteTab 实现，而「显示桌面」只最小化任务栏列表里的窗口，
        // 那样会让未锁定的便签也免疫 Win+D，解除锁定就失去意义。
        // 置顶/锁定态由 platform/win32.rs 单独设置 WS_EX_TOOLWINDOW 摘除任务栏按钮；
        // 全部便签都置顶或锁定时，任务栏图标自动收起到常驻托盘。
        .with_active(true)
        .with_visible(true)
        .with_icon(icon.clone())
        // 透明视口：顶部 30px 工具条带露出桌面，黄块四角才是圆角。
        // 必须配合 App::clear_color 返回全透明，否则 eframe 默认深灰底会盖住透明区。
        .with_transparent(true)
        .with_min_inner_size(Vec2::new(160.0, 34.0))
        .with_clamp_size_to_monitor_size(false)
        .with_window_level(level);

    if note.needs_geometry {
        b = b
            .with_position(Pos2::new(note.pos[0], note.pos[1]))
            .with_inner_size(Vec2::new(note.size[0], note.size[1]));
    }
    b
}

pub struct StickyApp {
    store: Store,
    notes: Vec<Note>,
    /// 新建便签沿用的字体/字号（来自 settings.yaml，用户改动后立即更新）。
    defaults: StyleDefaults,
    icon: Arc<egui::IconData>,

    wake_event: isize,
    hotkey_new: isize,
    /// Ctrl+Alt+1~4 场景热键事件句柄（下标 0..3 = 场景 1..4）。
    scene_hotkeys: [isize; 4],
    /// 双击 Alt 临时提起 / Esc 退回桌面的全局事件句柄。
    peek_events: (isize, isize),
    /// 双击 Alt 的临时提起态：只改 Z 序，不写回 locked/topmost。
    peek_raised: bool,
    /// 进入提起态前的桌面原坐标快照；Esc 时按此还原位置与存档。
    peek_snapshot: Vec<(String, [f32; 2])>,
    defview: isize,
    /// 保持托盘图标存活（drop 会自动移除）；同时用于便签/场景变化后重建菜单。
    tray: TrayIcon,
    autostart_item: CheckMenuItem,
    autostart: bool,
    /// 便签场景配置（scenes.yaml）。
    scenes: crate::scene::SceneConfig,
    /// 「便签场景」管理窗口开关。
    scene_manage_open: bool,

    /// 待处理动作（来自托盘事件 / 唤醒事件 / 上一帧视口 UI）。
    pending: Vec<NoteAction>,
    wake_front: bool,

    dirty: bool,
    last_edit: Instant,
    last_guard: Instant,

    /// 全局文字缩放百分比（100 = 100%），按 Windows 记事本规则 10%～500%、步进 10%。
    font_scale_pct: i32,
    /// 字号缩放后冻结「按内容自动增高」，直到用户再次编辑正文（只变文字不变窗体）。
    zoom_auto_height_locked: bool,
    /// 便签中心（搜索）窗口开关。
    finder_open: bool,
    finder_query: String,
    /// 「便签设置」面板目标便签 id（None = 关闭）。
    settings_target: Option<String>,
    /// 「关于」窗口开关。
    about_open: bool,
    /// 「使用说明」窗口开关。
    help_open: bool,
    /// 独立右键菜单：目标便签 id + 打开时的鼠标屏幕坐标（None = 未打开）。
    /// 菜单画在单独视口里，尺寸不受便签窗口限制，小窗口也能完整显示。
    menu_target: Option<(String, [f32; 2])>,
    /// 每次打开右键菜单递增，用新的 ViewportId 避免复用已关闭的 immediate viewport
    /// （同 Id 重建偶发内容空白或被便签盖住）。
    menu_seq: u64,
    /// 独立齿轮菜单：目标便签 id + 齿轮按钮的屏幕坐标（None = 未打开）。
    /// 同右键菜单的理由：MenuButton 弹层会被便签小窗口裁掉，改用独立视口。
    gear_menu_target: Option<(String, [f32; 2])>,
    /// 齿轮菜单「语言」二级子菜单的屏幕坐标（None = 未打开）。
    lang_menu_pos: Option<[f32; 2]>,
    /// 活动便签达上限时的视图提示到期时间（None = 不显示）。用时刻而非 bool，
    /// 这样无需额外的关闭动作，几秒后自然收起。
    limit_notice_until: Option<Instant>,
    /// 删除二次确认：待确认的便签 id + 首次点击时刻。3 秒内再点才移入回收站。
    pending_delete: Option<(String, Instant)>,
    /// 「再点一次确认删除」/「已移到回收站 · 查看」提示的到期时间。
    delete_notice_until: Option<Instant>,
    /// 删除提示独立视口的锚点（被删便签附近），避免便签删掉后提示一起消失。
    delete_toast_pos: Option<[f32; 2]>,
    /// 回收站条目（trash/，7 天缓冲后自动彻底删除）。
    trash: Vec<store::TrashEntry>,
    /// 回收站窗口状态（勾选项 + 贴靠位置；None = 关闭）。
    trash_view: Option<ui::trash_view::TrashState>,
    /// 上次扫描回收站过期条目的时刻。
    last_trash_sweep: Instant,
    /// 自定义日期时间提醒选择器状态（None = 关闭）。
    custom_reminder: Option<crate::ui::reminder_view::CustomReminderState>,
    /// 「提醒清单」汇总窗口状态（None = 关闭）。
    reminder_list: Option<crate::ui::reminder_view::ReminderListState>,
    /// 已触发过的提醒，避免重复弹（便签 id、页索引、到期时刻、行号；页面级用 usize::MAX）。
    fired_reminders: std::collections::HashSet<(String, u64, usize)>,
}

impl StickyApp {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        store: Store,
        mut notes: Vec<Note>,
        mut scenes: crate::scene::SceneConfig,
        icon: Arc<egui::IconData>,
        wake_event: isize,
        defview: isize,
        tray: TrayIcon,
        hotkey_new: isize,
        scene_hotkeys: [isize; 4],
        peek_events: (isize, isize),
        autostart_item: CheckMenuItem,
        autostart: bool,
    ) -> Self {
        // 关闭 egui 内置的 Ctrl+±/Ctrl+0 整个 GUI 缩放：它会改 pixels_per_point
        // 让窗口尺寸跟着变，与本应用的「只缩放文字、不改窗体」冲突。
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        apply_language_fonts(&cc.egui_ctx);
        // 时间片固定用微软雅黑：命名族需无条件注册，不能依赖便签正文恰好选了它。
        crate::ui::fonts::ensure_loaded(&cc.egui_ctx, "msyh");
        // 图标走原型 SVG 的密集采样点。egui 默认把线段吸附到物理像素网格，
        // 会把曲线的小线段拉出锯齿；关掉后走 feathering 抗锯齿，更贴近浏览器 SVG。
        cc.egui_ctx.tessellation_options_mut(|o| o.round_line_segments_to_pixels = false);
        // 右键菜单文字下的灰底有两层来源：
        //   1) popup/menu frame 的 popup_shadow —— 弹出层外围投影；
        //   2) ui.button() 默认的 button_frame —— 文字背后 (230,230,230) 的灰块 + 描边。
        // 菜单要像原生右键菜单那样文字直接贴在白底上，两层都得关。
        // button_frame 只在「按钮没有显式 .fill()」时生效，便签工具栏/格式栏的按钮
        // 都显式 fill 了纸面色，不受影响；提醒/finder 里裸 ui.button 变纯文字也合适。
        cc.egui_ctx.all_styles_mut(|style| {
            style.visuals.popup_shadow = egui::Shadow::NONE;
            style.visuals.window_shadow = egui::Shadow::NONE;
            style.visuals.button_frame = false;
            // 全菜单字号收成 12 / 14 / 15 / 18 四档：说明 12、主项 14、
            // 分组标题与格式栏 15、窗口标题与瞬时提示 18。
            if let Some(f) = style.text_styles.get_mut(&egui::TextStyle::Small) {
                f.size = 12.0;
            }
            if let Some(f) = style.text_styles.get_mut(&egui::TextStyle::Body) {
                f.size = 14.0;
            }
            if let Some(f) = style.text_styles.get_mut(&egui::TextStyle::Button) {
                f.size = 14.0;
            }
            // 二级子菜单与底栏下拉与右键/齿轮菜单统一左右 8、上下 6。
            style.spacing.menu_margin = egui::Margin::symmetric(8, 6);
        });
        // 全局默认字体要在首帧前注册，否则新建便签会回退到系统默认。
        let defaults = store.load_defaults();
        // 便签场景：调用方已加载，这里兜底确保 4 个槽位都在。
        scenes.ensure_groups(4);
        // 键位配置注入 ctx：所有便签视口共享同一份，改绑后原地更新并写盘。
        crate::ui::hotkeys::set_bindings(&cc.egui_ctx, store.load_keybindings());
        crate::ui::fonts::ensure_loaded(&cc.egui_ctx, &defaults.font_family);
        // 旧存档里已有的自定义字体要在首帧前注册，否则会回退到系统默认。
        for n in &notes {
            crate::ui::fonts::ensure_loaded(&cc.egui_ctx, &n.style.font_family);
        }
        // 启动清洗：存档里若有跑到屏幕外的坐标（曾出现 pos.y=-581），
        // 按 needs_geometry 下发就会把窗口摆到看不见的地方。先拉回可见区。
        let mut cleaned = false;
        for (i, n) in notes.iter_mut().enumerate() {
            if !win32::sane_pos(n.pos, n.size) {
                n.pos = win32::safe_pos(i);
                n.needs_geometry = true;
                cleaned = true;
            }
        }
        // 立即把修正后的坐标写回存档，避免坏值一直留在 index.yaml 里。
        if cleaned {
            store.save(&notes);
        }
        // 回收站：启动时先清理超过 7 天的条目，再载入剩余条目。
        let _ = store.purge_expired_trash();
        let trash = store.load_trash();
        Self {
            store,
            notes,
            defaults,
            icon,
            wake_event,
            hotkey_new,
            scene_hotkeys,
            peek_events,
            peek_raised: false,
            peek_snapshot: Vec::new(),
            defview,
            tray,
            autostart_item,
            autostart,
            scenes,
            scene_manage_open: false,
            pending: Vec::new(),
            wake_front: false,
            dirty: false,
            last_edit: Instant::now(),
            last_guard: Instant::now(),
            font_scale_pct: 100,
            zoom_auto_height_locked: false,
            finder_open: false,
            finder_query: String::new(),
            settings_target: None,
            about_open: false,
            help_open: false,
            menu_target: None,
            menu_seq: 0,
            gear_menu_target: None,
            lang_menu_pos: None,
            limit_notice_until: None,
            pending_delete: None,
            delete_notice_until: None,
            delete_toast_pos: None,
            trash,
            trash_view: None,
            last_trash_sweep: Instant::now(),
            custom_reminder: None,
            reminder_list: None,
            fired_reminders: std::collections::HashSet::new(),
        }
    }

    fn note_mut(&mut self, id: &str) -> Option<&mut Note> {
        self.notes.iter_mut().find(|n| n.id == id)
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
        self.last_edit = Instant::now();
    }

    /// 双击 Alt：记录所有已钉便签的桌面原坐标，并临时提到顶层。
    /// 已在提起态时重复触发不覆盖快照，避免中途拖动后 Esc 回不到最初位置。
    fn enter_peek(&mut self) {
        if self.peek_raised {
            return;
        }
        self.peek_snapshot.clear();
        for n in &self.notes {
            if !n.locked || n.hidden {
                continue;
            }
            let hwnd = win32::find_window(&n.window_title());
            let pos = win32::outer_pos(hwnd).unwrap_or(n.pos);
            self.peek_snapshot.push((n.id.clone(), pos));
            win32::sync_window(hwnd, self.defview, n.locked, n.topmost, true);
        }
        self.peek_raised = !self.peek_snapshot.is_empty();
    }

    /// Esc / 手动切换钉住状态：还原原坐标、压回桌面底层，并写回存档。
    fn exit_peek(&mut self, ctx: &egui::Context) {
        if !self.peek_raised {
            return;
        }
        self.peek_raised = false;
        let snapshot = std::mem::take(&mut self.peek_snapshot);
        let defview = self.defview;
        for (id, pos) in snapshot {
            let Some(n) = self.note_mut(&id) else { continue };
            if n.hidden {
                continue;
            }
            n.pos = pos;
            let hwnd = win32::find_window(&n.window_title());
            if hwnd != 0 {
                win32::set_outer_pos(hwnd, pos);
                win32::sync_window(hwnd, defview, n.locked, n.topmost, false);
            }
            ctx.send_viewport_cmd_to(
                ViewportId::from_hash_of(&id),
                ViewportCommand::OuterPosition(Pos2::new(pos[0], pos[1])),
            );
        }
        self.mark_dirty();
    }

    /// 把编辑态的所见即所得缓冲编码回当前标签页的 markdown，并清空缓冲。
    /// 切换标签 / 新建 / 关闭标签前调用，避免缓冲跟着错误的标签走。
    fn flush_edit_rich(n: &mut crate::note::Note) {
        if let Some(rich) = n.edit_rich.take() {
            *n.text_mut() = crate::ui::rich_edit::encode(&rich);
        }
        // 编辑缓冲收尾时一并清掉待输入样式，避免残留到下一次编辑。
        n.edit_pending = Default::default();
    }

    /// 关闭右键菜单与齿轮菜单：清空目标并显式关掉对应 immediate viewport，
    /// 避免旧窗口残留或菜单沉到便签底下后仍占着界面。
    fn dismiss_menus(&mut self, ctx: &egui::Context) {
        if self.menu_target.take().is_some() {
            ctx.send_viewport_cmd_to(
                ViewportId::from_hash_of(("slipin_context_menu", self.menu_seq)),
                egui::ViewportCommand::Close,
            );
        }
        if self.gear_menu_target.take().is_some() {
            ctx.send_viewport_cmd_to(
                ViewportId::from_hash_of("slipin_gear_menu"),
                egui::ViewportCommand::Close,
            );
        }
        if self.lang_menu_pos.take().is_some() {
            ctx.send_viewport_cmd_to(
                ViewportId::from_hash_of("slipin_lang_menu"),
                egui::ViewportCommand::Close,
            );
        }
    }

    /// 统一执行动作，避免视口闭包里改动全局状态。
    /// 把便签从活动列表移入回收站，并弹出「已移到回收站 · 查看」提示。
    /// 位置、颜色、字号、锁定/置顶与正文由 store.move_to_trash 完整保留。
    fn move_note_to_trash(&mut self, id: &str) {
        self.pending_delete = None;
        if let Some(idx) = self.notes.iter().position(|n| n.id == id) {
            let now = Instant::now();
            let note = self.notes.remove(idx);
            self.store.move_to_trash(&note);
            self.trash = self.store.load_trash();
            self.delete_toast_pos = Some([
                note.pos[0] + note.size[0] * 0.5 - 116.0,
                note.pos[1] + note.size[1] * 0.5 - 26.0,
            ]);
            self.delete_notice_until = Some(now + Duration::from_secs(4));
            self.mark_dirty();
            self.rebuild_tray_menu();
        }
    }

    fn apply_actions(&mut self, actions: Vec<NoteAction>, ctx: &egui::Context) {
        for action in actions {
            match action {
                NoteAction::Edit(id) => {
                    if let Some(n) = self.note_mut(&id) {
                        // 编辑态内点正文空白处也会再收到一次 Edit。此时若重置待输入
                        // 样式，用户「点 B → 点正文 → 输入」的链条就断了（记事本里
                        // 移动光标不该清掉格式开关）。只有从非编辑态真正进入时才清零。
                        let entering_fresh = !matches!(n.mode, Mode::Editor);
                        // 隐藏态下点黄块进入编辑：正文必须恢复可见，否则会「隐藏着的
                        // TextEdit 照样吃键盘」，用户看不到自己在打什么。
                        n.content_visible = true;
                        // 所见即所得：把 markdown 解析成「纯文本 + 样式」作为编辑缓冲。
                        n.edit_rich = Some(crate::ui::rich_edit::parse(n.text()));
                        if entering_fresh {
                            n.edit_pending = Default::default();
                        }
                        n.mode = Mode::Editor;
                        // 点一下黄块即光标激活：请求文本框焦点并把光标落到末尾。
                        // 用与 editor_view 相同的 Id，跨视口按 Id 生效。
                        let edit_id = egui::Id::unique(("slipin_editor", id.as_str()));
                        let end = n.text().chars().count();
                        let mut state = egui::widgets::text_edit::TextEditState::load(ctx, edit_id)
                            .unwrap_or_default();
                        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(
                            egui::text::CCursor::new(end),
                        )));
                        state.store(ctx, edit_id);
                        ctx.memory_mut(|m| m.request_focus(edit_id));
                        // egui 的焦点按 viewport_id 隔离，根视口设的焦点对便签
                        // immediate viewport 不生效，需排到便签视口帧内再请求一次。
                        ui::editor_view::queue_editor_focus(ctx, &id);
                    }
                }
                NoteAction::FinishEdit(id) => {
                    if let Some(n) = self.note_mut(&id) {
                        // 退出编辑：把所见即所得缓冲编码回 markdown（plain 编辑与格式按钮
                        // 的样式改动都在缓冲里，render/format_bar 每次改动也会即时写回 text，
                        // 这里再兜底编码一次确保一致），然后清空缓冲。
                        if let Some(rich) = n.edit_rich.take() {
                            *n.text_mut() = crate::ui::rich_edit::encode(&rich);
                        }
                        n.edit_pending = Default::default();
                        let styled = crate::ui::rich_edit::normalize_styled_list_markers(n.text());
                        let normalized = store::normalize_ordered_lists(&styled);
                        *n.text_mut() = normalized;
                        // 退出编辑：鼠标仍在便签内则回悬停态（工具条继续显示），否则回展示态。
                        n.mode = if n.pointer_inside { Mode::Hover } else { Mode::Display };
                        n.touch();
                        // 鼠标离开窗口时也要放开键盘焦点，否则文字继续被隐藏的编辑框吃掉。
                        let edit_id = egui::Id::unique(("slipin_editor", id.as_str()));
                        ctx.memory_mut(|m| m.surrender_focus(edit_id));
                    }
                    self.mark_dirty();
                }
                NoteAction::Hide(id) => {
                    if let Some(n) = self.note_mut(&id) {
                        n.hidden = true;
                        n.mode = Mode::Display;
                    }
                    self.mark_dirty();
                }
                NoteAction::ShowAll => {
                    for (i, n) in self.notes.iter_mut().enumerate() {
                        n.hidden = false;
                        if !win32::sane_pos(n.pos, n.size) {
                            n.pos = win32::safe_pos(i);
                        }
                        n.needs_geometry = true;
                    }
                    self.wake_front = true;
                    self.mark_dirty();
                }
                NoteAction::HideAll => {
                    for n in &mut self.notes {
                        n.hidden = true;
                        n.mode = Mode::Display;
                    }
                    self.mark_dirty();
                }
                NoteAction::SetLocked(id, locked) => {
                    // 手动切换钉住状态时先退出临时提起态，避免残留 TOPMOST 与偏移坐标。
                    self.exit_peek(ctx);
                    let defview = self.defview;
                    if let Some(n) = self.note_mut(&id) {
                        n.locked = locked;
                        if locked {
                            n.topmost = false;
                        }
                        let hwnd = win32::find_window(&n.window_title());
                        win32::sync_window(hwnd, defview, n.locked, n.topmost, false);
                    }
                    self.mark_dirty();
                }
                NoteAction::SetTopmost(id, topmost) => {
                    self.exit_peek(ctx);
                    let defview = self.defview;
                    if let Some(n) = self.note_mut(&id) {
                        n.topmost = topmost;
                        if topmost {
                            // 置顶与锁定互斥：sync_window 用 want_top = topmost && !locked，
                            // 锁定态下置顶会被守护线程每 400ms 压回去，点了像没反应。
                            // 开置顶时先解锁，菱形按钮的置顶才真正生效。
                            n.locked = false;
                        }
                        let hwnd = win32::find_window(&n.window_title());
                        win32::sync_window(hwnd, defview, n.locked, n.topmost, false);
                    }
                    self.mark_dirty();
                }
                NoteAction::SetColor(id, color) => {
                    if let Some(n) = self.note_mut(&id) {
                        n.color = color;
                        // 自定义纸面会盖过预设色；选预设色时清除覆盖，保证切换即时可见。
                        n.style.paper_rgb = None;
                    }
                    self.mark_dirty();
                }
                NoteAction::New => {
                    // 四个新建入口（+ / Ctrl+N / 托盘 / Ctrl+Alt+N）都汇流到这里，
                    // 统一在 action 层拦截；隐藏的便签不占活动名额。
                    let active = self.notes.iter().filter(|n| !n.hidden).count();
                    if active >= MAX_ACTIVE_NOTES {
                        // 视图提示：便签窗口居中显示「Less is more.」，几秒后自动收起。
                        self.limit_notice_until =
                            Some(Instant::now() + Duration::from_secs(4));
                        continue;
                    }
                    let color = self
                        .notes
                        .last()
                        .map(|n| n.color)
                        .unwrap_or(NoteColor::Gold);
                    // 用所有可见且坐标有效的便签做碰撞检测找空位，避免新便签
                    // 与已有便签重叠（旧逻辑基于最后一张累加偏移，出屏后触发
                    // safe_pos(index%6) 取模撞车，导致完全重叠）。
                    let occupied: Vec<([f32; 2], [f32; 2])> = self
                        .notes
                        .iter()
                        .filter(|n| !n.hidden && win32::sane_pos(n.pos, n.size))
                        .map(|n| (n.pos, n.size))
                        .collect();
                    // 不重叠的前提下，优先落在离当前鼠标光标最近的网格空位。
                    let pos = note::find_free_pos(
                        &occupied,
                        win32::virtual_screen(),
                        [413.0, 333.0],
                        Some(win32::cursor_pos()),
                    );
                    let mut note = Note::new(store::new_id(), color, pos);
                    // 沿用上一次配置的字体/字号（settings.yaml 中的全局默认值）。
                    note.style.font_family = self.defaults.font_family.clone();
                    note.style.font_size = self.defaults.font_size;
                    self.notes.push(note);
                    self.mark_dirty();
                    self.rebuild_tray_menu(); // 便签列表菜单要加入新便签
                }
                NoteAction::Delete(id) => {
                    // 工具栏垃圾桶：3 秒内对同一便签再点一次才移入回收站，避免误触。
                    let now = Instant::now();
                    let confirmed = matches!(
                        self.pending_delete.as_ref(),
                        Some((pid, at)) if pid == &id && now.duration_since(*at) < Duration::from_secs(3)
                    );
                    if confirmed {
                        self.dismiss_menus(ctx);
                        self.move_note_to_trash(&id);
                    } else {
                        let anchor = self.notes.iter().find(|n| n.id == id)
                            .map(|n| n.pos)
                            .unwrap_or_else(win32::cursor_pos);
                        self.pending_delete = Some((id, now));
                        self.delete_toast_pos = Some([anchor[0] + 90.0, anchor[1] + 140.0]);
                        // 弹一条「再点一次确认」的提示。
                        self.delete_notice_until = Some(now + Duration::from_secs(3));
                        ctx.request_repaint();
                    }
                }
                NoteAction::DeleteImmediate(id) => {
                    // 右键菜单 / 快捷键：单次触发即移入回收站，靠 7 天缓冲与提示兜底。
                    self.dismiss_menus(ctx);
                    self.move_note_to_trash(&id);
                }
                NoteAction::OpenTrash => {
                    self.trash_view = Some(ui::trash_view::TrashState::new());
                }
                NoteAction::RestoreTrash(ids) => {
                    let mut restored_any = false;
                    for id in ids {
                        if let Some(note) = self.store.restore_from_trash(&id) {
                            if !self.notes.iter().any(|n| n.id == note.id) {
                                self.notes.push(note);
                                restored_any = true;
                            }
                        }
                    }
                    if restored_any {
                        self.trash = self.store.load_trash();
                        if let Some(st) = &mut self.trash_view {
                            st.retain(&self.trash);
                        }
                        self.wake_front = true;
                        self.mark_dirty();
                        self.rebuild_tray_menu();
                    }
                }
                NoteAction::PurgeTrash(ids) => {
                    for id in ids {
                        self.store.purge_trash_entry(&id);
                    }
                    self.trash = self.store.load_trash();
                    if let Some(st) = &mut self.trash_view {
                        st.retain(&self.trash);
                    }
                    self.rebuild_tray_menu();
                }
                NoteAction::ClearTrash => {
                    self.store.clear_trash();
                    self.trash.clear();
                    if let Some(st) = &mut self.trash_view {
                        st.selected.clear();
                    }
                    self.rebuild_tray_menu();
                }
                NoteAction::OpenMenu(id) => {
                    // 先关掉已有菜单，避免菜单开着再右键别处时旧视口残留。
                    self.dismiss_menus(ctx);
                    // 记录右键时的鼠标屏幕坐标，供独立菜单视口定位；
                    // 每次打开换新 ViewportId，避免复用已关闭的 immediate viewport。
                    self.menu_seq += 1;
                    self.menu_target = Some((id, win32::cursor_pos()));
                    ctx.request_repaint();
                }
                NoteAction::OpenGearMenu(id) => {
                    self.dismiss_menus(ctx);
                    self.menu_seq += 1;
                    let pos = win32::cursor_pos();
                    self.gear_menu_target = Some((id, pos));
                    ctx.request_repaint();
                }
                NoteAction::DismissMenu => {
                    self.dismiss_menus(ctx);
                }
                NoteAction::EditCommand(id, cmd) => {
                    // 菜单在独立视口，命令经 ctx data 送回便签视口；归还原生焦点并请求重绘。
                    ui::editor_view::queue_edit_command(ctx, &id, cmd);
                    ctx.send_viewport_cmd_to(
                        ViewportId::from_hash_of(&id),
                        egui::ViewportCommand::Focus,
                    );
                    ctx.request_repaint();
                }
                NoteAction::Autostart(enable) => {
                    win32::set_autostart(enable);
                    self.autostart = win32::autostart_enabled();
                    self.autostart_item.set_checked(self.autostart);
                }
                NoteAction::TextChanged(id) => {
                    self.zoom_auto_height_locked = false;
                    if let Some(n) = self.note_mut(&id) {
                        n.touch();
                    }
                    self.mark_dirty();
                }
                // ---- 便签标题 ----
                NoteAction::RenameNote(id, title) => {
                    if let Some(n) = self.note_mut(&id) {
                        n.title = title;
                        n.touch();
                    }
                    self.mark_dirty();
                    self.rebuild_tray_menu(); // 托盘「打开便签」列表显示标题
                }
                // ---- 行内提醒：统一写入光标所在行的 `@时间` ----
                NoteAction::SetLineReminder(id, line, when) => {
                    let now = note::now_sec();
                    let marker = when.map(|due| crate::reminder::format_due_marker(due, now));
                    if let Some(n) = self.note_mut(&id) {
                        let new_text = crate::reminder::apply_line_marker(
                            n.text(), line, marker.as_deref(), now,
                        );
                        if new_text != n.text() {
                            *n.text_mut() = new_text;
                            n.edit_rich = None;
                            n.touch();
                            self.mark_dirty();
                        }
                    }
                    self.fired_reminders.retain(|(nid, _, l)| !(nid == &id && *l == line));
                }
                NoteAction::OpenCustomReminder(id, line) => {
                    self.custom_reminder = Some(
                        crate::ui::reminder_view::CustomReminderState::new(id, line),
                    );
                }
                NoteAction::OpenReminderList(id, line) => {
                    self.reminder_list = Some(
                        crate::ui::reminder_view::ReminderListState::new(id, line),
                    );
                }
                NoteAction::FocusReminder(id, line) => {
                    if let Some(n) = self.note_mut(&id) {
                        Self::flush_edit_rich(n);
                        n.hidden = false;
                        n.needs_geometry = true;
                        n.edit_rich = None;
                        n.mode = Mode::Editor;
                        ui::editor_view::queue_editor_jump(ctx, &id, line);
                        ui::editor_view::queue_editor_focus(ctx, &id);
                        self.wake_front = true;
                    }
                }
                NoteAction::ClearLineReminder(id, line) => {
                    let now = note::now_sec();
                    if let Some(n) = self.note_mut(&id) {
                        let new_text = crate::reminder::apply_line_marker(
                            n.text(), line, None, now,
                        );
                        if new_text != n.text() {
                            *n.text_mut() = new_text;
                            n.edit_rich = None;
                            n.touch();
                            self.mark_dirty();
                        }
                    }
                    self.fired_reminders.retain(|(nid, _, l)| !(nid == &id && *l == line));
                }
                // ---- 编辑辅助 ----
                NoteAction::FontZoom(steps) => {
                    self.font_scale_pct = (self.font_scale_pct + steps * FONT_SCALE_STEP_PCT)
                        .clamp(FONT_SCALE_PCT_MIN, FONT_SCALE_PCT_MAX);
                    self.zoom_auto_height_locked = true;
                }
                NoteAction::FontZoomReset => {
                    self.font_scale_pct = 100;
                    self.zoom_auto_height_locked = true;
                }
                NoteAction::OpenFinder => {
                    self.finder_open = true;
                }
                NoteAction::OpenSettings(id) => {
                    self.settings_target = Some(id);
                }
                NoteAction::OpenShortcuts => {
                    crate::ui::hotkeys::toggle_settings_window(ctx);
                }
                NoteAction::OpenHelp => {
                    self.help_open = true;
                }
                NoteAction::OpenAbout => {
                    self.about_open = true;
                }
                NoteAction::ToggleContentVisible(id) => {
                    if let Some(n) = self.note_mut(&id) {
                        n.content_visible = !n.content_visible;
                        // 若是在编辑态里点了「隐藏正文」，先把编辑缓冲收尾并退出编辑态，
                        // 让焦点回到窗口外——否则隐藏 TextEdit 仍会吞掉键盘输入。
                        if !n.content_visible && n.mode == Mode::Editor {
                            if let Some(rich) = n.edit_rich.take() {
                                *n.text_mut() = crate::ui::rich_edit::encode(&rich);
                            }
                            n.edit_pending = Default::default();
                            let styled = crate::ui::rich_edit::normalize_styled_list_markers(n.text());
                            *n.text_mut() = store::normalize_ordered_lists(&styled);
                            n.mode = if n.pointer_inside { Mode::Hover } else { Mode::Display };
                            let edit_id =
                                egui::Id::unique(("slipin_editor", id.as_str()));
                            ctx.memory_mut(|m| m.surrender_focus(edit_id));
                            n.touch();
                        }
                    }
                    self.mark_dirty();
                }
                NoteAction::StyleChanged(id) => {
                    self.zoom_auto_height_locked = false;
                    let changed = self.note_mut(&id).map(|n| {
                        crate::ui::fonts::ensure_loaded(ctx, &n.style.font_family);
                        (n.style.font_family.clone(), n.style.font_size)
                    });
                    if let Some((family, size)) = changed {
                        // 「前一次配置」成为全局默认：任一便签改动字体/字号都更新
                        // 新建便签的初始值，直到用户再改成别的值。
                        self.defaults.font_family = family;
                        self.defaults.font_size = size;
                        self.store.save_defaults(&self.defaults);
                    }
                    self.mark_dirty();
                }
                // ---- 便签场景 ----
                NoteAction::OpenSceneManager => {
                    self.scene_manage_open = true;
                }
                NoteAction::OpenScene(idx) => {
                    if let Some(group) = self.scenes.groups.get(idx) {
                        let items = group.items.clone();
                        // 先记录哪些便签原本可见：可见视口要用 ViewportCommand 显式移动，
                        // 因为 show_viewport_immediate 的 builder.with_position 只对新建视口生效。
                        let was_visible: Vec<String> = self
                            .notes
                            .iter()
                            .filter(|n| !n.hidden && items.iter().any(|it| it.id == n.id))
                            .map(|n| n.id.clone())
                            .collect();
                        let restored = crate::scene::apply(&mut self.notes, &items);
                        if restored > 0 {
                            // 对原本可见的便签立即下发位置/尺寸命令（隐藏的下一帧新建视口时
                            // 由 needs_geometry 带出，无需命令）。
                            for id in &was_visible {
                                if let Some(n) = self.note_mut(id) {
                                    let vid = ViewportId::from_hash_of(id.as_str());
                                    ctx.send_viewport_cmd_to(
                                        vid,
                                        ViewportCommand::OuterPosition(Pos2::new(n.pos[0], n.pos[1])),
                                    );
                                    ctx.send_viewport_cmd_to(
                                        vid,
                                        ViewportCommand::InnerSize(Vec2::new(n.size[0], n.size[1])),
                                    );
                                }
                            }
                            self.wake_front = true;
                            self.mark_dirty();
                        }
                    }
                }
                NoteAction::SaveScene(_idx) => {
                    // 勾选状态由管理窗口直接写入 scenes.groups[..].items，
                    // 这里统一写盘 + 重建托盘菜单。
                    self.store.save_scenes(&self.scenes);
                    self.rebuild_tray_menu();
                }
                NoteAction::ClearScene(idx) => {
                    if let Some(group) = self.scenes.groups.get_mut(idx) {
                        group.items.clear();
                        group.name.clear();
                    }
                    self.store.save_scenes(&self.scenes);
                    self.rebuild_tray_menu();
                }
                NoteAction::RenameScene(idx, name) => {
                    if let Some(group) = self.scenes.groups.get_mut(idx) {
                        group.name = name;
                    }
                    self.store.save_scenes(&self.scenes);
                    self.rebuild_tray_menu();
                }
                NoteAction::ShowNote(id) => {
                    if let Some(n) = self.note_mut(&id) {
                        n.hidden = false;
                        n.needs_geometry = true;
                        n.mode = Mode::Display;
                        self.wake_front = true;
                        self.mark_dirty();
                    }
                }
                NoteAction::ToggleNoteInScene(id, idx) => {
                    // 先取快照再放开 notes 借用，避免与 scenes.groups 的可变借用冲突。
                    let item = self.notes.iter().find(|n| n.id == id)
                        .map(crate::scene::SceneItem::from_note);
                    if let Some(item) = item {
                        self.scenes.ensure_groups(crate::scene::MAX_SCENE_GROUPS);
                        if let Some(group) = self.scenes.groups.get_mut(idx) {
                            if crate::scene::toggle_item_in_group(group, &item) {
                                self.store.save_scenes(&self.scenes);
                                self.rebuild_tray_menu();
                            }
                        }
                    }
                }
                NoteAction::Quit => {
                    self.store.save(&self.notes);
                    std::process::exit(0);
                }
            }
        }
    }

    /// 用当前 notes / scenes 重建托盘菜单（便签列表或场景变化后调用）。
    /// 重建会换掉菜单项对象，需同步 autostart_item 句柄与勾选状态。
    fn rebuild_tray_menu(&mut self) {
        let (menu, auto_item) = build_tray_menu(
            self.autostart,
            &self.scenes,
            &self.notes,
            self.trash.len(),
        );
        self.tray.set_menu(Some(Box::new(menu)));
        // 语言切换也会调用本方法：托盘提示必须随语言同步更新，
        // 否则英文界面下悬停托盘仍显示中文「SliPin - 桌面便签」。
        let _ = self.tray.set_tooltip(Some(crate::i18n::t("SliPin - 桌面便签")));
        self.autostart_item = auto_item;
    }
}

impl eframe::App for StickyApp {
    /// 清屏色全透明：配合便签视口的 with_transparent(true)，
    /// 让顶部 30px 工具条带与黄块圆角外露出桌面（否则 eframe 默认深灰底会填满窗口）。
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    /// 非 UI 逻辑：每次绘制前、以及根视口隐藏时都会被调用。
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut Frame) {
        // 根视口是隐藏的调度中心：强制保持 UI 运行，才能持续创建/更新便签视口。
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::RequestPaintWhileHidden);
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Visible(false));

        // 1) 托盘菜单事件
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            let id = ev.id.as_ref();
            match id {
                "new" => self.pending.push(NoteAction::New),
                "show_all" => {
                    self.pending.push(NoteAction::ShowAll);
                    self.wake_front = true;
                }
                "hide_all" => self.pending.push(NoteAction::HideAll),
                "autostart" => self
                    .pending
                    .push(NoteAction::Autostart(!self.autostart)),
                "scene:manage" => self.pending.push(NoteAction::OpenSceneManager),
                "trash" => self.pending.push(NoteAction::OpenTrash),
                "quit" => self.pending.push(NoteAction::Quit),
                _ => {
                    // 动态 id：scene:open:N / note:show:<id>
                    if let Some(rest) = id.strip_prefix("scene:open:") {
                        if let Ok(idx) = rest.parse::<usize>() {
                            self.pending.push(NoteAction::OpenScene(idx));
                            self.wake_front = true;
                        }
                    } else if let Some(note_id) = id.strip_prefix("note:show:") {
                        self.pending.push(NoteAction::ShowNote(note_id.to_owned()));
                        self.wake_front = true;
                    }
                }
            }
        }

        // 2) 左键托盘 = 显示全部并前置
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                self.pending.push(NoteAction::ShowAll);
                self.wake_front = true;
            }
        }

        // 3) 第二个实例启动时置位的命名事件
        if win32::poll_wake_event(self.wake_event) {
            self.pending.push(NoteAction::ShowAll);
            self.wake_front = true;
        }

        // 3b) 全局热键 Ctrl+Alt+N：新建便签
        if win32::poll_hotkey_new(self.hotkey_new) {
            self.pending.push(NoteAction::New);
            self.wake_front = true;
        }

        // 3b-2) 全局热键 Ctrl+Alt+1~4：打开对应便签场景。
        for i in 0..4 {
            if win32::poll_hotkey_new(self.scene_hotkeys[i]) {
                self.pending.push(NoteAction::OpenScene(i));
                self.wake_front = true;
            }
        }

        // 3b-3) 双击指定修饰键临时把已钉便签提到顶层；退回键恢复桌面原底层位置与原坐标。
        // 无已钉便签时忽略提起事件，避免事件滞后留到重新钉住后变成"假置顶"。
        let raise = win32::poll_hotkey_new(self.peek_events.0);
        let escape = win32::poll_hotkey_new(self.peek_events.1);
        if escape {
            self.exit_peek(ctx);
        } else if raise && self.notes.iter().any(|n| n.locked && !n.hidden) {
            self.enter_peek();
        }

        // 3c) 全局左键「刚按下」沿同时驱动两件事：菜单 click-outside 与编辑态窗外退出。
        // immediate viewport 收不到发生在别的窗口的点击，只能全局轮询；
        // 共用同一次边沿采样，避免互相吃掉事件。
        let left_click = win32::left_click_edge();
        let (popup_mapped, over_popup) = win32::popup_state();
        if left_click && (!popup_mapped || !over_popup) {
            // 菜单窗口已映射时，点菜单窗口之外（编辑窗口 / 桌面 / 其它程序）立即关掉菜单。
            // 刚打开尚未映射时跳过，避免「打开瞬间自关」；此时仍允许编辑态点窗外退出。
            if popup_mapped && (self.menu_target.is_some() || self.gear_menu_target.is_some()) {
                self.dismiss_menus(ctx);
            }
            // 编辑态退出：只有「在便签窗口之外单击」才结束编辑并保存；
            // 点便签窗口（含正在编辑的那张）只关菜单，不收掉编辑态。
            if !self.finder_open {
                let over_any_note = self.notes.iter().any(|n| {
                    !n.hidden && win32::cursor_in_window(win32::find_window(&n.window_title()))
                });
                if !over_any_note {
                    for n in &self.notes {
                        if !n.hidden && n.mode == crate::note::Mode::Editor {
                            self.pending.push(NoteAction::FinishEdit(n.id.clone()));
                        }
                    }
                }
            }
        }

        let actions = std::mem::take(&mut self.pending);
        self.apply_actions(actions, ctx);

        // 4) 低频守护：同步原生窗口样式，并在被 Win+D 隐藏时静默恢复。
        let now = Instant::now();
        if now.duration_since(self.last_guard) >= GUARD_INTERVAL {
            self.last_guard = now;
            for (i, n) in self.notes.iter_mut().enumerate() {
                if n.hidden {
                    continue;
                }
                let hwnd = win32::find_window(&n.window_title());
                if hwnd != 0 {
                    win32::sync_window(hwnd, self.defview, n.locked, n.topmost, self.peek_raised);
                    // 自愈：窗口被系统/拖动摆到屏幕外时，静默拉回可见区。
                    if win32::offscreen(hwnd) {
                        let p = win32::safe_pos(i);
                        n.pos = p;
                        ctx.send_viewport_cmd_to(
                            ViewportId::from_hash_of(&n.id),
                            ViewportCommand::OuterPosition(Pos2::new(p[0], p[1])),
                        );
                    }
                }
            }
            if self.wake_front {
                if let Some(n) = self.notes.iter().find(|n| !n.hidden) {
                    let hwnd = win32::find_window(&n.window_title());
                    if hwnd != 0 {
                        win32::bring_to_front(hwnd);
                    }
                }
                self.wake_front = false;
            }
        }

        // 5) 提醒检查：统一由行内 `@时间` 触发，到期弹一次托盘通知。
        let current = note::now_sec();
        for n in &self.notes {
            for item in crate::reminder::parse_inline_reminders(n.text(), current) {
                if current >= item.due {
                    let key = (n.id.clone(), item.due, item.line);
                    if !self.fired_reminders.contains(&key) {
                        self.fired_reminders.insert(key);
                        let title = crate::i18n::fmt("便签提醒：{}", &[&n.title]);
                        win32::show_tray_notification(&title, &item.text);
                    }
                }
            }
        }

        // 5b) 上限提示到期自动收起（无需用户关闭）。
        if let Some(until) = self.limit_notice_until {
            if now >= until {
                self.limit_notice_until = None;
            }
        }
        // 5c) 删除确认提示与待确认状态到期自动收起。
        if let Some(until) = self.delete_notice_until {
            if now >= until {
                self.delete_notice_until = None;
                self.delete_toast_pos = None;
                self.pending_delete = None;
            }
        }
        // 5d) 回收站过期扫描：运行中每 2 小时清理一次 7 天前的条目。
        if now.duration_since(self.last_trash_sweep) >= TRASH_SWEEP_INTERVAL {
            self.last_trash_sweep = now;
            if self.store.purge_expired_trash() > 0 {
                self.trash = self.store.load_trash();
                if let Some(st) = &mut self.trash_view {
                    st.retain(&self.trash);
                }
                self.rebuild_tray_menu();
            }
        }

        // 6) 防抖保存
        if self.dirty && now.duration_since(self.last_edit) >= SAVE_DEBOUNCE {
            self.store.save(&self.notes);
            self.dirty = false;
        }

        ctx.request_repaint_after(TICK);
    }

    /// 根视口的 UI：不画任何东西，只负责调度每张便签的独立视口。
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut Frame) {
        let ctx = ui.ctx().clone();
        ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);

        let total = self.notes.len();
        let icon = self.icon.clone();
        let font_scale = self.font_scale_pct as f32 / 100.0;
        let auto_height_enabled = !self.zoom_auto_height_locked;
        let mut actions: Vec<NoteAction> = Vec::new();

        // 提示只画一次：跟第一张可见便签的视口走，避免每张便签都弹一个。
        // Instant 是 Copy，先取值再借用 note，避开借用冲突。
        let limit_notice = self.limit_notice_until;
        let mut notice_drawn = false;
        for i in 0..total {
            if self.notes[i].hidden {
                continue;
            }
            let builder = viewport_builder(&self.notes[i], &icon);
            // 几何只在首帧下发一次，避免拖动反馈循环。
            self.notes[i].needs_geometry = false;

            let note = &mut self.notes[i];
            // 每帧自愈顶部黑线：winit 异步应用置顶/锁定的 Z 序后会破坏顶部裁剪区，
            // 400ms 守护线程太慢、且靠 *_changed 检测会漏判时序。这里每帧读回自检，
            // 丢了就补裁——覆盖"winit 刚改完、region 刚被弄坏"的那一帧。
            win32::heal_top_line(win32::find_window(&note.window_title()));
            let vid = ViewportId::from_hash_of(&note.id);
            let show_limit_notice = !notice_drawn && limit_notice.is_some();
            let mut one = ctx.show_viewport_immediate(vid, builder, |vui, _class| {
                let mut a = Vec::new();
                ui::note_view::render_note(vui, note, i, total, font_scale, auto_height_enabled, &mut a);
                if show_limit_notice {
                    egui::Window::new("notice")
                        .title_bar(false)
                        .resizable(false)
                        .collapsible(false)
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .frame(
                            egui::Frame::NONE
                                .fill(egui::Color32::from_rgb(255, 250, 232))
                                .corner_radius(egui::CornerRadius::same(10))
                                .inner_margin(egui::Margin::symmetric(28, 16)),
                        )
                        .show(vui.ctx(), |ui| {
                            ui.colored_label(
                                egui::Color32::from_rgb(120, 86, 20),
                                RichText::new("Less is more.").size(18.0).strong(),
                            );
                        });
                }
                a
            });
            actions.append(&mut one);
            if show_limit_notice {
                notice_drawn = true;
            }
        }

        // 独立右键菜单视口：菜单画在单独窗口里，尺寸固定足够大，
        // 不受便签窗口大小限制（小窗口里 egui 菜单会被 OS 裁掉）。
        let menu_vid = ViewportId::from_hash_of(("slipin_context_menu", self.menu_seq));
        if let Some((target_id, mouse)) = self.menu_target.clone() {
            if let Some(idx) = self.notes.iter().position(|n| n.id == target_id) {
                // 菜单位置 clamp 进虚拟屏，避免在最右/最下边缘时菜单跑出屏幕。
                // 编辑态多了「复制/剪切/粘贴/全选」四项，菜单更高，按模式预留高度；
                // 实际高度仍由下方 content_h 动态收紧，不留大片空白画布。
                let [sx, sy, sw, sh] = win32::virtual_screen();
                let est_h = if self.notes[idx].mode == crate::note::Mode::Editor {
                    620.0
                } else {
                    460.0
                };
                let mx = mouse[0].min(sx + sw - 350.0).max(sx);
                let my = mouse[1].min(sy + sh - est_h).max(sy);
                let builder = ViewportBuilder::default()
                    .with_title(crate::i18n::t("菜单"))
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_transparent(true)
                    .with_active(true)
                    .with_taskbar(false)
                    .with_window_level(WindowLevel::AlwaysOnTop)
                    .with_position(Pos2::new(mx, my))
                    .with_inner_size(Vec2::new(340.0, est_h));

                let mut menu_open = true; // ui.close() / ESC / 点空白 会把它置 false
                let note = &mut self.notes[idx];
                let actions_for_menu = &mut actions;
                ctx.show_viewport_immediate(menu_vid, builder, |vui, _class| {
                    // ESC 退出菜单。
                    if vui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        menu_open = false;
                    }
                    // 点菜单视口内的空白处（菜单项之外）退出。
                    // 用 interact 而非 allocate_rect：后者会推进 cursor，使同一视口内
                    // 后续 Window::show 的可用区域退化成零高度。
                    let full = vui.available_rect_before_wrap();
                    let backdrop = vui.interact(
                        full,
                        egui::Id::unique("slipin_menu_backdrop"),
                        egui::Sense::click(),
                    );
                    if backdrop.clicked() {
                        menu_open = false;
                    }
                    // 菜单本体：白底直接作为 Window 的 frame fill，与内容同层绘制。
                    // 曾把白底画在 vui.painter() 上，结果盖住了随后 Window 的内容，
                    // 导致菜单偶发只剩空白画布。
                    // Window id 带 menu_seq：每次打开菜单都是全新的 Area / 淡出动画状态。
                    // 固定 id 时，上一次「关闭」留下的 animation_manager 值会让编辑态首帧
                    // opacity=0（predicted_dt=0 时不会自恢复），Window::show 提前返回，
                    // 只画出空白视口。
                    let win = egui::Window::new(format!("context_menu_{}", self.menu_seq))
                        .title_bar(false)
                        .resizable(false)
                        .collapsible(false)
                        // 白卡必须铺满 340px 视口：若宽度随内容收缩，右侧会露出一条
                        // 透明/灰底竖条（340 - 内容宽 - 左右内边距）。
                        .min_width(324.0)
                        .anchor(egui::Align2::LEFT_TOP, Vec2::ZERO)
                        // 全局关掉 button_frame 后按钮不再自带 margin，文字会紧贴视口
                        // 左边缘（截图里"编辑内容…"出界）。这里给菜单内容整体补一圈
                        // 内边距，文字/分隔线就回到白底内部。
                        .frame(
                            egui::Frame::NONE
                                .fill(egui::Color32::WHITE)
                                .corner_radius(egui::CornerRadius::same(8))
                                .inner_margin(egui::Margin::symmetric(8, 6)),
                        )
                        .open(&mut menu_open);
                    // 按菜单实际内容高度收紧视口，消除多余空白画布。
                    let mut content_h = 0.0_f32;
                    let actions_before = actions_for_menu.len();
                    win.show(vui.ctx(), |ui| {
                        ui::menu::show(ui, note, idx, total, &self.scenes, actions_for_menu);
                        content_h = ui.min_rect().height();
                    });
                    // 菜单项通过 ui.close() 关窗口在 immediate viewport 里不可靠，
                    // 有动作产生就显式关掉，避免菜单留在屏幕上。
                    if actions_for_menu.len() > actions_before {
                        menu_open = false;
                    }
                    if content_h > 0.0 {
                        // min_rect().height() 只含菜单内容，不含 Window frame 的
                        // inner_margin(symmetric(8,6)) 上下各 6px；漏算会让最后一行
                        // 「退出 SliPin」被裁在窗口外。补齐 6*2 再留 4px 呼吸。
                        let target = content_h.ceil() + 6.0 * 2.0 + 4.0;
                        let cur = vui.ctx().input(|i| {
                            i.viewport().inner_rect.map(|r| r.height()).unwrap_or(0.0)
                        });
                        if (cur - target).abs() > 3.0 {
                            vui.ctx().send_viewport_cmd(egui::ViewportCommand::InnerSize(
                                Vec2::new(340.0, target),
                            ));
                        }
                    }
                });
                // 点了菜单项 / ESC / 点空白 → 关菜单：清空状态并显式关视口，
                // 避免 immediate viewport 残留最后一帧的画布。
                if !menu_open {
                    self.menu_target = None;
                    ctx.send_viewport_cmd_to(menu_vid, egui::ViewportCommand::Close);
                }
            } else {
                // 目标便签已不存在。
                self.menu_target = None;
                ctx.send_viewport_cmd_to(menu_vid, egui::ViewportCommand::Close);
            }
        }

        // 独立齿轮菜单视口：和右键菜单同一套机制。齿轮菜单原先是便签工具条里的
        // MenuButton 弹层，会被小窗口边界裁掉（只剩顶部一条），菜单项点不到。
        let mut open_lang_at: Option<[f32; 2]> = None;
        if let Some((target_id, mouse)) = self.gear_menu_target.clone() {
            if self.notes.iter().any(|n| n.id == target_id) {
                let [sx, sy, sw, sh] = win32::virtual_screen();
                let mx = mouse[0].min(sx + sw - 230.0).max(sx);
                let my = mouse[1].min(sy + sh - 140.0).max(sy);
                let builder = ViewportBuilder::default()
                    .with_title(crate::i18n::t("设置菜单"))
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_transparent(true)
                    .with_active(true)
                    .with_taskbar(false)
                    .with_window_level(WindowLevel::AlwaysOnTop)
                    .with_position(Pos2::new(mx, my))
                    .with_inner_size(Vec2::new(220.0, 96.0));

                let mut gear_open = true;
                let vid = ViewportId::from_hash_of("slipin_gear_menu");
                let mut gear_actions: Vec<NoteAction> = Vec::new();
                ctx.show_viewport_immediate(vid, builder, |vui, _class| {
                    let vctx = vui.ctx().clone();
                    if vctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                        gear_open = false;
                    }
                    // 点菜单视口内的空白处（菜单项之外）退出。
                    let full = vui.available_rect_before_wrap();
                    let backdrop = vui.interact(
                        full,
                        egui::Id::unique("slipin_gear_backdrop"),
                        egui::Sense::click(),
                    );
                    if backdrop.clicked() {
                        gear_open = false;
                    }
                    // 点菜单项后要关菜单：用局部 close 标志，避开 .open(&mut gear_open)
                    // 与闭包内写 gear_open 的双重可变借用。
                    let mut close = false;
                    let mut content_h = 0.0_f32;
                    // 白底放在 Window frame 内，与内容同层绘制（根层白底会盖住菜单内容）。
                    egui::Window::new(format!("gear_menu_{}", self.menu_seq))
                        .title_bar(false)
                        .resizable(false)
                        .collapsible(false)
                        .anchor(egui::Align2::LEFT_TOP, Vec2::ZERO)
                        .frame(
                            egui::Frame::NONE
                                .fill(egui::Color32::WHITE)
                                .corner_radius(egui::CornerRadius::same(8))
                                .inner_margin(egui::Margin::symmetric(8, 6)),
                        )
                        .show(&vctx, |ui| {
                            // 整行等宽命中区：短标签（语言 / 关于…）若只贴合文字宽度，
                            // 点行内右侧空白会没反应，与标准菜单习惯不符。
                            let row = |ui: &mut egui::Ui, label: &'static str| {
                                ui.add_sized(
                                    [204.0, 24.0],
                                    egui::Button::new(crate::i18n::t(label)),
                                )
                            };
                            if row(ui, "便签设置…").clicked() {
                                gear_actions.push(NoteAction::OpenSettings(target_id.clone()));
                                close = true;
                            }
                            if row(ui, "快捷键设置…").clicked() {
                                gear_actions.push(NoteAction::OpenShortcuts);
                                close = true;
                            }
                            if row(ui, "语言").clicked() {
                                open_lang_at = Some([mx, my]);
                                close = true;
                            }
                            ui.separator();
                            if row(ui, "使用说明…").clicked() {
                                gear_actions.push(NoteAction::OpenHelp);
                                close = true;
                            }
                            if row(ui, "关于…").clicked() {
                                gear_actions.push(NoteAction::OpenAbout);
                                close = true;
                            }
                            content_h = ui.min_rect().height();
                        });
                    // 视口高度贴合菜单内容，消除底部空白画布（右键菜单同款做法）。
                    if content_h > 0.0 {
                        // min_rect() 不含 Window frame 的 inner_margin(symmetric(8,6))，
                        // 补回上下各 6px 再留 4px 呼吸，避免最后一行被裁。
                        let target = content_h.ceil() + 6.0 * 2.0 + 4.0;
                        let cur = vctx.input(|i| {
                            i.viewport().inner_rect.map(|r| r.height()).unwrap_or(0.0)
                        });
                        if (cur - target).abs() > 3.0 {
                            vctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(
                                Vec2::new(220.0, target),
                            ));
                        }
                    }
                    if close {
                        gear_open = false;
                    }
                });
                actions.append(&mut gear_actions);
                if let Some(pos) = open_lang_at {
                    self.lang_menu_pos = Some(pos);
                }
                if !gear_open {
                    self.gear_menu_target = None;
                    ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Close);
                }
            } else {
                self.gear_menu_target = None;
                ctx.send_viewport_cmd_to(
                    ViewportId::from_hash_of("slipin_gear_menu"),
                    egui::ViewportCommand::Close,
                );
            }
        }

        // 独立语言子菜单视口：紧接齿轮菜单右侧展开，沿用「高亮 + 行尾矢量勾」选中态。
        if let Some(pos) = self.lang_menu_pos {
            let vid = ViewportId::from_hash_of("slipin_lang_menu");
            let [sx, sy, sw, sh] = win32::virtual_screen();
            let lx = (pos[0] + 220.0).min(sx + sw - 212.0).max(sx);
            let ly = pos[1].min(sy + sh - 100.0).max(sy);
            let builder = ViewportBuilder::default()
                .with_title(crate::i18n::t("语言"))
                .with_decorations(false)
                .with_resizable(false)
                .with_transparent(true)
                .with_active(true)
                .with_taskbar(false)
                .with_window_level(WindowLevel::AlwaysOnTop)
                .with_position(Pos2::new(lx, ly))
                .with_inner_size(Vec2::new(212.0, 88.0));

            let mut lang_open = true;
            let mut picked: Option<crate::i18n::Lang> = None;
            ctx.show_viewport_immediate(vid, builder, |vui, _class| {
                let vctx = vui.ctx().clone();
                if vctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    lang_open = false;
                }
                let full = vui.available_rect_before_wrap();
                let backdrop = vui.interact(
                    full,
                    egui::Id::unique("slipin_lang_backdrop"),
                    egui::Sense::click(),
                );
                if backdrop.clicked() {
                    lang_open = false;
                }
                let mut content_h = 0.0_f32;
                egui::Window::new(format!("lang_menu_{}", self.menu_seq))
                    .title_bar(false)
                    .resizable(false)
                    .collapsible(false)
                    .anchor(egui::Align2::LEFT_TOP, Vec2::ZERO)
                    .frame(
                        egui::Frame::NONE
                            .fill(egui::Color32::WHITE)
                            .corner_radius(egui::CornerRadius::same(8))
                            .inner_margin(egui::Margin::symmetric(8, 6)),
                    )
                    .show(&vctx, |ui| {
                        ui.set_min_width(180.0);
                        for lang in [crate::i18n::Lang::ZhCn, crate::i18n::Lang::En] {
                            if crate::ui::menu::checked_menu_row(
                                ui,
                                lang.native_name(),
                                crate::i18n::current() == lang,
                                true,
                            ).clicked() {
                                picked = Some(lang);
                                lang_open = false;
                            }
                        }
                        content_h = ui.min_rect().height();
                    });
                if content_h > 0.0 {
                    let target = content_h.ceil() + 6.0 * 2.0 + 4.0;
                    let cur = vctx.input(|i| {
                        i.viewport().inner_rect.map(|r| r.height()).unwrap_or(0.0)
                    });
                    if (cur - target).abs() > 3.0 {
                        vctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(
                            Vec2::new(212.0, target),
                        ));
                    }
                }
            });
            if let Some(lang) = picked {
                crate::i18n::set(lang);
                self.defaults.language = lang.code().to_owned();
                self.store.save_defaults(&self.defaults);
                apply_language_fonts(&ctx);
                self.rebuild_tray_menu();
                ctx.request_repaint();
            }
            if !lang_open {
                self.lang_menu_pos = None;
                ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Close);
            }
        }

        // 快捷键改绑后写盘（dirty 标志在 hotkeys 里置位，读一次即清）。
        if crate::ui::hotkeys::take_rebind_dirty(&ctx) {
            let kb = crate::ui::hotkeys::current_bindings(&ctx);
            self.store.save_keybindings(&kb);
            win32::set_peek_config(
                &kb.peek.double_key,
                kb.peek.window_ms,
                &kb.peek.restore_key,
            );
        }

        // ---- 独立对话框视口：设置 / 快捷键 / 关于 / 搜索 ----
        // egui::Window::show(ctx, …) 只会画在「当前视口」上；这里几个窗口原先都在
        // 根视口的 ui() 里画，而根视口是 1x1、定位在屏幕外、每帧 Visible(false) 的
        // 隐藏调度中心，窗口画上去永远看不见——点齿轮菜单项后状态变了却没反应，
        // 表现就是「二级菜单点不进去」。右键菜单当初也是这个原因改到独立视口。
        // 这里统一用一个可见的独立视口承载这些窗口，和便签/右键菜单同一套机制。
        let rebind_open = crate::ui::hotkeys::settings_window_open(&ctx);
        let any_dialog = self.finder_open
            || self.settings_target.is_some()
            || self.about_open
            || self.help_open
            || self.scene_manage_open
            || self.custom_reminder.is_some()
            || rebind_open;
        let dialog_vid = ViewportId::from_hash_of("slipin_dialog");
        if any_dialog {
            let [sx, sy, sw, sh] = win32::virtual_screen();
            // 视口尺寸贴合当前打开的对话框，不再固定 900×720——大视口会露出
            // 一大片无用画布（尤其只开「关于」时窗口只有 320 宽，四周全是空白）。
            // 一次通常只开一个对话框；多个同开时取各尺寸最大值。
            let mut dw = 0.0_f32;
            let mut dh = 0.0_f32;
            if self.about_open {
                dw = dw.max(360.0);
                dh = dh.max(300.0);
            }
            if self.help_open {
                dw = dw.max(580.0);
                dh = dh.max(660.0);
            }
            if self.settings_target.is_some() {
                dw = dw.max(420.0);
                dh = dh.max(500.0);
            }
            if rebind_open {
                dw = dw.max(480.0);
                dh = dh.max(560.0);
            }
            if self.finder_open {
                dw = dw.max(440.0);
                dh = dh.max(360.0);
            }
            if self.scene_manage_open {
                dw = dw.max(460.0);
                dh = dh.max(560.0);
            }
            if self.custom_reminder.is_some() {
                dw = dw.max(320.0);
                dh = dh.max(360.0);
            }
            if dw <= 0.0 {
                dw = 400.0;
                dh = 300.0;
            }
            let builder = ViewportBuilder::default()
                .with_title(crate::i18n::t("SliPin 设置"))
                .with_decorations(false)
                .with_resizable(false)
                .with_transparent(true)
                .with_active(true)
                .with_taskbar(false)
                .with_window_level(WindowLevel::AlwaysOnTop)
                .with_position(Pos2::new(sx + (sw - dw) / 2.0, sy + (sh - dh) / 2.0))
                .with_inner_size(Vec2::new(dw, dh));

            // 闭包里只改这些本地副本 + notes 的可变借用，避免与 self 其它字段重叠借用。
            let mut finder_open = self.finder_open;
            let mut finder_query = self.finder_query.clone();
            let mut about_open = self.about_open;
            let mut help_open = self.help_open;
            let mut scene_manage_open = self.scene_manage_open;
            let mut custom_reminder = self.custom_reminder.clone();
            let mut settings_target = self.settings_target.clone();
            let notes = &mut self.notes;
            let scenes = &mut self.scenes;

            let mut dialog_actions = ctx.show_viewport_immediate(dialog_vid, builder, |vui, _class| {
                let mut a: Vec<NoteAction> = Vec::new();
                let vctx = vui.ctx();

                // 收集当前打开的对话框窗口实际矩形，末尾回写视口尺寸使其贴合窗口，
                // 消除窗口四周多余的无用画布（与右键菜单/齿轮菜单同款做法）。
                let mut bounds: Option<egui::Rect> = None;

                // 「快捷键设置」窗口（状态在 ctx data 里，由 hotkeys 管理）。
                let (_close, shortcut_rect) = crate::ui::hotkeys::show_settings_window(vctx);
                if let Some(r) = shortcut_rect {
                    bounds = Some(bounds.map_or(r, |b| b.union(r)));
                }

                // 便签中心（搜索）窗口
                if finder_open {
                    let mut close = false;
                    let mut result_clicked = false;
                    let resp = egui::Window::new(crate::i18n::t("便签中心 · 搜索"))
                        .resizable(true)
                        .frame(ui::dialog_window_frame(vctx))
                        .title_frame(ui::dialog_title_frame(vctx))
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .default_size([420.0, 320.0])
                        .open(&mut finder_open)
                        .show(vctx, |w| {
                            w.label(crate::i18n::t("在所有便签中查找内容"));
                            let q = w.text_edit_singleline(&mut finder_query);
                            if w.input(|i| i.key_pressed(egui::Key::Escape)) {
                                close = true;
                            }
                            let _ = q;
                            let needle = finder_query.to_lowercase();
                            for n in notes.iter() {
                                let hit = needle.is_empty()
                                    || n.text.to_lowercase().contains(&needle)
                                    || n.title.to_lowercase().contains(&needle);
                                if !hit { continue; }
                                w.separator();
                                let preview: String = n.text.lines().take(3).collect::<Vec<_>>().join(" | ");
                                let title = n.title.clone();
                                let clicked = w.link(RichText::new(&title).strong()).clicked();
                                w.label(RichText::new(preview).small().weak());
                                if clicked {
                                    a.push(NoteAction::ShowNote(n.id.clone()));
                                    result_clicked = true;
                                }
                            }
                        });
                    if let Some(r) = resp.map(|r| r.response.rect) {
                        bounds = Some(bounds.map_or(r, |b| b.union(r)));
                    }
                    if close || result_clicked { finder_open = false; }
                }

                // 「便签设置」面板。
                if let Some(id) = settings_target.clone() {
                    if let Some(idx) = notes.iter().position(|n| n.id == id) {
                        let mut open = true;
                        let note = &mut notes[idx];
                        let resp = egui::Window::new(crate::i18n::t("便签设置"))
                            .id(egui::Id::unique(("ds_note_settings", id.as_str())))
                            .resizable(false)
                            .collapsible(false)
                            .frame(ui::dialog_window_frame(vctx))
                            .title_frame(ui::dialog_title_frame(vctx))
                            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                            .auto_sized()
                            .open(&mut open)
                            .show(vctx, |w| {
                                crate::ui::settings_view::show(w, note, &mut a);
                            });
                        if let Some(r) = resp.map(|r| r.response.rect) {
                            bounds = Some(bounds.map_or(r, |b| b.union(r)));
                        }
                        // ×（或窗口关闭）后本地 open 变 false，同步清空目标。
                        if !open { settings_target = None; }
                    } else {
                        settings_target = None;
                    }
                }

                // 「关于」窗口（B · 居中极简式）。
                if about_open {
                    let mut close_about = false;
                    let resp = egui::Window::new(crate::i18n::t("关于 SliPin"))
                        .resizable(false)
                        .collapsible(false)
                        .frame(ui::dialog_window_frame(vctx))
                        .title_frame(ui::dialog_title_frame(vctx))
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .default_size([360.0, 300.0])
                        .open(&mut about_open)
                        .show(vctx, |w| {
                            close_about = crate::ui::about_view::show(w, &mut a);
                        });
                    if close_about {
                        about_open = false;
                    }
                    if let Some(r) = resp.map(|r| r.response.rect) {
                        bounds = Some(bounds.map_or(r, |b| b.union(r)));
                    }
                }

                // 「自定义提醒」窗口：完整日期时间选择器。
                if let Some(ref mut st) = custom_reminder {
                    let mut custom_open = true;
                    let mut close_custom = false;
                    let resp = egui::Window::new(crate::i18n::t("自定义提醒"))
                        .resizable(false)
                        .collapsible(false)
                        .frame(ui::dialog_window_frame(vctx))
                        .title_frame(ui::dialog_title_frame(vctx))
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .default_width(296.0)
                        .max_width(320.0)
                        .open(&mut custom_open)
                        .show(vctx, |w| {
                            if ui::reminder_view::show(w, st, &mut a) {
                                close_custom = true;
                            }
                        });
                    if close_custom {
                        custom_open = false;
                    }
                    if !custom_open {
                        custom_reminder = None;
                    }
                    if let Some(r) = resp.map(|r| r.response.rect) {
                        bounds = Some(bounds.map_or(r, |b| b.union(r)));
                    }
                }

                // 「使用说明」窗口：编译期内嵌的中英双语 Markdown，随语言切换。
                if help_open {
                    let resp = egui::Window::new(crate::i18n::t("使用说明"))
                        .resizable(false)
                        .collapsible(false)
                        .frame(ui::dialog_window_frame(vctx))
                        .title_frame(ui::dialog_title_frame(vctx))
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .default_size([580.0, 660.0])
                        .open(&mut help_open)
                        .show(vctx, |w| {
                            crate::ui::help_view::show(w);
                        });
                    if let Some(r) = resp.map(|r| r.response.rect) {
                        bounds = Some(bounds.map_or(r, |b| b.union(r)));
                    }
                }

                // 「便签场景」管理窗口。
                if scene_manage_open {
                    let resp = egui::Window::new(crate::i18n::t("便签场景"))
                        .id(egui::Id::unique("slipin_scene_manager"))
                        .resizable(true)
                        .frame(ui::dialog_window_frame(vctx))
                        .title_frame(ui::dialog_title_frame(vctx))
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .default_size([440.0, 520.0])
                        .open(&mut scene_manage_open)
                        .show(vctx, |w| {
                            crate::ui::scene_view::show(w, scenes, notes, &mut a);
                        });
                    if let Some(r) = resp.map(|r| r.response.rect) {
                        bounds = Some(bounds.map_or(r, |b| b.union(r)));
                    }
                }

                // 视口尺寸贴合窗口实际矩形：窗口居中于视口，四周不再露出空白画布。
                // 多个同开时取并集；窗口尺寸变化（用户拖动 resize）后会自动重新贴合。
                if let Some(b) = bounds {
                    let target = b.size();
                    let cur = vctx.input(|i| {
                        i.viewport().inner_rect.map(|r| r.size()).unwrap_or(Vec2::ZERO)
                    });
                    if (cur - target).length() > 2.0 {
                        vctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(target));
                    }
                }

                a
            });
            actions.append(&mut dialog_actions);

            // 把本地副本写回 self。
            self.finder_open = finder_open;
            self.finder_query = finder_query;
            self.about_open = about_open;
            self.help_open = help_open;
            self.scene_manage_open = scene_manage_open;
            self.custom_reminder = custom_reminder;
            self.settings_target = settings_target;

            // 全部关闭后显式关视口，避免 immediate viewport 残留最后一帧画布。
            let still_open = self.finder_open
                || self.settings_target.is_some()
                || self.about_open
                || self.help_open
                || self.scene_manage_open
                || self.custom_reminder.is_some()
                || crate::ui::hotkeys::settings_window_open(&ctx);
            if !still_open {
                ctx.send_viewport_cmd_to(dialog_vid, ViewportCommand::Close);
            }
        }

        // 「提醒清单」独立视口：宽 300 固定、高度随内容自适应，
        // 贴靠触发便签外侧 12px 并避让所有可见便签，不再屏幕居中。
        let list_vid = ViewportId::from_hash_of("slipin_reminder_list");
        if let Some(mut st) = self.reminder_list.clone() {
            let screen = win32::virtual_screen();
            let anchor = self.notes.iter().find(|n| n.id == st.owner).map(|n| (n.pos, n.size));
            let est_h = crate::ui::reminder_view::estimate_list_height(&self.notes);
            let pos = anchor.map_or_else(
                || {
                    let [sx, sy, sw, sh] = screen;
                    [
                        sx + (sw - crate::ui::reminder_view::LIST_WIDTH) * 0.5,
                        sy + (sh - est_h) * 0.5,
                    ]
                },
                |(p, s)| crate::ui::reminder_view::list_position(
                    p, s, [crate::ui::reminder_view::LIST_WIDTH, est_h], &self.notes, screen,
                ),
            );
            if st.last_pos != Some(pos) {
                ctx.send_viewport_cmd_to(
                    list_vid,
                    ViewportCommand::OuterPosition(Pos2::new(pos[0], pos[1])),
                );
                st.last_pos = Some(pos);
            }
            let builder = ViewportBuilder::default()
                .with_title(crate::i18n::t("提醒清单"))
                .with_decorations(false)
                .with_resizable(false)
                .with_transparent(true)
                .with_active(true)
                .with_taskbar(false)
                .with_window_level(WindowLevel::AlwaysOnTop)
                .with_position(Pos2::new(pos[0], pos[1]))
                .with_inner_size(Vec2::new(crate::ui::reminder_view::LIST_WIDTH, est_h));

            let mut list_open = true;
            let mut final_h = est_h;
            let notes = &mut self.notes;
            let mut list_actions = ctx.show_viewport_immediate(list_vid, builder, |vui, _class| {
                let mut a: Vec<NoteAction> = Vec::new();
                let vctx = vui.ctx();
                if vui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    list_open = false;
                }
                let backdrop = vui.interact(
                    vui.available_rect_before_wrap(),
                    egui::Id::unique("slipin_reminder_list_backdrop"),
                    egui::Sense::click(),
                );
                if backdrop.clicked() {
                    list_open = false;
                }
                let mut content_h = 0.0_f32;
                let mut win_open = list_open;
                {
                    let win = egui::Window::new("reminder_list_panel")
                        .title_bar(false)
                        .resizable(false)
                        .collapsible(false)
                        .anchor(egui::Align2::LEFT_TOP, Vec2::ZERO)
                        .frame(
                            egui::Frame::NONE
                                .fill(egui::Color32::WHITE)
                                .corner_radius(egui::CornerRadius::same(10))
                                .inner_margin(egui::Margin::symmetric(
                                    crate::ui::reminder_view::LIST_MARGIN_X as i8,
                                    crate::ui::reminder_view::LIST_MARGIN_Y as i8,
                                )),
                        )
                        .open(&mut win_open);
                    let actions_before = a.len();
                    win.show(vctx, |ui| {
                        if crate::ui::reminder_view::show_list(ui, notes, &st, &mut a) {
                            list_open = false;
                        }
                        content_h = ui.min_rect().height();
                    });
                    if a.len() > actions_before {
                        list_open = false;
                    }
                }
                if content_h > 0.0 {
                    let target = (content_h
                        + crate::ui::reminder_view::LIST_MARGIN_Y * 2.0
                        + 4.0)
                        .ceil();
                    let cur = vctx
                        .input(|i| i.viewport().inner_rect.map(|r| r.height()).unwrap_or(0.0));
                    if (cur - target).abs() > 3.0 {
                        vctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
                            crate::ui::reminder_view::LIST_WIDTH,
                            target,
                        )));
                    }
                    final_h = target;
                }
                a
            });
            actions.append(&mut list_actions);
            if !list_open {
                self.reminder_list = None;
                ctx.send_viewport_cmd_to(list_vid, ViewportCommand::Close);
            } else {
                // 视口高度按内容收紧后，按真实高度重算贴靠位置（清单在锚点上方时尤其重要）。
                if (final_h - est_h).abs() > 3.0 {
                    if let Some((p, s)) = anchor {
                        let np = crate::ui::reminder_view::list_position(
                            p, s, [crate::ui::reminder_view::LIST_WIDTH, final_h], &self.notes, screen,
                        );
                        if st.last_pos != Some(np) {
                            ctx.send_viewport_cmd_to(
                                list_vid,
                                ViewportCommand::OuterPosition(Pos2::new(np[0], np[1])),
                            );
                            st.last_pos = Some(np);
                        }
                    }
                }
                self.reminder_list = Some(st);
            }
        }

        // 「回收站」独立视口：固定 340 宽、高度随条目自适应，
        // 贴靠第一张可见便签外侧并避让其它便签（与提醒清单同款贴靠算法）。
        let trash_vid = ViewportId::from_hash_of("slipin_trash");
        if let Some(mut st) = self.trash_view.clone() {
            let screen = win32::virtual_screen();
            let anchor = self.notes.iter().find(|n| !n.hidden).map(|n| (n.pos, n.size));
            let est_h = ui::trash_view::estimate_height(&self.trash);
            let pos = anchor.map_or_else(
                || {
                    let [sx, sy, sw, sh] = screen;
                    [
                        sx + (sw - ui::trash_view::TRASH_WIDTH) * 0.5,
                        sy + (sh - est_h) * 0.5,
                    ]
                },
                |(p, s)| crate::ui::reminder_view::list_position(
                    p, s, [ui::trash_view::TRASH_WIDTH, est_h], &self.notes, screen,
                ),
            );
            if st.last_pos != Some(pos) {
                ctx.send_viewport_cmd_to(
                    trash_vid,
                    ViewportCommand::OuterPosition(Pos2::new(pos[0], pos[1])),
                );
                st.last_pos = Some(pos);
            }
            let builder = ViewportBuilder::default()
                .with_title(crate::i18n::t("回收站"))
                .with_decorations(false)
                .with_resizable(false)
                .with_transparent(true)
                .with_active(true)
                .with_taskbar(false)
                .with_window_level(WindowLevel::AlwaysOnTop)
                .with_position(Pos2::new(pos[0], pos[1]))
                .with_inner_size(Vec2::new(ui::trash_view::TRASH_WIDTH, est_h));

            let mut trash_open = true;
            let mut final_h = est_h;
            let mut trash_actions = ctx.show_viewport_immediate(trash_vid, builder, |vui, _class| {
                let mut a: Vec<NoteAction> = Vec::new();
                let vctx = vui.ctx();
                if vui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    trash_open = false;
                }
                let backdrop = vui.interact(
                    vui.available_rect_before_wrap(),
                    egui::Id::unique("slipin_trash_backdrop"),
                    egui::Sense::click(),
                );
                if backdrop.clicked() {
                    trash_open = false;
                }
                let mut content_h = 0.0_f32;
                let mut win_open = trash_open;
                {
                    let win = egui::Window::new("trash_panel")
                        .title_bar(false)
                        .resizable(false)
                        .collapsible(false)
                        .anchor(egui::Align2::LEFT_TOP, Vec2::ZERO)
                        .frame(
                            egui::Frame::NONE
                                .fill(egui::Color32::WHITE)
                                .corner_radius(egui::CornerRadius::same(10))
                                .inner_margin(egui::Margin::symmetric(
                                    ui::trash_view::TRASH_MARGIN_X as i8,
                                    ui::trash_view::TRASH_MARGIN_Y as i8,
                                )),
                        )
                        .open(&mut win_open);
                    win.show(vctx, |ui| {
                        if ui::trash_view::show(ui, &self.trash, &mut st, &mut a) {
                            trash_open = false;
                        }
                        content_h = ui.min_rect().height();
                    });
                }
                if content_h > 0.0 {
                    let target = (content_h
                        + ui::trash_view::TRASH_MARGIN_Y * 2.0
                        + 4.0)
                        .ceil();
                    let cur = vctx
                        .input(|i| i.viewport().inner_rect.map(|r| r.height()).unwrap_or(0.0));
                    if (cur - target).abs() > 3.0 {
                        vctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
                            ui::trash_view::TRASH_WIDTH,
                            target,
                        )));
                    }
                    final_h = target;
                }
                a
            });
            actions.append(&mut trash_actions);
            if !trash_open {
                self.trash_view = None;
                ctx.send_viewport_cmd_to(trash_vid, ViewportCommand::Close);
            } else {
                if (final_h - est_h).abs() > 3.0 {
                    if let Some((p, s)) = anchor {
                        let np = crate::ui::reminder_view::list_position(
                            p, s,
                            [ui::trash_view::TRASH_WIDTH, final_h],
                            &self.notes, screen,
                        );
                        if st.last_pos != Some(np) {
                            ctx.send_viewport_cmd_to(
                                trash_vid,
                                ViewportCommand::OuterPosition(Pos2::new(np[0], np[1])),
                            );
                            st.last_pos = Some(np);
                        }
                    }
                }
                self.trash_view = Some(st);
            }
        }

        // 「删除确认 / 已移到回收站」独立提示视口：不随被删便签一起消失。
        let toast_vid = ViewportId::from_hash_of("slipin_delete_toast");
        if let Some(until) = self.delete_notice_until {
            let [sx, sy, sw, sh] = win32::virtual_screen();
            let anchor = self.delete_toast_pos.unwrap_or([sx + sw * 0.5 - 116.0, sy + sh * 0.5 - 26.0]);
            let px = anchor[0].clamp(sx + 8.0, sx + sw - 240.0);
            let py = anchor[1].clamp(sy + 8.0, sy + sh - 64.0);
            let builder = ViewportBuilder::default()
                .with_title(crate::i18n::t("提示"))
                .with_decorations(false)
                .with_resizable(false)
                .with_transparent(true)
                .with_active(true)
                .with_taskbar(false)
                .with_window_level(WindowLevel::AlwaysOnTop)
                .with_position(Pos2::new(px, py))
                .with_inner_size(Vec2::new(232.0, 52.0));

            let mut view_trash = false;
            let pending = self.pending_delete.is_some();
            let mut toast_actions = ctx.show_viewport_immediate(toast_vid, builder, |vui, _class| {
                let mut a = Vec::new();
                egui::Window::new("delete_toast_panel")
                    .title_bar(false)
                    .resizable(false)
                    .collapsible(false)
                    .anchor(egui::Align2::LEFT_TOP, Vec2::ZERO)
                    .frame(
                        egui::Frame::NONE
                            .fill(egui::Color32::from_rgb(255, 250, 232))
                            .corner_radius(egui::CornerRadius::same(10))
                            .inner_margin(egui::Margin::symmetric(14, 12)),
                    )
                    .show(vui.ctx(), |ui| {
                        if pending {
                            ui.colored_label(
                                egui::Color32::from_rgb(120, 86, 20),
                                RichText::new(crate::i18n::t("3 秒内再点一次删除以确认"))
                                    .size(14.0)
                                    .strong(),
                            );
                        } else {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(10.0, 0.0);
                                ui.colored_label(
                                    egui::Color32::from_rgb(120, 86, 20),
                                    RichText::new(crate::i18n::t("已移到回收站")).size(14.0).strong(),
                                );
                                if ui.small_button(crate::i18n::t("查看")).clicked() {
                                    view_trash = true;
                                }
                            });
                        }
                    });
                if view_trash {
                    a.push(NoteAction::OpenTrash);
                }
                a
            });
            actions.append(&mut toast_actions);
            if view_trash || Instant::now() >= until {
                self.delete_notice_until = None;
                self.delete_toast_pos = None;
                if view_trash {
                    self.pending_delete = None;
                }
                ctx.send_viewport_cmd_to(toast_vid, ViewportCommand::Close);
            }
        }

        self.apply_actions(actions, &ctx);
    }
}

/// 按当前语言重建 UI 主字体：中文微软雅黑，英文 Segoe UI（附中文兜底，避免中文正文变方块）。
/// 不打包字体文件，避免体积膨胀与授权问题；清空定义后需重新注册便签正文的命名字体族。
fn apply_language_fonts(ctx: &egui::Context) {
    use egui::{FontData, FontFamily, FontInsert, FontPriority, InsertFontFamily};

    ctx.set_fonts(egui::FontDefinitions::empty());
    let (id, path, cjk_fallback) = match crate::i18n::current() {
        crate::i18n::Lang::ZhCn => ("ui_zh", r"C:\Windows\Fonts\msyh.ttc", false),
        crate::i18n::Lang::En => ("ui_en", r"C:\Windows\Fonts\segoeui.ttf", true),
    };
    if let Ok(bytes) = std::fs::read(path) {
        ctx.add_font(FontInsert::new(
            id,
            FontData::from_owned(bytes),
            vec![
                InsertFontFamily { family: FontFamily::Proportional, priority: FontPriority::Highest },
                InsertFontFamily { family: FontFamily::Monospace, priority: FontPriority::Highest },
            ],
        ));
    }
    if cjk_fallback {
        if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\msyh.ttc") {
            ctx.add_font(FontInsert::new(
                "ui_cjk_fallback",
                FontData::from_owned(bytes),
                vec![
                    InsertFontFamily { family: FontFamily::Proportional, priority: FontPriority::Lowest },
                    InsertFontFamily { family: FontFamily::Monospace, priority: FontPriority::Lowest },
                ],
            ));
        }
    }
    crate::ui::fonts::ensure_loaded_all(ctx);
    ctx.request_repaint();
}

/// 构造托盘菜单，返回菜单本体与「开机自启」复选框（用于同步勾选状态）。
///
/// 场景 / 便签列表是动态的：便签或场景变化后由 `rebuild_tray_menu` 用最新数据重建。
/// 菜单项 id 约定：`scene:open:N`（0..3）、`scene:manage`、`note:show:<id>`，
/// 在 `logic` 的 MenuEvent 分发里解析。
pub fn build_tray_menu(
    autostart: bool,
    scenes: &crate::scene::SceneConfig,
    notes: &[Note],
    trash_count: usize,
) -> (Menu, CheckMenuItem) {
    use tray_icon::menu::Submenu;

    let menu = Menu::new();
    let new_item = MenuItem::with_id("new", crate::i18n::t("新建便签"), true, None);
    let show_item = MenuItem::with_id("show_all", crate::i18n::t("显示全部"), true, None);
    let hide_item = MenuItem::with_id("hide_all", crate::i18n::t("全部隐藏"), true, None);

    // ---- 「便签场景」子菜单：4 组 + 管理入口 ----
    let scene_sub = Submenu::with_id("scene_root", crate::i18n::t("便签场景"), true);
    let mut scene_items: Vec<MenuItem> = Vec::new();
    for i in 0..crate::scene::MAX_SCENE_GROUPS {
        let configured = scenes.groups.get(i).is_some_and(|g| !g.items.is_empty());
        let name = if configured {
            format!("{}  (Ctrl+Alt+{})", scenes.display_name(i), i + 1)
        } else {
            crate::i18n::fmt("{}  (Ctrl+Alt+{}) · 未设置", &[&scenes.display_name(i), &(i + 1)])
        };
        scene_items.push(MenuItem::with_id(
            format!("scene:open:{i}"),
            name,
            configured,
            None,
        ));
    }
    let scene_sep = PredefinedMenuItem::separator();
    let manage_item = MenuItem::with_id("scene:manage", crate::i18n::t("管理场景…"), true, None);
    // append_items 要 &[&dyn IsMenuItem]，先收集引用再一次性添加。
    let mut scene_refs: Vec<&dyn tray_icon::menu::IsMenuItem> =
        scene_items.iter().map(|x| x as &dyn tray_icon::menu::IsMenuItem).collect();
    scene_refs.push(&scene_sep);
    scene_refs.push(&manage_item);
    let _ = scene_sub.append_items(&scene_refs);

    // ---- 「打开便签」子菜单：列出全部便签，点击显示该便签 ----
    let notes_sub = Submenu::with_id("notes_root", crate::i18n::t("打开便签"), true);
    let mut note_items: Vec<MenuItem> = Vec::new();
    for n in notes {
        let label = format!("{} — {}", n.title, n.summary());
        note_items.push(MenuItem::with_id(format!("note:show:{}", n.id), label, true, None));
    }
    if note_items.is_empty() {
        note_items.push(MenuItem::with_id("note:none", crate::i18n::t("（暂无便签）"), false, None));
    }
    let note_refs: Vec<&dyn tray_icon::menu::IsMenuItem> =
        note_items.iter().map(|x| x as &dyn tray_icon::menu::IsMenuItem).collect();
    let _ = notes_sub.append_items(&note_refs);

    let trash_item = MenuItem::with_id(
        "trash",
        crate::i18n::fmt("回收站 ({})", &[&trash_count]),
        true,
        None,
    );
    let auto_item = CheckMenuItem::with_id("autostart", crate::i18n::t("开机自动启动"), true, autostart, None);
    let quit_item = MenuItem::with_id("quit", crate::i18n::t("退出"), true, None);
    let sep1 = PredefinedMenuItem::separator();
    let sep2 = PredefinedMenuItem::separator();
    let _ = menu.append_items(&[
        &new_item,
        &show_item,
        &hide_item,
        &sep1,
        &scene_sub,
        &notes_sub,
        &trash_item,
        &sep2,
        &auto_item,
        &quit_item,
    ]);
    (menu, auto_item)
}

/// 根视口（隐藏调度中心）的窗口参数。
pub fn hub_builder(icon: &Arc<egui::IconData>) -> ViewportBuilder {
    ViewportBuilder::default()
        .with_title(HUB_TITLE)
        .with_inner_size(Vec2::new(1.0, 1.0))
        .with_min_inner_size(Vec2::new(1.0, 1.0))
        .with_max_inner_size(Vec2::new(1.0, 1.0))
        .with_decorations(false)
        .with_resizable(false)
        .with_taskbar(false)
        .with_visible(false)
        .with_active(false)
        .with_clamp_size_to_monitor_size(false)
        .with_position(Pos2::new(-32000.0, -32000.0))
        .with_window_level(WindowLevel::AlwaysOnBottom)
        .with_icon(icon.clone())
}
