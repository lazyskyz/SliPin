//! 应用总控：`eframe::App` 实现。
//!
//! 架构：一个隐藏的「根视口」作为调度中心，每张便签用 `show_viewport_immediate`
//! 开一个独立原生窗口（单进程、单事件循环，状态无需 Arc<Mutex>）。
//! 非 UI 工作（托盘命令、单实例唤醒、Win+D 守护、防抖保存）放在 `App::logic`。

use crate::note::{self, Mode, Note, NoteColor};
use crate::platform::win32;
use crate::reminder::{FiredKey, PopupItem, ReminderState, SnoozeKey};
use crate::store::{self, Store, StyleDefaults};
use crate::ui::update_view::CoreAction;
use crate::ui::{self, NoteAction};
use eframe::{egui, Frame};
use egui::{Pos2, RichText, Vec2, ViewportBuilder, ViewportCommand, ViewportId, WindowLevel};
use std::collections::{HashMap, HashSet};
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
/// 提醒状态心跳写盘间隔：用于精确界定「程序关闭期间」的漏弹区间。
const REMINDER_HEARTBEAT: Duration = Duration::from_secs(60);
/// 活动（未隐藏）便签数量硬上限；新建、显示全部、回收站还原、场景呼出与提醒定位统一受此约束。
const MAX_ACTIVE_NOTES: usize = 99;
/// 全局文字缩放（Windows 记事本规则）：10%～500%，每格 10%，Ctrl+0 恢复 100%。
/// 只改文字渲染尺寸，不改窗体大小、不改存档字号。
const FONT_SCALE_PCT_MIN: i32 = 10;
const FONT_SCALE_PCT_MAX: i32 = 500;
const FONT_SCALE_STEP_PCT: i32 = 10;
/// 齿轮菜单宽度：子菜单定位也引用它，避免两处硬编码漂移。
const GEAR_MENU_W: f32 = 176.0;
/// 语言子菜单宽度与整行命中宽度：两行短标签不需要 212px。
const LANG_MENU_W: f32 = 124.0;
/// 二级子菜单视口标题（无标题栏，仅用于 Win32 click-outside 识别，与语言无关）。
const SUBMENU_TITLE: &str = "SliPin::Submenu";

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

/// 记录每帧实际展示过的视口 id（保存在 egui temp data 中，避开借用冲突）。
///
/// egui 0.38 的 `send_viewport_cmd_to` 对不存在的 id 会先用默认 `ViewportBuilder`
/// 隐式建一个「egui window」（816×639、左上角级联），随后 `Close` 才关掉，
/// 造成持续幽灵窗口闪烁。所有跨视口命令只允许发给 ROOT 或已展示的视口。
fn shown_viewports_id() -> egui::Id {
    egui::Id::unique("slipin_shown_viewports")
}

fn prev_shown_viewports_id() -> egui::Id {
    egui::Id::unique("slipin_prev_shown_viewports")
}

/// 视口在上一帧是否已存在：只对这类视口下发几何命令，避免隐式造出幽灵窗口。
pub(crate) fn viewport_existed_last_frame(ctx: &egui::Context, id: ViewportId) -> bool {
    ctx.data(|d| d.get_temp::<HashSet<ViewportId>>(prev_shown_viewports_id()))
        .is_some_and(|set| set.contains(&id))
}

fn clear_shown_viewports(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove_temp::<HashSet<ViewportId>>(shown_viewports_id()));
}

fn mark_shown_viewport(ctx: &egui::Context, id: ViewportId) {
    ctx.data_mut(|d| {
        let mut set = d
            .get_temp::<HashSet<ViewportId>>(shown_viewports_id())
            .unwrap_or_default();
        set.insert(id);
        d.insert_temp(shown_viewports_id(), set);
    });
}

pub(crate) fn send_viewport_cmd_safe(ctx: &egui::Context, id: ViewportId, cmd: ViewportCommand) {
    let alive = id == ViewportId::ROOT
        || ctx.data(|d| {
            d.get_temp::<HashSet<ViewportId>>(shown_viewports_id())
                .is_some_and(|set| set.contains(&id))
        });
    if alive {
        ctx.send_viewport_cmd_to(id, cmd);
    }
}

pub struct StickyApp {
    store: Store,
    notes: Vec<Note>,
    /// 新建便签沿用的字体/字号（来自 settings.yaml，用户改动后立即更新）。
    defaults: StyleDefaults,
    icon: Arc<egui::IconData>,

    wake_event: isize,
    hotkey_new: isize,
    /// Ctrl+Shift+S 全局「显示全部」热键事件句柄（无可见便签时也能恢复）。
    hotkey_show_all: isize,
    /// Ctrl+Alt+1~5 场景热键事件句柄（下标 0..4 = 场景 1..5）。
    scene_hotkeys: [isize; crate::scene::MAX_SCENE_GROUPS],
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
    /// 场景切换前保存编辑态后的 3 秒轻提示（到期时刻、收尾张数）。
    scene_notice_until: Option<(Instant, usize)>,
    /// 收起场景时检测到状态变化，待用户确认是否刷新快照（场景下标、变化张数）。
    scene_snapshot_prompt: Option<(usize, usize)>,
    /// 启动时发现的损坏配置备份文件名列表（None = 无损坏配置）。
    config_recovery_notice: Option<Vec<String>>,

    /// 待处理动作（来自托盘事件 / 唤醒事件 / 上一帧视口 UI）。
    pending: Vec<NoteAction>,
    wake_front: bool,

    dirty: bool,
    last_edit: Instant,
    last_guard: Instant,
    /// 上次成功写盘的便签坐标快照：屏幕几何变化时用它还原夹取来源，
    /// 避免 winit 把窗口瞬态搬到默认位置后污染存档。
    saved_pos: HashMap<String, [f32; 2]>,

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
    /// 「节假日设置」窗口开关（全局，编辑 holidays.yaml）。
    holidays_open: bool,
    /// 独立右键菜单：目标便签 id + 打开时的鼠标屏幕坐标（None = 未打开）。
    /// 菜单画在单独视口里，尺寸不受便签窗口限制，小窗口也能完整显示。
    menu_target: Option<(String, [f32; 2])>,
    /// 每次打开右键菜单递增，用新的 ViewportId 避免复用已关闭的 immediate viewport
    /// （同 Id 重建偶发内容空白或被便签盖住）。
    menu_seq: u64,
    /// 独立齿轮菜单：目标便签 id + 齿轮按钮的屏幕坐标（None = 未打开）。
    /// 同右键菜单的理由：MenuButton 弹层会被便签小窗口裁掉，改用独立视口。
    gear_menu_target: Option<(String, [f32; 2])>,
    /// 二级子菜单（语言 / 便签颜色 / 添加到便签场景）的打开请求（None = 未打开）。
    submenu_target: Option<ui::SubmenuTarget>,
    /// 活动便签达上限时的视图提示到期时间（None = 不显示）。用时刻而非 bool，
    /// 这样无需额外的关闭动作，几秒后自然收起。
    limit_notice_until: Option<Instant>,
    /// 一次性更名提示：目标便签 id + 到期时间（内存态，不写盘）。
    rename_hint: Option<(String, Instant)>,
    /// 本会话已给过更名提示的便签 id；改名/重启都不再重复。
    rename_hint_seen: HashSet<String>,
    /// 删除二次确认：待确认的便签 id + 首次点击时刻。3 秒内再点才移入回收站。
    pending_delete: Option<(String, Instant)>,
    /// 「再点一次确认删除」/「已移到回收站 · 查看」提示的到期时间。
    delete_notice_until: Option<Instant>,
    /// 删除提示独立视口的锚点（被删便签附近），避免便签删掉后提示一起消失。
    delete_toast_pos: Option<[f32; 2]>,
    /// 删除时立即写盘是否失败；失败时保留 dirty 并在提示中告知将自动重试。
    delete_save_failed: bool,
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
    /// 刚从提醒清单预设写入分钟选区后的短暂保护期：避免清单关闭那一下被
    /// 「窗外单击退出编辑」立刻收掉编辑态，让用户看不到/改不了选中的分钟。
    keep_editor_until: Option<Instant>,
    /// 用户已确认接收过的提醒；避免重启后重复弹（持久化于 reminders.yaml）。
    fired_reminders: HashSet<FiredKey>,
    /// 已点「稍后提醒」、等待到点重响的条目。
    snoozed_reminders: Vec<SnoozeKey>,
    /// 到期提醒弹窗状态（None = 无弹窗）；未确认就关程序时下次启动补弹。
    reminder_popup: Option<ui::reminder_popup::ReminderPopupState>,
    /// 上次提醒状态心跳时刻。
    last_reminder_heartbeat: Instant,
    /// 上次写入 reminders.yaml 的 last_seen（Unix 秒）。
    last_state_seen: u64,
    /// 自动更新工作器：后台检查/下载 + 对话框状态。
    update_worker: ui::update_view::UpdateWorker,
    /// 更新对话框独立视口的代次；切换弹窗时重建视口，避免透明视口残留旧帧像素。
    update_dialog_seq: u64,
    /// 上一次更新对话框状态签名（阶段 + 是否有提示）。
    update_dialog_sig: u8,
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
        hotkey_show_all: isize,
        scene_hotkeys: [isize; crate::scene::MAX_SCENE_GROUPS],
        peek_events: (isize, isize),
        autostart_item: CheckMenuItem,
        autostart: bool,
        config_recovery_notice: Vec<String>,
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
        // 便签场景：调用方已加载，这里兜底确保 5 个槽位都在。
        scenes.ensure_groups(crate::scene::MAX_SCENE_GROUPS);
        // 键位配置注入 ctx：所有便签视口共享同一份，改绑后原地更新并写盘。
        crate::ui::hotkeys::set_bindings(&cc.egui_ctx, store.load_keybindings());
        crate::ui::fonts::ensure_loaded(&cc.egui_ctx, &defaults.font_family);
        // 旧存档里已有的自定义字体要在首帧前注册，否则会回退到系统默认。
        for n in &notes {
            crate::ui::fonts::ensure_loaded(&cc.egui_ctx, &n.style.font_family);
        }
        // 启动清洗：按所在显示器工作区夹取越界坐标（含右下角压任务栏/出屏），
        // 只做最小左移/上移，不改动存档的逻辑尺寸。
        let mut cleaned = false;
        for n in &mut notes {
            let np = ui::viewport_fit::fit_note_pos_logical(n.pos, n.size);
            if (np[0] - n.pos[0]).abs() > 0.5 || (np[1] - n.pos[1]).abs() > 0.5 {
                n.pos = np;
                n.needs_geometry = true;
                cleaned = true;
            }
        }
        // 立即把修正后的坐标写回存档，避免坏值一直留在 slipin.yaml 里。
        if cleaned {
            store.save(&notes);
        }
        // 写盘位置快照：屏幕几何变化时用它还原夹取来源。
        let saved_pos = notes.iter().map(|n| (n.id.clone(), n.pos)).collect();
        // 回收站：启动时先清理超过 7 天的条目，再载入剩余条目。
        let _ = store.purge_expired_trash();
        let trash = store.load_trash();

        // 提醒触发状态：判定程序关闭期间漏掉的提醒、稍后提醒已到重响时刻的条目、
        // 以及上次未确认就退出的弹窗条目，合并为一个启动汇总弹窗（只补弹一次）。
        let saved_reminders = store.load_reminder_state();
        let startup_now = note::now_sec();
        let mut startup_items = crate::reminder::missed_reminders(
            &notes, saved_reminders.last_seen, startup_now, &saved_reminders,
        );
        let mut snoozed = Vec::new();
        for s in saved_reminders.snoozed {
            if s.until <= startup_now {
                if let Some(item) = popup_item_from_key(&notes, &s.key()) {
                    startup_items.push(item);
                }
            } else {
                snoozed.push(s);
            }
        }
        startup_items.extend(saved_reminders.pending);
        startup_items.sort_by_key(|p| p.due);
        startup_items.dedup_by_key(|p| p.key());
        let startup_popup = (!startup_items.is_empty())
            .then(|| ui::reminder_popup::ReminderPopupState::new(startup_items, true));

        let update_worker = ui::update_view::UpdateWorker::new(
            defaults.auto_check_update,
            defaults.skipped_version.clone(),
        );
        let mut app = Self {
            store,
            notes,
            defaults,
            update_worker,
            icon,
            wake_event,
            hotkey_new,
            hotkey_show_all,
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
            scene_notice_until: None,
            scene_snapshot_prompt: None,
            config_recovery_notice: (!config_recovery_notice.is_empty()).then_some(config_recovery_notice),
            pending: Vec::new(),
            wake_front: false,
            dirty: false,
            last_edit: Instant::now(),
            last_guard: Instant::now(),
            saved_pos,
            font_scale_pct: 100,
            zoom_auto_height_locked: false,
            finder_open: false,
            finder_query: String::new(),
            settings_target: None,
            about_open: false,
            help_open: false,
            holidays_open: false,
            menu_target: None,
            menu_seq: 0,
            gear_menu_target: None,
            submenu_target: None,
            limit_notice_until: None,
            rename_hint: None,
            rename_hint_seen: HashSet::new(),
            pending_delete: None,
            delete_notice_until: None,
            delete_toast_pos: None,
            delete_save_failed: false,
            trash,
            trash_view: None,
            last_trash_sweep: Instant::now(),
            custom_reminder: None,
            reminder_list: None,
            keep_editor_until: None,
            fired_reminders: saved_reminders.fired.into_iter().collect(),
            snoozed_reminders: snoozed,
            reminder_popup: startup_popup,
            last_reminder_heartbeat: Instant::now(),
            last_state_seen: startup_now,
            update_dialog_seq: 0,
            update_dialog_sig: 0,
        };
        // 首次启动只有一张默认名便签：复用新建的一次性更名提示。
        if app.notes.len() == 1 {
            let id = app.notes[0].id.clone();
            app.offer_rename_hint(&id);
        }
        // 立即落盘新的 last_seen 与启动弹窗 pending，保证下次关闭判定基于本次启动时刻。
        app.persist_reminder_state(startup_now);
        app
    }

    /// 把提醒触发状态统一持久化到 reminders.yaml，并做 GC。
    /// 心跳、弹窗入队、点「知道了」/「稍后提醒」以及便签删除都经此入口，
    /// 保证内存状态与磁盘状态始终一致。
    fn persist_reminder_state(&mut self, now: u64) {
        let mut st = ReminderState {
            last_seen: now.max(self.last_state_seen),
            fired: self.fired_reminders.iter().cloned().collect(),
            snoozed: self.snoozed_reminders.clone(),
            pending: self.reminder_popup.as_ref()
                .map(|p| p.items.clone()).unwrap_or_default(),
        };
        crate::reminder::gc_state(&mut st, &self.notes, now);
        self.store.save_reminder_state(&st);
        self.fired_reminders = st.fired.into_iter().collect();
        self.snoozed_reminders = st.snoozed;
        let popup_empty = if let Some(p) = &mut self.reminder_popup {
            p.items = st.pending;
            p.items.is_empty()
        } else {
            false
        };
        if popup_empty {
            self.reminder_popup = None;
        }
        self.last_state_seen = st.last_seen;
        self.last_reminder_heartbeat = Instant::now();
    }

    /// 确认一批到期提醒：固化相对时间标记后写入 fired，避免清单与补弹失配复活。
    fn ack_popup_items(&mut self, items: Vec<PopupItem>) {
        let mut frozen_any = false;
        for p in items {
            let key = p.key();
            if let Some(n) = self.note_mut(&p.note_id) {
                if let Some(new_text) = crate::reminder::freeze_relative_stamp(n.text(), p.line, p.due) {
                    *n.text_mut() = new_text;
                    n.touch();
                    frozen_any = true;
                }
            }
            self.fired_reminders.insert(key.clone());
            self.snoozed_reminders.retain(|s| s.key() != key);
        }
        if frozen_any {
            self.store.save(&self.notes);
        }
        self.persist_reminder_state(note::now_sec());
    }

    fn note_mut(&mut self, id: &str) -> Option<&mut Note> {
        self.notes.iter_mut().find(|n| n.id == id)
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
        self.last_edit = Instant::now();
    }

    /// 场景切换前收尾指定便签中仍处于编辑态的缓冲，并释放编辑焦点。
    /// 返回被收尾的张数；调用方据此立即落盘并给出轻提示。
    fn finalize_editors(&mut self, ctx: &egui::Context, ids: &[String]) -> usize {
        let mut count = 0;
        for id in ids {
            let Some(n) = self.note_mut(id) else { continue };
            if n.mode != crate::note::Mode::Editor {
                continue;
            }
            if let Some(rich) = n.edit_rich.take() {
                *n.text_mut() = crate::ui::rich_edit::encode(&rich);
            }
            n.edit_pending = Default::default();
            let styled = crate::ui::rich_edit::normalize_styled_list_markers(n.text());
            let normalized = store::normalize_ordered_lists(&styled);
            *n.text_mut() = normalized;
            n.mode = if n.pointer_inside {
                crate::note::Mode::Hover
            } else {
                crate::note::Mode::Display
            };
            n.touch();
            let edit_id = egui::Id::unique(("slipin_editor", id.as_str()));
            ctx.memory_mut(|m| m.surrender_focus(edit_id));
            count += 1;
        }
        if count > 0 {
            self.mark_dirty();
        }
        count
    }

    /// 场景切换前把编辑态改动立即落盘，跳过 700ms 防抖窗口。
    fn flush_notes_now(&mut self, saved_editors: usize) {
        if saved_editors > 0 || self.dirty {
            self.dirty = !self.store.save(&self.notes);
        }
        if saved_editors > 0 {
            self.scene_notice_until = Some((Instant::now() + Duration::from_secs(3), saved_editors));
        }
    }

    /// 启动更新 helper 并立即退出主进程，让 exe 文件锁释放给 helper 完成替换。
    /// 退出前把便签、设置与提醒状态全部落盘，确保重启后无数据丢失、无漏弹误报。
    fn launch_updater_and_quit(&mut self) {
        self.store.save(&self.notes);
        self.persist_reminder_state(note::now_sec());
        let pid = std::process::id();
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(&exe)
                .arg("--apply-update")
                .arg(pid.to_string())
                .spawn();
        }
        std::process::exit(0);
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
            send_viewport_cmd_safe(&ctx, 
                ViewportId::from_hash_of(&id),
                ViewportCommand::OuterPosition(Pos2::new(pos[0], pos[1])),
            );
        }
        self.mark_dirty();
    }

    /// 把编辑态的所见即所得缓冲编码回当前便签的 markdown，并清空缓冲。
    /// 退出编辑 / 新建 / 关闭便签前调用，避免缓冲跟着错误的便签走。
    fn flush_edit_rich(n: &mut crate::note::Note) {
        if let Some(rich) = n.edit_rich.take() {
            *n.text_mut() = crate::ui::rich_edit::encode(&rich);
        }
        // 编辑缓冲收尾时一并清掉待输入样式，避免残留到下一次编辑。
        n.edit_pending = Default::default();
    }

    /// 关闭右键菜单与齿轮菜单：清空目标并显式关掉对应 immediate viewport，
    /// 避免旧窗口残留或菜单沉到便签底下后仍占着界面。
    /// 只关闭弹出菜单，不销毁原地重命名输入态（供窗外点击的宽限期使用）。
    fn close_menus(&mut self, ctx: &egui::Context) {
        if self.menu_target.take().is_some() {
            send_viewport_cmd_safe(&ctx, 
                ViewportId::from_hash_of(("slipin_context_menu", self.menu_seq)),
                egui::ViewportCommand::Close,
            );
        }
        if self.gear_menu_target.take().is_some() {
            send_viewport_cmd_safe(&ctx, 
                ViewportId::from_hash_of("slipin_gear_menu"),
                egui::ViewportCommand::Close,
            );
        }
        if self.submenu_target.take().is_some() {
            send_viewport_cmd_safe(&ctx, 
                ViewportId::from_hash_of("slipin_submenu"),
                egui::ViewportCommand::Close,
            );
        }
    }

    fn dismiss_menus(&mut self, ctx: &egui::Context) {
        self.close_menus(ctx);
        ui::editor_view::cancel_rename(ctx);
    }

    /// 只给仍叫「无标题」的新建/首启便签一次更名提示（约 4 秒，内存态不写盘）。
    fn offer_rename_hint(&mut self, id: &str) {
        if self.rename_hint_seen.contains(id) {
            return;
        }
        let is_default = self.notes.iter().find(|n| n.id == id)
            .map(|n| n.title == "无标题" || n.title.trim().is_empty())
            .unwrap_or(false);
        if !is_default {
            return;
        }
        self.rename_hint_seen.insert(id.to_owned());
        self.rename_hint = Some((id.to_owned(), Instant::now() + Duration::from_secs(4)));
    }

    /// 活动便签硬上限收口：按「priority 优先 → 当前已可见 → 列表顺序」保留最多
    /// MAX_ACTIVE_NOTES 张，超出的便签收为隐藏（不删除、不丢数据），返回收起张数。
    fn enforce_active_cap(&mut self, ctx: &egui::Context, priority: &[String]) -> usize {
        let active = self.notes.iter().filter(|n| !n.hidden).count();
        if active <= MAX_ACTIVE_NOTES {
            return 0;
        }
        let mut keep: Vec<String> = Vec::with_capacity(MAX_ACTIVE_NOTES);
        for id in priority {
            if !keep.contains(id)
                && self.notes.iter().any(|n| &n.id == id && !n.hidden)
            {
                keep.push(id.clone());
                if keep.len() >= MAX_ACTIVE_NOTES {
                    break;
                }
            }
        }
        for n in &self.notes {
            if !n.hidden && !keep.contains(&n.id) {
                keep.push(n.id.clone());
                if keep.len() >= MAX_ACTIVE_NOTES {
                    break;
                }
            }
        }
        let mut dropped = 0;
        for n in &mut self.notes {
            if !n.hidden && !keep.contains(&n.id) {
                n.hidden = true;
                n.mode = Mode::Display;
                ctx.memory_mut(|m| {
                    m.surrender_focus(egui::Id::unique(("slipin_editor", n.id.as_str())));
                });
                dropped += 1;
            }
        }
        dropped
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
            // .md 已移入 trash/，索引必须立即落盘：等 700ms 防抖期间若进程异常终止，
            // 重启后 slipin.yaml 会指向已不存在的 .md。
            // 写盘失败时保留 dirty，交由防抖循环继续重试。
            self.delete_save_failed = !self.store.save(&self.notes);
            self.dirty = self.delete_save_failed;
            self.rebuild_tray_menu();
            self.persist_reminder_state(note::now_sec());
        }
    }

    fn apply_actions(&mut self, actions: Vec<NoteAction>, ctx: &egui::Context) {
        let mut reminder_action = false;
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
                    // 硬上限：原本已可见的优先保留，其余按便签顺序补足到 99 张。
                    let visible_before: Vec<String> = self
                        .notes
                        .iter()
                        .filter(|n| !n.hidden)
                        .map(|n| n.id.clone())
                        .collect();
                    for (i, n) in self.notes.iter_mut().enumerate() {
                        n.hidden = false;
                        if !win32::sane_pos(n.pos, n.size) {
                            n.pos = win32::safe_pos(i);
                        }
                        n.needs_geometry = true;
                    }
                    if self.enforce_active_cap(ctx, &visible_before) > 0 {
                        self.limit_notice_until = Some(Instant::now() + Duration::from_secs(4));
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
                NoteAction::ExitPeek => {
                    self.exit_peek(ctx);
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
                        // 黑板绿成套预设（楷体 + 粉笔白默认墨色）；
                        // 用户另行改过字体或文字色时不覆盖其设置。
                        if !n.style.style_customized {
                            let bundled = NoteColor::Green.preset_font().unwrap_or_default();
                            if let Some(font) = color.preset_font() {
                                n.style.font_family = font.to_owned();
                            } else if n.style.font_family == bundled {
                                n.style.font_family.clear();
                            }
                            n.style.text_rgb = None;
                        }
                    }
                    self.mark_dirty();
                }
                NoteAction::New => {
                    // 四个新建入口（+ / Ctrl+N / 托盘 / Ctrl+Alt+N）都汇流到这里，
                    // 统一在 action 层拦截；隐藏的便签不占活动名额。
                    let active = self.notes.iter().filter(|n| !n.hidden).count();
                    if active >= MAX_ACTIVE_NOTES {
                        // 视图提示：便签窗口居中显示已达上限提示，几秒后自动收起。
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
                        win32::virtual_screen_logical(),
                        [413.0, 333.0],
                        Some(win32::cursor_pos_logical()),
                    );
                    let mut note = Note::new(store::new_id(), color, pos);
                    // 沿用上一次配置的字体/字号（settings.yaml 中的全局默认值）。
                    note.style.font_family = self.defaults.font_family.clone();
                    note.style.font_size = self.defaults.font_size;
                    let new_id = note.id.clone();
                    self.notes.push(note);
                    self.offer_rename_hint(&new_id);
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
                    // 硬上限：按勾选顺序还原，超出名额的条目留在回收站不丢失。
                    let mut slots = MAX_ACTIVE_NOTES
                        .saturating_sub(self.notes.iter().filter(|n| !n.hidden).count());
                    let mut skipped = 0;
                    for id in ids {
                        if slots == 0 {
                            skipped += 1;
                            continue;
                        }
                        if let Some(note) = self.store.restore_from_trash(&id) {
                            if !self.notes.iter().any(|n| n.id == note.id) {
                                slots -= 1;
                                self.notes.push(note);
                                restored_any = true;
                            }
                        }
                    }
                    if skipped > 0 {
                        self.limit_notice_until = Some(Instant::now() + Duration::from_secs(4));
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
                    self.persist_reminder_state(note::now_sec());
                }
                NoteAction::ClearTrash => {
                    self.store.clear_trash();
                    self.trash.clear();
                    if let Some(st) = &mut self.trash_view {
                        st.selected.clear();
                        st.clear_pending_purge();
                    }
                    self.rebuild_tray_menu();
                    self.persist_reminder_state(note::now_sec());
                }
                NoteAction::OpenMenu(id) => {
                    // 先关掉已有菜单，避免菜单开着再右键别处时旧视口残留。
                    // 只关菜单，保留原地重命名的宽限期输入态。
                    self.close_menus(ctx);
                    // 记录右键时的鼠标屏幕坐标，供独立菜单视口定位；
                    // 每次打开换新 ViewportId，避免复用已关闭的 immediate viewport。
                    self.menu_seq += 1;
                    self.menu_target = Some((id, win32::cursor_pos_logical()));
                    ctx.request_repaint();
                }
                NoteAction::OpenGearMenu(id) => {
                    self.close_menus(ctx);
                    self.menu_seq += 1;
                    let pos = win32::cursor_pos_logical();
                    self.gear_menu_target = Some((id, pos));
                    ctx.request_repaint();
                }
                NoteAction::DismissMenu => {
                    self.dismiss_menus(ctx);
                }
                NoteAction::EditCommand(id, cmd) => {
                    // 菜单在独立视口，命令经 ctx data 送回便签视口；归还原生焦点并请求重绘。
                    ui::editor_view::queue_edit_command(ctx, &id, cmd);
                    send_viewport_cmd_safe(&ctx, 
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
                    if self.rename_hint.as_ref().map(|(hid, _)| hid == &id).unwrap_or(false) {
                        self.rename_hint = None;
                    }
                    self.mark_dirty();
                    self.rebuild_tray_menu(); // 托盘「打开便签」列表显示标题
                }
                NoteAction::StartRename(id) => {
                    if let Some(current) = self.note_mut(&id).map(|n| n.title.clone()) {
                        self.dismiss_menus(ctx);
                        ui::editor_view::begin_rename(ctx, &id, &current);
                        ctx.request_repaint();
                    }
                }
                // ---- 行内提醒：统一写入光标所在行的 `@时间` ----
                NoteAction::SetLineReminder(id, line, when, focus_minutes, repeat) => {
                    let line = {
                        let count = self.notes.iter().find(|n| n.id == id)
                            .map(|n| n.text().split('\n').count()).unwrap_or(1);
                        line.min(count.saturating_sub(1))
                    };
                    let now = note::now_sec();
                    let marker = when.map(|due| match repeat {
                        Some(rule) => crate::reminder::format_recurring_marker(due, rule),
                        None => crate::reminder::format_due_marker(due, now),
                    });
                    let mut dirty = false;
                    if let Some(n) = self.note_mut(&id) {
                        let new_text = crate::reminder::apply_line_marker(
                            n.text(), line, marker.as_deref(), now,
                        );
                        if new_text != n.text() {
                            *n.text_mut() = new_text;
                            n.edit_rich = None;
                            n.touch();
                            dirty = true;
                        }
                        // 提醒清单的预设写入后直接把光标落到分钟两位数字，
                        // 便于用户马上改具体分钟；隐藏便签不擅自唤醒/改变状态。
                        let has_line_marker = crate::reminder::line_reminder(n.text(), line, now).is_some();
                        if focus_minutes && has_line_marker && !n.hidden {
                            let entering_fresh = !matches!(n.mode, note::Mode::Editor);
                            n.content_visible = true;
                            n.edit_rich = Some(crate::ui::rich_edit::parse(n.text()));
                            if entering_fresh {
                                n.edit_pending = Default::default();
                            }
                            n.mode = note::Mode::Editor;
                            ui::editor_view::queue_editor_jump(
                                ctx, &id, ui::editor_view::EditorJump::MinuteDigits(line),
                            );
                            ui::editor_view::queue_editor_focus(ctx, &id);
                            self.keep_editor_until = Some(Instant::now() + Duration::from_millis(600));
                        }
                    }
                    if dirty {
                        self.mark_dirty();
                    }
                    self.fired_reminders.retain(|k| !(k.note_id == id && k.line == line));
                    self.snoozed_reminders.retain(|k| !(k.note_id == id && k.line == line));
                    if let Some(p) = &mut self.reminder_popup {
                        p.items.retain(|it| !(it.note_id == id && it.line == line));
                    }
                    self.persist_reminder_state(note::now_sec());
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
                    let hidden = self.note_mut(&id).map(|n| n.hidden).unwrap_or(false);
                    if hidden
                        && self.notes.iter().filter(|n| !n.hidden).count() >= MAX_ACTIVE_NOTES
                    {
                        self.limit_notice_until = Some(Instant::now() + Duration::from_secs(4));
                        continue;
                    }
                    if let Some(n) = self.note_mut(&id) {
                        Self::flush_edit_rich(n);
                        n.hidden = false;
                        n.needs_geometry = true;
                        n.edit_rich = None;
                        n.mode = Mode::Editor;
                        ui::editor_view::queue_editor_jump(
                            ctx, &id, ui::editor_view::EditorJump::LineStart(line),
                        );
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
                    self.fired_reminders.retain(|k| !(k.note_id == id && k.line == line));
                    self.snoozed_reminders.retain(|k| !(k.note_id == id && k.line == line));
                    if let Some(p) = &mut self.reminder_popup {
                        p.items.retain(|it| !(it.note_id == id && it.line == line));
                    }
                    self.persist_reminder_state(note::now_sec());
                }
                NoteAction::StopRecurrence(id, line) => {
                    let now = note::now_sec();
                    if let Some(n) = self.note_mut(&id) {
                        if let Some(new_text) = crate::reminder::stop_recurrence(n.text(), line, now) {
                            *n.text_mut() = new_text;
                            n.edit_rich = None;
                            n.touch();
                            self.mark_dirty();
                        }
                    }
                    // 退化为一次性后，清掉旧周期确认记录，使锚点本身仍可正常触发一次。
                    self.fired_reminders.retain(|k| !(k.note_id == id && k.line == line));
                    self.snoozed_reminders.retain(|k| !(k.note_id == id && k.line == line));
                    self.persist_reminder_state(now);
                }
                NoteAction::ReminderAcknowledge => {
                    reminder_action = true;
                    // 点「知道了」：固化相对标记并写入 fired，此后清单与重启不再复活。
                    if let Some(popup) = self.reminder_popup.take() {
                        self.ack_popup_items(popup.items);
                    }
                }
                NoteAction::ReminderSnooze => {
                    reminder_action = true;
                    let mins = store::sanitize_snooze_minutes(self.defaults.snooze_minutes);
                    if mins == 0 {
                        // 0 = 关闭稍后提醒，等同「知道了」。
                        if let Some(popup) = self.reminder_popup.take() {
                            self.ack_popup_items(popup.items);
                        }
                    } else if let Some(popup) = self.reminder_popup.take() {
                        let until = note::now_sec() + mins as u64 * 60;
                        for p in popup.items {
                            let key = p.key();
                            self.snoozed_reminders.retain(|s| s.key() != key);
                            self.snoozed_reminders.push(SnoozeKey {
                                note_id: key.note_id,
                                due: key.due,
                                line: key.line,
                                until,
                            });
                        }
                        self.persist_reminder_state(note::now_sec());
                    }
                }
                NoteAction::ReminderSnoozeOne(id, due, line) => {
                    reminder_action = true;
                    let mins = store::sanitize_snooze_minutes(self.defaults.snooze_minutes);
                    if mins > 0 {
                        let until = note::now_sec() + mins as u64 * 60;
                        let key = FiredKey { note_id: id.clone(), due, line };
                        self.snoozed_reminders.retain(|s| s.key() != key);
                        self.snoozed_reminders.push(SnoozeKey {
                            note_id: id, due, line, until,
                        });
                        if let Some(popup) = &mut self.reminder_popup {
                            popup.items.retain(|p| p.key() != key);
                        }
                        self.persist_reminder_state(note::now_sec());
                    }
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
                NoteAction::OpenHolidays => {
                    self.holidays_open = true;
                    crate::holiday::refresh(&self.store.dir);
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
                    // 每次切换前清理所有场景里的失效 id。
                    if self.scenes.prune_missing(&self.notes) {
                        self.store.save_scenes(&self.scenes);
                        self.rebuild_tray_menu();
                    }
                    let Some(group) = self.scenes.groups.get(idx) else { continue };
                    let items = group.items.clone();
                    let hide_others = self.scenes.hide_others_on_open;
                    if items.is_empty() {
                        continue;
                    }
                    // 同键切换：组内现存便签全部可见 → 收起；否则呼出。
                    let collapse = crate::scene::should_collapse(&self.notes, &items);
                    let others = if !collapse && hide_others {
                        crate::scene::others_to_hide(&self.notes, &items)
                    } else {
                        Vec::new()
                    };
                    let mut affected: Vec<String> = items.iter().map(|it| it.id.clone()).collect();
                    affected.extend(others.iter().cloned());
                    let saved_editors = self.finalize_editors(ctx, &affected);
                    self.flush_notes_now(saved_editors);

                    if collapse {
                        let changed = crate::scene::changed_items(&self.notes, &items);
                        if changed > 0 {
                            self.scene_snapshot_prompt = Some((idx, changed));
                            continue;
                        }
                        crate::scene::collapse(&mut self.notes, &items);
                        self.mark_dirty();
                        continue;
                    }

                    // P1（范围 a）：先隐藏当前可见但不属于目标组的便签（含独立便签）。
                    for id in &others {
                        if let Some(n) = self.note_mut(id) {
                            n.hidden = true;
                            n.mode = crate::note::Mode::Display;
                        }
                    }
                    // 先记录哪些便签原本可见：可见视口要用 ViewportCommand 显式移动，
                    // 因为 show_viewport_immediate 的 builder.with_position 只对新建视口生效。
                    let was_visible: Vec<String> = self
                        .notes
                        .iter()
                        .filter(|n| !n.hidden && items.iter().any(|it| it.id == n.id))
                        .map(|n| n.id.clone())
                        .collect();
                    let restored = crate::scene::apply(&mut self.notes, &items);
                    let priority: Vec<String> = items.iter().map(|it| it.id.clone()).collect();
                    if self.enforce_active_cap(ctx, &priority) > 0 {
                        self.limit_notice_until = Some(Instant::now() + Duration::from_secs(4));
                    }
                    if restored > 0 {
                        // 对原本可见的便签立即下发位置/尺寸命令（隐藏的下一帧新建视口时
                        // 由 needs_geometry 带出，无需命令）。
                        for id in &was_visible {
                            if let Some(n) = self.note_mut(id) {
                                let vid = ViewportId::from_hash_of(id.as_str());
                                send_viewport_cmd_safe(&ctx, 
                                    vid,
                                    ViewportCommand::OuterPosition(Pos2::new(n.pos[0], n.pos[1])),
                                );
                                send_viewport_cmd_safe(&ctx, 
                                    vid,
                                    ViewportCommand::InnerSize(Vec2::new(n.size[0], n.size[1])),
                                );
                            }
                        }
                        self.wake_front = true;
                        self.mark_dirty();
                    }
                }
                NoteAction::SetHideOthersOnOpen(enabled) => {
                    self.scenes.hide_others_on_open = enabled;
                    self.store.save_scenes(&self.scenes);
                }
                NoteAction::ConfirmSceneSnapshot(idx, refresh) => {
                    self.scene_snapshot_prompt = None;
                    if let Some(group) = self.scenes.groups.get_mut(idx) {
                        if refresh {
                            let ids: Vec<String> = group.items.iter().map(|it| it.id.clone()).collect();
                            group.items = crate::scene::snapshot(&self.notes, &ids);
                        }
                        let items = group.items.clone();
                        let affected: Vec<String> = items.iter().map(|it| it.id.clone()).collect();
                        let saved_editors = self.finalize_editors(ctx, &affected);
                        self.flush_notes_now(saved_editors);
                        crate::scene::collapse(&mut self.notes, &items);
                        self.mark_dirty();
                        if refresh {
                            self.store.save_scenes(&self.scenes);
                            self.rebuild_tray_menu();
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
                    let hidden = self.note_mut(&id).map(|n| n.hidden).unwrap_or(false);
                    if hidden
                        && self.notes.iter().filter(|n| !n.hidden).count() >= MAX_ACTIVE_NOTES
                    {
                        self.limit_notice_until = Some(Instant::now() + Duration::from_secs(4));
                        continue;
                    }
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
                // ---- 自动更新 ----
                NoteAction::CheckUpdate(manual) => self.update_worker.start_check(manual),
                NoteAction::StartUpdateDownload(release) => {
                    self.update_worker.start_download(release);
                }
                NoteAction::CancelUpdateDownload => self.update_worker.cancel_download(),
                NoteAction::SetAutoCheckUpdate(on) => {
                    self.defaults.auto_check_update = on;
                    self.update_worker.dialog.auto_check = on;
                    self.store.save_defaults(&self.defaults);
                }
                NoteAction::SkipUpdateVersion(ver) => {
                    self.defaults.skipped_version = ver.clone();
                    self.update_worker.dialog.skipped_version = ver;
                    self.update_worker.dialog.phase = ui::update_view::UpdatePhase::Idle;
                    self.store.save_defaults(&self.defaults);
                }
                NoteAction::SnoozeUpdate => self.update_worker.snooze(),
                NoteAction::DismissUpdateNotice => self.update_worker.dialog.notice = None,
            }
        }
        if reminder_action && self.reminder_popup.is_none() {
            send_viewport_cmd_safe(&ctx, 
                ViewportId::from_hash_of("slipin_reminder_popup"),
                ViewportCommand::Close,
            );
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

/// 按 (便签 id, 行号, 到期时刻) 从当前正文还原弹窗条目。
/// 传 `due - 1` 作为解析基准，避免 `@HH:MM` 在到期时刻被判定为「已过」而顺延到明天。
fn popup_item_from_key(notes: &[Note], key: &FiredKey) -> Option<PopupItem> {
    let n = notes.iter().find(|n| n.id == key.note_id)?;
    let r = crate::reminder::parse_inline_reminders(n.text(), key.due.saturating_sub(1))
        .into_iter()
        .find(|r| r.line == key.line && r.due == key.due)?;
    Some(PopupItem {
        note_id: n.id.clone(),
        note_title: if n.title.trim().is_empty() {
            crate::i18n::t("无标题").to_owned()
        } else {
            n.title.clone()
        },
        line: r.line,
        text: r.text,
        due: r.due,
        recurrence: r.recurrence,
        hidden: n.hidden,
    })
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
        send_viewport_cmd_safe(&ctx, ViewportId::ROOT, ViewportCommand::RequestPaintWhileHidden);
        send_viewport_cmd_safe(&ctx, ViewportId::ROOT, ViewportCommand::Visible(false));

        // 0) 自动更新：轮询后台检查/下载结果，驱动 24 小时自动检查。
        if let Some(CoreAction::RestartNow) = self.update_worker.poll() {
            self.launch_updater_and_quit();
        }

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
            if ui::hotkeys::is_capturing(&ctx) {
                ui::hotkeys::reject_global_hotkey(&ctx);
            } else {
                self.pending.push(NoteAction::New);
                self.wake_front = true;
            }
        }

        // 3b-1) 全局热键 Ctrl+Shift+S：显示全部便签（全部隐藏后仍可恢复）
        if win32::poll_hotkey_new(self.hotkey_show_all) {
            if ui::hotkeys::is_capturing(&ctx) {
                ui::hotkeys::reject_global_hotkey(&ctx);
            } else {
                self.pending.push(NoteAction::ShowAll);
                self.wake_front = true;
            }
        }

        // 3b-2) 全局热键 Ctrl+Alt+1~5：打开对应便签场景。
        for i in 0..crate::scene::MAX_SCENE_GROUPS {
            if win32::poll_hotkey_new(self.scene_hotkeys[i]) {
                if ui::hotkeys::is_capturing(&ctx) {
                    ui::hotkeys::reject_global_hotkey(&ctx);
                } else {
                    self.pending.push(NoteAction::OpenScene(i));
                    self.wake_front = true;
                }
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

        // 原地重命名的失焦宽限期：每帧检查是否期满放弃（不写盘）。
        ui::editor_view::tick_rename_grace(ctx);

        // 全局左键双击（10ms 轮询、系统时间+位移阈值，只旁听不拦截）：
        // 仅当双击落在所有便签窗口之外时，确认原地重命名。
        if let Some(pos) = win32::poll_outside_double_click() {
            let over_any_note = self.notes.iter().any(|n| {
                !n.hidden && win32::cursor_in_window_at(win32::find_window(&n.window_title()), pos)
            });
            if !over_any_note {
                if let Some((rid, title)) =
                    ui::editor_view::confirm_rename_by_outside_double_click(ctx)
                {
                    self.pending.push(NoteAction::RenameNote(rid, title));
                    ctx.request_repaint();
                }
            }
        }

        // 3c) 全局左键「刚按下」沿同时驱动：菜单 click-outside、编辑态窗外退出。
        // immediate viewport 收不到发生在别的窗口的点击，只能全局轮询；
        // 共用同一次边沿采样，避免互相吃掉事件。
        let left_click = win32::left_click_edge();
        let (popup_mapped, over_popup) = win32::popup_state();
        if left_click && (!popup_mapped || !over_popup) {
            let over_any_note = self.notes.iter().any(|n| {
                !n.hidden && win32::cursor_in_window(win32::find_window(&n.window_title()))
            });
            // 菜单窗口已映射时，点菜单窗口之外（编辑窗口 / 桌面 / 其它程序）立即关掉菜单。
            // 刚打开尚未映射时跳过，避免「打开瞬间自关」；此时仍允许编辑态点窗外退出。
            if popup_mapped
                && (self.menu_target.is_some()
                    || self.gear_menu_target.is_some()
                    || self.submenu_target.is_some())
            {
                // 只关菜单，保留原地重命名的宽限期输入态。
                self.close_menus(ctx);
            }
            // 临期口径编辑态：点提醒清单视口之外即提交草稿（由清单视口消费该标记）。
            if let Some(st) = &mut self.reminder_list {
                if st.soon_edit.is_some()
                    && !win32::cursor_in_window(win32::find_window(&crate::i18n::t("提醒清单")))
                {
                    st.global_click_outside = true;
                }
            }
            // 编辑态退出：只有「在便签窗口之外单击」才结束编辑并保存；
            // 点便签窗口（含正在编辑的那张）只关菜单，不收掉编辑态。
            let now_instant = Instant::now();
            let keep_editor = match self.keep_editor_until {
                Some(t) if now_instant < t => true,
                Some(_) => {
                    self.keep_editor_until = None;
                    false
                }
                None => false,
            };
            if !self.finder_open && !keep_editor && !over_any_note {
                for n in &self.notes {
                    if !n.hidden && n.mode == crate::note::Mode::Editor {
                        self.pending.push(NoteAction::FinishEdit(n.id.clone()));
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
                        send_viewport_cmd_safe(&ctx, 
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

        // 5) 提醒检查：统一由行内 `@时间` 触发，到期弹自绘弹窗（支持稍后提醒）。
        let current = note::now_sec();
        let heartbeat_due = now.duration_since(self.last_reminder_heartbeat) >= REMINDER_HEARTBEAT;
        // 5a) 贪睡到点的条目：重新入队并重播提示音。
        let mut due_snoozed: Vec<SnoozeKey> = Vec::new();
        self.snoozed_reminders.retain(|s| {
            if s.until <= current {
                due_snoozed.push(s.clone());
                false
            } else {
                true
            }
        });
        let mut newly_due: Vec<PopupItem> = Vec::new();
        for s in &due_snoozed {
            if let Some(item) = popup_item_from_key(&self.notes, &s.key()) {
                newly_due.push(item);
            }
        }
        // 5b) 首次到期：检查上次心跳以来跨过的到期时刻；已确认 / 贪睡 / 在弹窗中的不重复弹。
        // 节假日表可由用户随时编辑，计算工作类循环规则前检查热加载。
        crate::holiday::refresh(&self.store.dir);
        let prev_tick = self.last_state_seen;
        for n in &self.notes {
            for item in crate::reminder::parse_inline_reminders_due_between(n.text(), prev_tick, current) {
                let key = FiredKey { note_id: n.id.clone(), due: item.due, line: item.line };
                if self.fired_reminders.contains(&key)
                    || self.snoozed_reminders.iter().any(|s| s.key() == key)
                    || due_snoozed.iter().any(|s| s.key() == key)
                    || self.reminder_popup.as_ref().is_some_and(|p| p.contains(&key))
                    || newly_due.iter().any(|p| p.key() == key)
                {
                    continue;
                }
                newly_due.push(PopupItem {
                    note_id: n.id.clone(),
                    note_title: if n.title.trim().is_empty() {
                        crate::i18n::t("无标题").to_owned()
                    } else {
                        n.title.clone()
                    },
                    line: item.line,
                    text: item.text,
                    due: item.due,
                    recurrence: item.recurrence,
                    hidden: n.hidden,
                });
            }
        }
        if !newly_due.is_empty() {
            crate::sound::play(&self.defaults.reminder_sound);
            newly_due.sort_by_key(|p| p.due);
            if let Some(popup) = &mut self.reminder_popup {
                for p in newly_due {
                    if !popup.contains(&p.key()) {
                        popup.items.push(p);
                    }
                }
                popup.items.sort_by_key(|p| p.due);
            } else {
                self.reminder_popup = Some(
                    ui::reminder_popup::ReminderPopupState::new(newly_due, false),
                );
            }
            self.persist_reminder_state(current);
        } else if heartbeat_due || !due_snoozed.is_empty() {
            self.persist_reminder_state(current);
        }

        // 5b) 上限提示 / 场景保存提示 / 更名提示到期自动收起（无需用户关闭）。
        if let Some(until) = self.limit_notice_until {
            if now >= until {
                self.limit_notice_until = None;
            }
        }
        if let Some((_, until)) = self.rename_hint {
            if now >= until {
                self.rename_hint = None;
            }
        }
        if let Some((until, _)) = self.scene_notice_until {
            if now >= until {
                self.scene_notice_until = None;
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

        // 6) 防抖保存：写盘失败保留 dirty，按防抖间隔重试而非每帧重试。
        if self.dirty && now.duration_since(self.last_edit) >= SAVE_DEBOUNCE {
            let saved = self.store.save(&self.notes);
            self.dirty = !saved;
            if saved {
                self.delete_save_failed = false;
                for n in &self.notes {
                    self.saved_pos.insert(n.id.clone(), n.pos);
                }
            }
            self.last_edit = now;
        }

        ctx.request_repaint_after(TICK);
    }

    /// 根视口的 UI：不画任何东西，只负责调度每张便签的独立视口。
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut Frame) {
        let ctx = ui.ctx().clone();
        let prev_shown = ctx
            .data(|d| d.get_temp::<HashSet<ViewportId>>(shown_viewports_id()))
            .unwrap_or_default();
        clear_shown_viewports(&ctx);
        ctx.data_mut(|d| d.insert_temp(prev_shown_viewports_id(), prev_shown));
        ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
        // 工作区按光标所在显示器取（排除任务栏）；缩放/分辨率变化时清空手动位置并重排所有弹窗。
        let (work, work_scale) = ui::viewport_fit::work_area(win32::cursor_pos());
        if ui::viewport_fit::on_screen_change(&ctx, work, work_scale) {
            // 用上次成功写盘的位置还原夹取来源：winit 在几何变化时可能先把窗口
            // 搬到默认位置 (120,120)，不能让它顶替存档坐标参与夹取或回写。
            for n in &mut self.notes {
                if let Some(&p) = self.saved_pos.get(&n.id) {
                    n.pos = p;
                }
            }
        }

        // 便签夹取与复验见本函数末尾：那时本帧视口已全部登记，命令才能安全下发。

        let total = self.notes.len();
        let icon = self.icon.clone();
        let font_scale = self.font_scale_pct as f32 / 100.0;
        let auto_height_enabled = !self.zoom_auto_height_locked;
        let mut actions: Vec<NoteAction> = Vec::new();

        // 提示只画一次：跟第一张可见便签的视口走，避免每张便签都弹一个。
        // Instant 是 Copy，先取值再借用 note，避开借用冲突。
        let limit_notice = self.limit_notice_until;
        let rename_hint = self.rename_hint.clone();
        let mut notice_drawn = false;
        for i in 0..total {
            if self.notes[i].hidden {
                continue;
            }
            let builder = viewport_builder(&self.notes[i], &icon);
            // 几何只在首帧下发一次，避免拖动反馈循环。
            self.notes[i].needs_geometry = false;
            let show_rename_hint = rename_hint.as_ref()
                .map(|(hid, _)| hid == &self.notes[i].id)
                .unwrap_or(false);

            let note = &mut self.notes[i];
            // 每帧自愈顶部黑线：winit 异步应用置顶/锁定的 Z 序后会破坏顶部裁剪区，
            // 400ms 守护线程太慢、且靠 *_changed 检测会漏判时序。这里每帧读回自检，
            // 丢了就补裁——覆盖"winit 刚改完、region 刚被弄坏"的那一帧。
            win32::heal_top_line(win32::find_window(&note.window_title()));
            let vid = ViewportId::from_hash_of(&note.id);
            let show_limit_notice = !notice_drawn && limit_notice.is_some();
            mark_shown_viewport(&ctx, vid);
            let geom_before = (note.pos, note.size);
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
                                RichText::new(crate::i18n::fmt(
                                    "已达 {} 张活动便签上限，其余保持隐藏",
                                    &[&MAX_ACTIVE_NOTES],
                                ))
                                .size(16.0)
                                .strong(),
                            );
                        });
                }
                if show_rename_hint {
                    let dy = if show_limit_notice { 46.0 } else { 0.0 };
                    egui::Window::new("rename_hint")
                        .title_bar(false)
                        .resizable(false)
                        .collapsible(false)
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::new(0.0, dy))
                        .frame(
                            egui::Frame::NONE
                                .fill(egui::Color32::from_rgb(255, 250, 232))
                                .corner_radius(egui::CornerRadius::same(10))
                                .inner_margin(egui::Margin::symmetric(20, 12)),
                        )
                        .show(vui.ctx(), |ui| {
                            ui.colored_label(
                                egui::Color32::from_rgb(120, 86, 20),
                                RichText::new(crate::i18n::t("点击左上角便签名字可重命名"))
                                    .size(15.0)
                                    .strong(),
                            );
                        });
                }
                a
            });
            actions.append(&mut one);
            let geom_changed = note.pos != geom_before.0 || note.size != geom_before.1;
            if geom_changed {
                self.mark_dirty();
            }
            if show_limit_notice {
                notice_drawn = true;
            }
        }

        // 独立右键菜单视口：菜单画在单独窗口里，尺寸固定足够大，
        // 不受便签窗口大小限制（小窗口里 egui 菜单会被 OS 裁掉）。
        let menu_vid = ViewportId::from_hash_of(("slipin_context_menu", self.menu_seq));
        let mut submenu_open: Option<ui::SubmenuTarget> = None;
        if let Some((target_id, mouse)) = self.menu_target.clone() {
            if let Some(idx) = self.notes.iter().position(|n| n.id == target_id) {
                // 菜单位置 clamp 进虚拟屏，避免在最右/最下边缘时菜单跑出屏幕。
                // 编辑态多了「复制/剪切/粘贴/全选」四项，菜单更高，按模式预留高度；
                // 实际高度仍由下方 content_h 动态收紧，不留大片空白画布。
                let est_h = if self.notes[idx].mode == crate::note::Mode::Editor {
                    620.0
                } else {
                    460.0
                };
                let menu_w = ui::menu::viewport_width(&ctx);
                let place = ui::viewport_fit::place(
                    &ctx,
                    menu_vid,
                    ViewportBuilder::default()
                        .with_title(crate::i18n::t("菜单"))
                        .with_decorations(false)
                        .with_resizable(false)
                        .with_transparent(true)
                        .with_active(true)
                        .with_taskbar(false)
                        .with_window_level(WindowLevel::AlwaysOnTop),
                    Pos2::new(mouse[0], mouse[1]),
                    Vec2::new(menu_w, est_h),
                    work,
                );
                let [mx, my] = [place.pos.x, place.pos.y];
                let builder = place.builder();

                let mut menu_open = true; // ui.close() / ESC / 点空白 会把它置 false
                let note = &mut self.notes[idx];
                let actions_for_menu = &mut actions;
                mark_shown_viewport(&ctx, menu_vid);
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
                        // 白卡必须铺满整个菜单视口：若宽度随内容收缩，右侧会露出一条
                        // 透明/灰底竖条（视口宽 - 内容宽 - 左右内边距）。
                        .min_width(ui::menu::content_width(vui.ctx()))
                        .anchor(egui::Align2::LEFT_TOP, Vec2::ZERO)
                        // 全局关掉 button_frame 后按钮不再自带 margin，文字会紧贴视口
                        // 左边缘（截图里"编辑内容…"出界）。这里给菜单内容整体补一圈
                        // 内边距，文字/分隔线就回到白底内部。
                        .frame(ui::menu::popup_frame())
                        .open(&mut menu_open);
                    // 按菜单实际内容高度收紧视口，消除多余空白画布。
                    let mut content_h = 0.0_f32;
                    let actions_before = actions_for_menu.len();
                    let mut menu_closed = false;
                    win.show(vui.ctx(), |ui| {
                        menu_closed = ui::menu::show(
                            ui, note, idx, total,
                            self.peek_raised, [mx, my], &mut submenu_open, actions_for_menu,
                        );
                        content_h = ui.min_rect().height();
                    });
                    // 菜单项关闭视口在 immediate viewport 里不可靠，
                    // 菜单明确请求关闭、有动作产生或展开了二级子菜单就显式关掉，
                    // 避免菜单留在屏幕上（含空标题重命名等同取消的情况）。
                    if menu_closed || actions_for_menu.len() > actions_before || submenu_open.is_some() {
                        menu_open = false;
                    }
                    if content_h > 0.0 {
                        // min_rect().height() 只含菜单内容，不含 Window frame 的上下内边距；
                        // 补齐后留 4px 呼吸，避免最后一行被裁在窗口外。
                        let target = content_h.ceil()
                            + (ui::menu::POPUP_MARGIN_Y * 2) as f32 + 4.0;
                        place.sync_with_size(vui.ctx(), menu_vid, Vec2::new(menu_w, target), work);
                    }
                });
                // 点了菜单项 / ESC / 点空白 → 关菜单：清空状态并显式关视口，
                // 避免 immediate viewport 残留最后一帧的画布。
                if !menu_open {
                    self.menu_target = None;
                    ui::viewport_fit::forget(&ctx, menu_vid);
                    send_viewport_cmd_safe(&ctx, menu_vid, egui::ViewportCommand::Close);
                }
                if let Some(target) = submenu_open {
                    self.submenu_target = Some(target);
                }
            } else {
                // 目标便签已不存在。
                self.menu_target = None;
                ui::viewport_fit::forget(&ctx, menu_vid);
                send_viewport_cmd_safe(&ctx, menu_vid, egui::ViewportCommand::Close);
            }
        }

        // 独立齿轮菜单视口：和右键菜单同一套机制。齿轮菜单原先是便签工具条里的
        // MenuButton 弹层，会被小窗口边界裁掉（只剩顶部一条），菜单项点不到。
        let mut open_lang_at: Option<[f32; 2]> = None;
        if let Some((target_id, mouse)) = self.gear_menu_target.clone() {
            if self.notes.iter().any(|n| n.id == target_id) {
                const GEAR_ROW_W: f32 = GEAR_MENU_W - 20.0; // 左右内边距 16 + 4 呼吸
                let mut gear_open = true;
                let vid = ViewportId::from_hash_of("slipin_gear_menu");
                let place = ui::viewport_fit::place(
                    &ctx,
                    vid,
                    ViewportBuilder::default()
                        .with_title(crate::i18n::t("设置菜单"))
                        .with_decorations(false)
                        .with_resizable(false)
                        .with_transparent(true)
                        .with_active(true)
                        .with_taskbar(false)
                        .with_window_level(WindowLevel::AlwaysOnTop),
                    Pos2::new(mouse[0], mouse[1]),
                    Vec2::new(GEAR_MENU_W, 96.0),
                    work,
                );
                let [mx, my] = [place.pos.x, place.pos.y];
                let builder = place.builder();
                let mut gear_actions: Vec<NoteAction> = Vec::new();
                mark_shown_viewport(&ctx, vid);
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
                        .frame(ui::menu::popup_frame())
                        .show(&vctx, |ui| {
                            // 与右键菜单通用行同构：整行等宽命中 + 左绘文字，行高统一 24px。
                            let row = |ui: &mut egui::Ui, label: &'static str| {
                                ui::menu::menu_row(
                                    ui, &crate::i18n::t(label), "", GEAR_ROW_W, true, false,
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
                            if row(ui, "节假日设置…").clicked() {
                                gear_actions.push(NoteAction::OpenHolidays);
                                close = true;
                            }
                            if row(ui, "语言").clicked() {
                                open_lang_at = Some([mx, my]);
                                close = true;
                            }
                            ui.add_space(3.0);
                            ui.separator();
                            ui.add_space(3.0);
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
                        let target = content_h.ceil()
                            + (ui::menu::POPUP_MARGIN_Y * 2) as f32 + 4.0;
                        place.sync_with_size(&vctx, vid, Vec2::new(GEAR_MENU_W, target), work);
                    }
                    if close {
                        gear_open = false;
                    }
                });
                actions.append(&mut gear_actions);
                if let Some(pos) = open_lang_at {
                    self.submenu_target = Some(ui::SubmenuTarget {
                        kind: ui::SubmenuKind::Language,
                        note_id: String::new(),
                        pos: [pos[0] + GEAR_MENU_W, pos[1]],
                    });
                }
                if !gear_open {
                    self.gear_menu_target = None;
                    ui::viewport_fit::forget(&ctx, vid);
                    send_viewport_cmd_safe(&ctx, vid, egui::ViewportCommand::Close);
                }
            } else {
                self.gear_menu_target = None;
                let vid = ViewportId::from_hash_of("slipin_gear_menu");
                ui::viewport_fit::forget(&ctx, vid);
                send_viewport_cmd_safe(&ctx, vid, egui::ViewportCommand::Close);
            }
        }

        // 通用二级子菜单视口：语言 / 便签颜色 / 添加到便签场景，
        // 统一独立视口白卡 + 行尾矢量勾，不受父菜单窗口边界裁切。
        if let Some(target) = self.submenu_target.clone() {
            let vid = ViewportId::from_hash_of("slipin_submenu");
            let (sub_w, est_h, row_w) = match target.kind {
                ui::SubmenuKind::Language => (
                    LANG_MENU_W, 88.0, LANG_MENU_W - (ui::menu::POPUP_MARGIN_X * 2) as f32,
                ),
                ui::SubmenuKind::Color => (
                    ui::menu::SUBMENU_W + ui::menu::VIEWPORT_PAD,
                    crate::note::NoteColor::all().len() as f32 * ui::menu::MENU_ROW_H + 40.0,
                    ui::menu::SUBMENU_W,
                ),
                ui::SubmenuKind::Scene => (
                    ui::menu::SUBMENU_W + ui::menu::VIEWPORT_PAD,
                    crate::scene::MAX_SCENE_GROUPS as f32 * ui::menu::MENU_ROW_H + 40.0,
                    ui::menu::SUBMENU_W,
                ),
            };
            let place = ui::viewport_fit::place(
                &ctx,
                vid,
                ViewportBuilder::default()
                    .with_title(SUBMENU_TITLE)
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_transparent(true)
                    .with_active(true)
                    .with_taskbar(false)
                    .with_window_level(WindowLevel::AlwaysOnTop),
                Pos2::new(target.pos[0], target.pos[1]),
                Vec2::new(sub_w, est_h),
                work,
            );
            let builder = place.builder();

            // 子菜单内容预先拍成只读快照，避免视口闭包与 self 的可变借用冲突。
            let cur_lang = crate::i18n::current();
            let cur_color = self.notes.iter()
                .find(|n| n.id == target.note_id).map(|n| n.color);
            let mut scene_rows: Vec<(String, bool, bool)> = Vec::new();
            for gi in 0..crate::scene::MAX_SCENE_GROUPS {
                let in_group = self.scenes.groups.get(gi)
                    .map(|g| g.items.iter().any(|it| it.id == target.note_id))
                    .unwrap_or(false);
                let full = self.scenes.groups.get(gi)
                    .map(|g| g.items.len() >= crate::scene::MAX_SCENE_ITEMS)
                    .unwrap_or(false);
                scene_rows.push((
                    self.scenes.numbered_name(gi),
                    in_group,
                    in_group || !full,
                ));
            }

            let mut sub_open = true;
            let mut picked_lang: Option<crate::i18n::Lang> = None;
            let mut picked_color: Option<crate::note::NoteColor> = None;
            let mut picked_scene: Option<usize> = None;
            mark_shown_viewport(&ctx, vid);
            ctx.show_viewport_immediate(vid, builder, |vui, _class| {
                let vctx = vui.ctx().clone();
                if vctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    sub_open = false;
                }
                let full = vui.available_rect_before_wrap();
                let backdrop = vui.interact(
                    full,
                    egui::Id::unique("slipin_submenu_backdrop"),
                    egui::Sense::click(),
                );
                if backdrop.clicked() {
                    sub_open = false;
                }
                let mut content_h = 0.0_f32;
                egui::Window::new(format!("submenu_{}", self.menu_seq))
                    .title_bar(false)
                    .resizable(false)
                    .collapsible(false)
                    .anchor(egui::Align2::LEFT_TOP, Vec2::ZERO)
                    .frame(ui::menu::popup_frame())
                    .show(&vctx, |ui| {
                        ui.set_min_width(row_w);
                        match target.kind {
                            ui::SubmenuKind::Language => {
                                for lang in [crate::i18n::Lang::ZhCn, crate::i18n::Lang::En] {
                                    if crate::ui::menu::checked_menu_row(
                                        ui, lang.native_name(), cur_lang == lang, true, row_w,
                                    ).clicked() {
                                        picked_lang = Some(lang);
                                        sub_open = false;
                                    }
                                }
                            }
                            ui::SubmenuKind::Color => {
                                for c in crate::note::NoteColor::all() {
                                    if crate::ui::menu::checked_menu_row(
                                        ui, c.label(), cur_color == Some(c), true, row_w,
                                    ).clicked() {
                                        picked_color = Some(c);
                                        sub_open = false;
                                    }
                                }
                            }
                            ui::SubmenuKind::Scene => {
                                for (gi, (name, in_group, enabled)) in scene_rows.iter().enumerate() {
                                    if crate::ui::menu::checked_menu_row(
                                        ui, name, *in_group, *enabled, row_w,
                                    ).clicked() {
                                        picked_scene = Some(gi);
                                        sub_open = false;
                                    }
                                }
                            }
                        }
                        content_h = ui.min_rect().height();
                    });
                if content_h > 0.0 {
                    let h = content_h.ceil()
                        + (ui::menu::POPUP_MARGIN_Y * 2) as f32 + 4.0;
                    place.sync_with_size(&vctx, vid, Vec2::new(sub_w, h), work);
                }
            });
            if let Some(lang) = picked_lang {
                crate::i18n::set(lang);
                self.defaults.language = lang.code().to_owned();
                self.store.save_defaults(&self.defaults);
                apply_language_fonts(&ctx);
                self.rebuild_tray_menu();
                ctx.request_repaint();
            }
            if let Some(c) = picked_color {
                actions.push(NoteAction::SetColor(target.note_id.clone(), c));
            }
            if let Some(gi) = picked_scene {
                actions.push(NoteAction::ToggleNoteInScene(target.note_id.clone(), gi));
            }
            if !sub_open {
                self.submenu_target = None;
                ui::viewport_fit::forget(&ctx, vid);
                send_viewport_cmd_safe(&ctx, vid, egui::ViewportCommand::Close);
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
        // 更新对话框走独立视口：阶段切换时重建视口，避免透明视口残留上一阶段的像素。
        let upd = &self.update_worker.dialog;
        let update_sig = match &upd.phase {
            ui::update_view::UpdatePhase::Idle => 0,
            ui::update_view::UpdatePhase::Checking(_) => 1,
            ui::update_view::UpdatePhase::Available(_) => 2,
            ui::update_view::UpdatePhase::Downloading(_) => 3,
        } | if upd.notice.is_some() { 16 } else { 0 };
        if update_sig != self.update_dialog_sig {
            let old_vid = ViewportId::from_hash_of(("slipin_update_dialog", self.update_dialog_seq));
            send_viewport_cmd_safe(&ctx, old_vid, ViewportCommand::Close);
            self.update_dialog_seq += 1;
            self.update_dialog_sig = update_sig;
        }
        let update_open = upd.is_open();
        let any_dialog = self.finder_open
            || self.settings_target.is_some()
            || self.about_open
            || self.help_open
            || self.holidays_open
            || self.scene_manage_open
            || self.custom_reminder.is_some()
            || self.scene_snapshot_prompt.is_some()
            || self.config_recovery_notice.is_some()
            || rebind_open;
        let dialog_vid = ViewportId::from_hash_of("slipin_dialog");
        if any_dialog {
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
            if self.holidays_open {
                dw = dw.max(470.0);
                dh = dh.max(460.0);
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
            if self.scene_snapshot_prompt.is_some() {
                dw = dw.max(480.0);
                dh = dh.max(190.0);
            }
            if self.config_recovery_notice.is_some() {
                dw = dw.max(480.0);
                dh = dh.max(240.0);
            }
            if dw <= 0.0 {
                dw = 400.0;
                dh = 300.0;
            }
            let place = ui::viewport_fit::place(
                &ctx,
                dialog_vid,
                ViewportBuilder::default()
                    .with_title(crate::i18n::t("SliPin 设置"))
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_transparent(true)
                    .with_active(true)
                    .with_taskbar(false)
                    .with_window_level(WindowLevel::AlwaysOnTop),
                ui::viewport_fit::center(Vec2::new(dw, dh), work),
                Vec2::new(dw, dh),
                work,
            );
            let builder = place.builder();

            // 闭包里只改这些本地副本 + notes 的可变借用，避免与 self 其它字段重叠借用。
            let mut finder_open = self.finder_open;
            let mut finder_query = self.finder_query.clone();
            let mut about_open = self.about_open;
            let mut help_open = self.help_open;
            let mut holidays_open = self.holidays_open;
            let mut scene_manage_open = self.scene_manage_open;
            let mut custom_reminder = self.custom_reminder.clone();
            let mut settings_target = self.settings_target.clone();
            let mut scene_snapshot_prompt = self.scene_snapshot_prompt;
            let mut config_recovery_notice = self.config_recovery_notice.clone();
            let mut about_auto_check = self.defaults.auto_check_update;
            let notes = &mut self.notes;
            let scenes = &mut self.scenes;

            mark_shown_viewport(&ctx, dialog_vid);
            let mut dialog_actions = ctx.show_viewport_immediate(dialog_vid, builder, |vui, _class| {
                let mut a: Vec<NoteAction> = Vec::new();
                let vctx = vui.ctx();

                // Esc 统一取消并关闭最上层的一个弹窗；一帧只消费一次，
                // 避免同帧多个同开窗口一起消失。改绑/字段编辑态优先消费 Esc（见 hotkeys.rs）。
                let esc_pressed = vctx.input(|i| i.key_pressed(egui::Key::Escape));
                let esc_used = std::cell::Cell::new(false);

                // 收集当前打开的对话框窗口实际矩形，末尾回写视口尺寸使其贴合窗口，
                // 消除窗口四周多余的无用画布（与右键菜单/齿轮菜单同款做法）。
                let mut bounds: Option<egui::Rect> = None;

                // 「快捷键设置」窗口（状态在 ctx data 里，由 hotkeys 管理）。
                let hotkeys_was_open = crate::ui::hotkeys::settings_window_open(vctx);
                let (_close, shortcut_rect) = crate::ui::hotkeys::show_settings_window(vctx);
                if esc_pressed && hotkeys_was_open {
                    esc_used.set(true);
                }
                if let Some(r) = shortcut_rect {
                    bounds = Some(bounds.map_or(r, |b| b.union(r)));
                }

                // 便签中心（搜索）窗口
                if finder_open {
                    if esc_pressed && !esc_used.replace(true) {
                        finder_open = false;
                    }
                    let mut result_clicked = false;
                    let resp = egui::Window::new(crate::i18n::t("便签中心 · 搜索"))
                        .resizable(true)
                        .frame(ui::dialog_window_frame(vctx))
                        .title_frame(ui::dialog_title_frame(vctx))
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .default_size([420.0, 320.0])
                        .max_size(Vec2::new(
                            (work[2] - 16.0).max(240.0),
                            (work[3] - 16.0).max(200.0),
                        ))
                        .open(&mut finder_open)
                        .show(vctx, |w| {
                            w.label(crate::i18n::t("在所有便签中查找内容"));
                            let q = w.text_edit_singleline(&mut finder_query);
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
                    if result_clicked { finder_open = false; }
                }

                // 「便签设置」面板。
                if let Some(id) = settings_target.clone() {
                    if let Some(idx) = notes.iter().position(|n| n.id == id) {
                        let mut open = !(esc_pressed && !esc_used.replace(true));
                        let note = &mut notes[idx];
                        let resp = egui::Window::new(crate::i18n::t("便签设置"))
                            .id(egui::Id::unique(("slipin_note_settings", id.as_str())))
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
                    if esc_pressed && !esc_used.replace(true) {
                        about_open = false;
                    }
                    let resp = egui::Window::new(crate::i18n::t("关于 SliPin"))
                        .resizable(false)
                        .collapsible(false)
                        .frame(ui::dialog_window_frame(vctx))
                        .title_frame(ui::dialog_title_frame(vctx))
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .default_size([360.0, 250.0])
                        .open(&mut about_open)
                        .show(vctx, |w| {
                            let about_action = crate::ui::about_view::show(w, &mut about_auto_check);
                            if about_action.check_clicked {
                                a.push(NoteAction::CheckUpdate(true));
                            }
                            if about_action.auto_check_changed {
                                a.push(NoteAction::SetAutoCheckUpdate(about_auto_check));
                            }
                        });
                    if let Some(r) = resp.map(|r| r.response.rect) {
                        bounds = Some(bounds.map_or(r, |b| b.union(r)));
                    }
                }

                // 「自定义提醒」窗口：完整日期时间选择器。
                // 「节假日设置」打开时暂不绘制，避免两个同视口弹窗叠加（关闭后恢复输入状态）。
                if !holidays_open {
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
                        if esc_pressed {
                            esc_used.set(true);
                        }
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
                    if esc_pressed && !esc_used.replace(true) {
                        help_open = false;
                    }
                    let resp = egui::Window::new(crate::i18n::t("使用说明"))
                        .resizable(false)
                        .collapsible(false)
                        .frame(ui::dialog_window_frame(vctx))
                        .title_frame(ui::dialog_title_frame(vctx))
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .default_size([580.0, 660.0])
                        .max_size(Vec2::new(
                            (work[2] - 16.0).max(320.0),
                            (work[3] - 16.0).max(260.0),
                        ))
                        .open(&mut help_open)
                        .show(vctx, |w| {
                            crate::ui::help_view::show(w);
                        });
                    if let Some(r) = resp.map(|r| r.response.rect) {
                        bounds = Some(bounds.map_or(r, |b| b.union(r)));
                    }
                }
                }

                // 「节假日设置」窗口：编辑 exe 同目录的 holidays.yaml，保存即生效。
                if holidays_open {
                    if esc_pressed && !esc_used.replace(true) {
                        holidays_open = false;
                    }
                    let resp = egui::Window::new(crate::i18n::t("节假日设置"))
                        .resizable(false)
                        .collapsible(false)
                        .frame(ui::dialog_window_frame(vctx))
                        .title_frame(ui::dialog_title_frame(vctx))
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .default_size([460.0, 430.0])
                        .open(&mut holidays_open)
                        .show(vctx, |w| {
                            ui::holiday_view::show(w, &self.store.dir);
                        });
                    if let Some(r) = resp.map(|r| r.response.rect) {
                        bounds = Some(bounds.map_or(r, |b| b.union(r)));
                    }
                }

                // 「便签场景」管理窗口。
                if scene_manage_open {
                    // 改名输入态优先消费 Esc（撤销本次改名），不关闭窗口。
                    if esc_pressed && crate::ui::scene_view::rename_active(vctx) {
                        esc_used.set(true);
                    }
                    if esc_pressed && !esc_used.replace(true) {
                        scene_manage_open = false;
                    }
                    let resp = egui::Window::new(crate::i18n::t("便签场景"))
                        .id(egui::Id::unique("slipin_scene_manager"))
                        .resizable(true)
                        .frame(ui::dialog_window_frame(vctx))
                        .title_frame(ui::dialog_title_frame(vctx))
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .default_size([440.0, 520.0])
                        .max_size(Vec2::new(
                            (work[2] - 16.0).max(300.0),
                            (work[3] - 16.0).max(260.0),
                        ))
                        .open(&mut scene_manage_open)
                        .show(vctx, |w| {
                            crate::ui::scene_view::show(w, scenes, notes, &mut a);
                        });
                    if let Some(r) = resp.map(|r| r.response.rect) {
                        bounds = Some(bounds.map_or(r, |b| b.union(r)));
                    }
                }

                // 「更新场景快照？」确认窗口：收起时若组内便签状态已变化才出现。
                if let Some((gi, changed)) = scene_snapshot_prompt {
                    if esc_pressed && !esc_used.replace(true) {
                        scene_snapshot_prompt = None;
                    }
                    if scene_snapshot_prompt.is_some() {
                        let mut prompt_open = true;
                        let mut cancel = false;
                        let name = scenes.display_name(gi);
                        let resp = egui::Window::new(crate::i18n::t("更新场景快照？"))
                            .id(egui::Id::unique("slipin_scene_snapshot_prompt"))
                            .resizable(false)
                            .collapsible(false)
                            .frame(ui::dialog_window_frame(vctx))
                            .title_frame(ui::dialog_title_frame(vctx))
                            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                            .default_size([460.0, 180.0])
                            .open(&mut prompt_open)
                            .show(vctx, |w| {
                                w.vertical(|w| {
                                    w.set_max_width(440.0);
                                    w.add_space(4.0);
                                    w.label(crate::i18n::fmt(
                                        "场景「{}」中有 {} 张便签的状态已变化，是否更新该场景快照？",
                                        &[&name, &changed],
                                    ));
                                    w.add_space(10.0);
                                    w.horizontal(|w| {
                                        if w.button(crate::i18n::t("保存为新快照并收起")).clicked() {
                                            a.push(NoteAction::ConfirmSceneSnapshot(gi, true));
                                        }
                                        if w.button(crate::i18n::t("仅收起")).clicked() {
                                            a.push(NoteAction::ConfirmSceneSnapshot(gi, false));
                                        }
                                        if w.button(crate::i18n::t("取消")).clicked() {
                                            cancel = true;
                                        }
                                    });
                                });
                            });
                        if cancel || !prompt_open {
                            scene_snapshot_prompt = None;
                        }
                        if let Some(r) = resp.map(|r| r.response.rect) {
                            bounds = Some(bounds.map_or(r, |b| b.union(r)));
                        }
                    }
                }

                // 「配置文件已备份」：启动发现损坏配置时的一次性提示，告知备份文件名。
                if config_recovery_notice.is_some() && esc_pressed && !esc_used.replace(true) {
                    config_recovery_notice = None;
                }
                if let Some(backups) = &config_recovery_notice {
                    let mut notice_open = true;
                    let mut got_it = false;
                    let resp = egui::Window::new(crate::i18n::t("配置文件已备份"))
                        .id(egui::Id::unique("slipin_config_recovery_notice"))
                        .resizable(false)
                        .collapsible(false)
                        .frame(ui::dialog_window_frame(vctx))
                        .title_frame(ui::dialog_title_frame(vctx))
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .default_size([460.0, 200.0])
                        .open(&mut notice_open)
                        .show(vctx, |w| {
                            w.vertical(|w| {
                                w.set_max_width(440.0);
                                w.add_space(4.0);
                                w.label(crate::i18n::fmt(
                                    "检测到 {} 个损坏的配置文件，原件已作为备份保留，程序按默认设置启动：",
                                    &[&backups.len()],
                                ));
                                w.add_space(6.0);
                                for name in backups {
                                    w.label(name);
                                }
                                w.add_space(10.0);
                                if w.button(crate::i18n::t("知道了")).clicked() {
                                    got_it = true;
                                }
                            });
                        });
                    if got_it || !notice_open {
                        config_recovery_notice = None;
                    }
                    if let Some(r) = resp.map(|r| r.response.rect) {
                        bounds = Some(bounds.map_or(r, |b| b.union(r)));
                    }
                }

                // 视口尺寸贴合窗口实际矩形并夹进工作区（DPI 变化时同步重排）。
                if let Some(b) = bounds {
                    place.sync_with_size(vctx, dialog_vid, b.size(), work);
                }
                // 无边框对话框的原生拖动：标题栏中部叠透明拖动条，右侧给 × 留位。
                let drag_rect = egui::Rect::from_min_max(
                    egui::pos2(36.0, 0.0),
                    egui::pos2((place.size.x - 44.0).max(60.0), 30.0),
                );
                ui::viewport_fit::drag_bar(
                    vui,
                    drag_rect,
                    egui::Id::unique("slipin_dialog_drag"),
                    dialog_vid,
                );

                a
            });
            actions.append(&mut dialog_actions);

            // 把本地副本写回 self。
            self.finder_open = finder_open;
            self.finder_query = finder_query;
            self.about_open = about_open;
            self.help_open = help_open;
            self.holidays_open = holidays_open;
            self.scene_manage_open = scene_manage_open;
            self.custom_reminder = custom_reminder;
            self.settings_target = settings_target;
            self.scene_snapshot_prompt = scene_snapshot_prompt;
            self.config_recovery_notice = config_recovery_notice;

            // 全部关闭后显式关视口，避免 immediate viewport 残留最后一帧画布。
            let still_open = self.finder_open
                || self.settings_target.is_some()
                || self.about_open
                || self.help_open
                || self.scene_manage_open
                || self.custom_reminder.is_some()
                || self.scene_snapshot_prompt.is_some()
                || self.config_recovery_notice.is_some()
                || crate::ui::hotkeys::settings_window_open(&ctx);
            if !still_open {
                ui::viewport_fit::forget(&ctx, dialog_vid);
                send_viewport_cmd_safe(&ctx, dialog_vid, ViewportCommand::Close);
            }
        }

        // 「自动更新」独立视口：与设置/关于分开，切阶段时按代次重建以消除透明残影。
        let update_vid = ViewportId::from_hash_of(("slipin_update_dialog", self.update_dialog_seq));
        if update_open {
            let place = ui::viewport_fit::place(
                &ctx,
                update_vid,
                ViewportBuilder::default()
                    .with_title("SliPin::Update")
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_transparent(true)
                    .with_active(true)
                    .with_taskbar(false)
                    .with_window_level(WindowLevel::AlwaysOnTop),
                ui::viewport_fit::center(Vec2::new(460.0, 390.0), work),
                Vec2::new(460.0, 390.0),
                work,
            );
            let mut dlg = self.update_worker.dialog.clone();
            mark_shown_viewport(&ctx, update_vid);
            let update_actions =
                ctx.show_viewport_immediate(update_vid, place.builder(), |vui, _class| {
                    let actions = ui::update_view::show(vui.ctx(), &mut dlg);
                    ui::viewport_fit::drag_bar(
                        vui,
                        egui::Rect::from_min_max(
                            egui::pos2(36.0, 0.0),
                            egui::pos2((place.size.x - 44.0).max(60.0), 30.0),
                        ),
                        egui::Id::unique("slipin_update_drag"),
                        update_vid,
                    );
                    actions
                });
            place.sync(&ctx, update_vid, work);
            self.update_worker.dialog = dlg;
            for upd in update_actions {
                use ui::update_view::UpdateAction;
                actions.push(match upd {
                    UpdateAction::Download(release) => NoteAction::StartUpdateDownload(release),
                    UpdateAction::CancelDownload => NoteAction::CancelUpdateDownload,
                    UpdateAction::SetAutoCheck(on) => NoteAction::SetAutoCheckUpdate(on),
                    UpdateAction::SkipVersion(ver) => NoteAction::SkipUpdateVersion(ver),
                    UpdateAction::Snooze => NoteAction::SnoozeUpdate,
                    UpdateAction::DismissNotice => NoteAction::DismissUpdateNotice,
                });
            }
        }
        // 更新视口未打开时不发 Close：update_sig 变化处已按旧代次关闭过一次，
        // 每帧对未展示的 id 发 Close 会让 egui 隐式造窗并闪烁。

        // 「提醒清单」独立视口：宽 300 固定、高度随内容自适应，
        // 贴靠触发便签外侧 12px 并避让所有可见便签，不再屏幕居中。
        let list_vid = ViewportId::from_hash_of("slipin_reminder_list");
        if let Some(mut st) = self.reminder_list.clone() {
            let screen = work;
            let anchor = self.notes.iter().find(|n| n.id == st.owner).map(|n| (n.pos, n.size));
            let soon_win = store::sanitize_soon_window_minutes(self.defaults.soon_window_minutes);
            let soon_mode_now = crate::reminder::SoonMode::from_code(&self.defaults.soon_mode);
            let est_h = crate::ui::reminder_view::estimate_list_height(
                &self.notes, st.filter, soon_mode_now, soon_win,
                st.soon_edit.is_some(), st.sound_open,
            );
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
            let place = ui::viewport_fit::place(
                &ctx,
                list_vid,
                ViewportBuilder::default()
                    .with_title(crate::i18n::t("提醒清单"))
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_transparent(true)
                    .with_active(true)
                    .with_taskbar(false)
                    .with_window_level(WindowLevel::AlwaysOnTop),
                Pos2::new(pos[0], pos[1]),
                Vec2::new(crate::ui::reminder_view::LIST_WIDTH, est_h),
                work,
            );
            st.last_pos = Some([place.pos.x, place.pos.y]);
            let builder = place.builder();

            let mut list_open = true;
            let mut final_h = est_h;
            let notes = &mut self.notes;
            let fired = self.fired_reminders.clone();
            let sound = &mut self.defaults.reminder_sound;
            let snooze_minutes = &mut self.defaults.snooze_minutes;
            let soon_minutes = &mut self.defaults.soon_window_minutes;
            let mut soon_mode = crate::reminder::SoonMode::from_code(&self.defaults.soon_mode);
            let snooze_before = *snooze_minutes;
            let soon_before = *soon_minutes;
            let soon_mode_before = soon_mode;
            let sound_before = sound.clone();
            let mut settings_changed = false;
            mark_shown_viewport(&ctx, list_vid);
            let mut list_actions = ctx.show_viewport_immediate(list_vid, builder, |vui, _class| {
                let mut a: Vec<NoteAction> = Vec::new();
                let vctx = vui.ctx();
                if vui.input(|i| i.key_pressed(egui::Key::Escape)) && st.soon_edit.is_none() {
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
                        .frame(ui::menu::popup_frame())
                        .open(&mut win_open);
                    let actions_before = a.len();
                    win.show(vctx, |ui| {
                        if crate::ui::reminder_view::show_list(
                            ui,
                            notes,
                            &mut st,
                            &mut a,
                            sound,
                            snooze_minutes,
                            soon_minutes,
                            &mut soon_mode,
                            &fired,
                        ) {
                            list_open = false;
                        }
                        content_h = ui.min_rect().height();
                    });
                    *snooze_minutes = store::sanitize_snooze_minutes(*snooze_minutes);
                    *soon_minutes = store::sanitize_soon_window_minutes(*soon_minutes);
                    // 临期窗口编辑中只在内存实时预览；提交或取消（编辑态结束）后按与打开前的
                    // 实际差异写盘：取消会回滚到 soon_mode_before/soon_before，因此不写盘。
                    let soon_changed = st.soon_edit.is_none()
                        && (soon_mode != soon_mode_before || *soon_minutes != soon_before);
                    if *sound != sound_before || *snooze_minutes != snooze_before || soon_changed {
                        settings_changed = true;
                    }
                    self.defaults.soon_mode = soon_mode.code().to_owned();
                    // 清除类动作后保持清单打开以便连续清理；只有跳转/快捷设提醒/自定义
                    // 才随 show_list 的 close 一起关闭（Esc / × 也由 show_list 关闭）。
                    if a[actions_before..].iter().any(|act| {
                        matches!(
                            act,
                            NoteAction::FocusReminder(..)
                                | NoteAction::OpenCustomReminder(..)
                                | NoteAction::SetLineReminder(_, _, Some(_), _, _)
                        )
                    }) {
                        list_open = false;
                    }
                }
                if content_h > 0.0 {
                    let target = (content_h
                        + crate::ui::reminder_view::LIST_MARGIN_Y * 2.0
                        + 4.0)
                        .ceil();
                    place.sync_with_size(
                        vctx,
                        list_vid,
                        Vec2::new(crate::ui::reminder_view::LIST_WIDTH, target),
                        work,
                    );
                    final_h = target;
                }
                a
            });
            actions.append(&mut list_actions);
            if settings_changed {
                self.store.save_defaults(&self.defaults);
            }
            if !list_open {
                self.reminder_list = None;
                ui::viewport_fit::forget(&ctx, list_vid);
                send_viewport_cmd_safe(&ctx, list_vid, ViewportCommand::Close);
            } else {
                // 视口高度按内容收紧后，按真实高度重算贴靠位置（清单在锚点上方时尤其重要）。
                if (final_h - est_h).abs() > 3.0 {
                    if let Some((p, s)) = anchor {
                        let np = crate::ui::reminder_view::list_position(
                            p, s, [crate::ui::reminder_view::LIST_WIDTH, final_h], &self.notes, screen,
                        );
                        let adjusted = ui::viewport_fit::place(
                            &ctx,
                            list_vid,
                            ViewportBuilder::default(),
                            Pos2::new(np[0], np[1]),
                            Vec2::new(crate::ui::reminder_view::LIST_WIDTH, final_h),
                            work,
                        );
                        adjusted.sync_with_size(
                            &ctx,
                            list_vid,
                            Vec2::new(crate::ui::reminder_view::LIST_WIDTH, final_h),
                            work,
                        );
                        st.last_pos = Some([adjusted.pos.x, adjusted.pos.y]);
                    }
                }
                self.reminder_list = Some(st);
            }
        }

        // 「到期提醒」自绘弹窗视口：替代原生 MessageBox，支持「知道了 / 稍后提醒」。
        let popup_vid = ViewportId::from_hash_of("slipin_reminder_popup");
        if let Some(mut popup) = self.reminder_popup.clone() {
            let est_h = ui::reminder_popup::estimate_height(popup.items.len());
            let place = ui::viewport_fit::place(
                &ctx,
                popup_vid,
                ViewportBuilder::default()
                    .with_title(crate::i18n::t("便签提醒"))
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_transparent(true)
                    .with_active(true)
                    .with_taskbar(false)
                    .with_window_level(WindowLevel::AlwaysOnTop),
                ui::viewport_fit::center(Vec2::new(ui::reminder_popup::POPUP_WIDTH, est_h), work),
                Vec2::new(ui::reminder_popup::POPUP_WIDTH, est_h),
                work,
            );
            let snooze_mins = store::sanitize_snooze_minutes(self.defaults.snooze_minutes);
            let mut popup_closed = false;
            mark_shown_viewport(&ctx, popup_vid);
            let mut popup_actions = ctx.show_viewport_immediate(popup_vid, place.builder(), |vui, _class| {
                let mut a = Vec::new();
                let vctx = vui.ctx();
                let mut content_h = 0.0_f32;
                egui::Window::new("reminder_popup_panel")
                    .title_bar(false)
                    .resizable(false)
                    .collapsible(false)
                    .anchor(egui::Align2::LEFT_TOP, Vec2::ZERO)
                    .frame(ui::menu::popup_frame())
                    .show(vctx, |ui| {
                        if ui::reminder_popup::show(ui, &mut popup, snooze_mins, &mut a) {
                            popup_closed = true;
                        }
                        content_h = ui.min_rect().height();
                    });
                if content_h > 0.0 {
                    let target = (content_h
                        + ui::reminder_popup::POPUP_MARGIN_Y * 2.0
                        + 4.0).ceil();
                    place.sync_with_size(
                        vctx,
                        popup_vid,
                        Vec2::new(ui::reminder_popup::POPUP_WIDTH, target),
                        work,
                    );
                }
                a
            });
            // 注意：Vec::append 会清空源向量，先记录是否产生了动作再 append。
            let had_popup_actions = !popup_actions.is_empty();
            actions.append(&mut popup_actions);
            // 动作交给 apply_actions 消费其中的 items；无动作时（异常空列表）才在此直接关闭。
            if popup_closed && !had_popup_actions {
                self.reminder_popup = None;
                ui::viewport_fit::forget(&ctx, popup_vid);
                send_viewport_cmd_safe(&ctx, popup_vid, ViewportCommand::Close);
            }
        }

        // 「回收站」独立视口：固定 340 宽、高度随条目自适应，
        // 贴靠第一张可见便签外侧并避让其它便签（与提醒清单同款贴靠算法）。
        let trash_vid = ViewportId::from_hash_of("slipin_trash");
        if let Some(mut st) = self.trash_view.clone() {
            let screen = work;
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
            let place = ui::viewport_fit::place(
                &ctx,
                trash_vid,
                ViewportBuilder::default()
                    .with_title(crate::i18n::t("回收站"))
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_transparent(true)
                    .with_active(true)
                    .with_taskbar(false)
                    .with_window_level(WindowLevel::AlwaysOnTop),
                Pos2::new(pos[0], pos[1]),
                Vec2::new(ui::trash_view::TRASH_WIDTH, est_h),
                work,
            );
            st.last_pos = Some([place.pos.x, place.pos.y]);
            let builder = place.builder();

            let mut trash_open = true;
            let mut final_h = est_h;
            mark_shown_viewport(&ctx, trash_vid);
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
                        .frame(ui::menu::popup_frame())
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
                    place.sync_with_size(
                        vctx,
                        trash_vid,
                        Vec2::new(ui::trash_view::TRASH_WIDTH, target),
                        work,
                    );
                    final_h = target;
                }
                a
            });
            actions.append(&mut trash_actions);
            if !trash_open {
                self.trash_view = None;
                ui::viewport_fit::forget(&ctx, trash_vid);
                send_viewport_cmd_safe(&ctx, trash_vid, ViewportCommand::Close);
            } else {
                if (final_h - est_h).abs() > 3.0 {
                    if let Some((p, s)) = anchor {
                        let np = crate::ui::reminder_view::list_position(
                            p, s,
                            [ui::trash_view::TRASH_WIDTH, final_h],
                            &self.notes, screen,
                        );
                        let adjusted = ui::viewport_fit::place(
                            &ctx,
                            trash_vid,
                            ViewportBuilder::default(),
                            Pos2::new(np[0], np[1]),
                            Vec2::new(ui::trash_view::TRASH_WIDTH, final_h),
                            work,
                        );
                        adjusted.sync_with_size(
                            &ctx,
                            trash_vid,
                            Vec2::new(ui::trash_view::TRASH_WIDTH, final_h),
                            work,
                        );
                        st.last_pos = Some([adjusted.pos.x, adjusted.pos.y]);
                    }
                }
                self.trash_view = Some(st);
            }
        }

        // 「删除确认 / 已移到回收站」独立提示视口：不随被删便签一起消失。
        let toast_vid = ViewportId::from_hash_of("slipin_delete_toast");
        if let Some(until) = self.delete_notice_until {
            let [sx, sy, sw, sh] = work;
            let anchor = self.delete_toast_pos.unwrap_or([sx + sw * 0.5 - 116.0, sy + sh * 0.5 - 26.0]);
            let place = ui::viewport_fit::place(
                &ctx,
                toast_vid,
                ViewportBuilder::default()
                    .with_title(crate::i18n::t("提示"))
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_transparent(true)
                    .with_active(true)
                    .with_taskbar(false)
                    .with_window_level(WindowLevel::AlwaysOnTop),
                Pos2::new(anchor[0], anchor[1]),
                Vec2::new(232.0, 52.0),
                work,
            );
            let builder = place.builder();

            let mut view_trash = false;
            let pending = self.pending_delete.is_some();
            let save_failed = self.delete_save_failed;
            mark_shown_viewport(&ctx, toast_vid);
            let mut toast_actions = ctx.show_viewport_immediate(toast_vid, builder, |vui, _class| {
                let mut a = Vec::new();
                egui::Window::new("delete_toast_panel")
                    .title_bar(false)
                    .resizable(false)
                    .collapsible(false)
                    .anchor(egui::Align2::LEFT_TOP, Vec2::ZERO)
                    .frame(ui::menu::popup_frame_with_fill(
                        egui::Color32::from_rgb(255, 250, 232),
                    ))
                    .show(vui.ctx(), |ui| {
                        if pending {
                            ui.colored_label(
                                egui::Color32::from_rgb(120, 86, 20),
                                RichText::new(crate::i18n::t("3 秒内再点一次删除以确认"))
                                    .size(14.0)
                                    .strong(),
                            );
                        } else if save_failed {
                            ui.colored_label(
                                egui::Color32::from_rgb(120, 86, 20),
                                RichText::new(crate::i18n::t("保存失败，将自动重试")).size(14.0).strong(),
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
            place.sync(&ctx, toast_vid, work);
            if view_trash || Instant::now() >= until {
                self.delete_notice_until = None;
                self.delete_toast_pos = None;
                self.delete_save_failed = false;
                if view_trash {
                    self.pending_delete = None;
                }
                ui::viewport_fit::forget(&ctx, toast_vid);
                send_viewport_cmd_safe(&ctx, toast_vid, ViewportCommand::Close);
            }
        }

        // 「已保存正在编辑的便签」3 秒轻提示：独立视口，全部便签隐藏时也能看到。
        let scene_toast_vid = ViewportId::from_hash_of("slipin_scene_toast");
        if let Some((until, saved)) = self.scene_notice_until {
            let [sx, sy, sw, sh] = work;
            let place = ui::viewport_fit::place(
                &ctx,
                scene_toast_vid,
                ViewportBuilder::default()
                    .with_title(crate::i18n::t("提示"))
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_transparent(true)
                    .with_active(true)
                    .with_taskbar(false)
                    .with_window_level(WindowLevel::AlwaysOnTop),
                Pos2::new(sx + (sw - 300.0) * 0.5, sy + sh - 120.0),
                Vec2::new(300.0, 52.0),
                work,
            );
            let builder = place.builder();
            mark_shown_viewport(&ctx, scene_toast_vid);
            let _ = ctx.show_viewport_immediate(scene_toast_vid, builder, |vui, _class| {
                egui::Window::new("scene_toast_panel")
                    .title_bar(false)
                    .resizable(false)
                    .collapsible(false)
                    .anchor(egui::Align2::LEFT_TOP, Vec2::ZERO)
                    .frame(ui::menu::popup_frame_with_fill(
                        egui::Color32::from_rgb(255, 250, 232),
                    ))
                    .show(vui.ctx(), |ui| {
                        ui.colored_label(
                            egui::Color32::from_rgb(120, 86, 20),
                            RichText::new(crate::i18n::fmt(
                                "已保存 {} 张正在编辑的便签",
                                &[&saved],
                            ))
                            .size(13.0)
                            .strong(),
                        );
                    });
            });
            place.sync(&ctx, scene_toast_vid, work);
            if Instant::now() >= until {
                self.scene_notice_until = None;
                ui::viewport_fit::forget(&ctx, scene_toast_vid);
                send_viewport_cmd_safe(&ctx, scene_toast_vid, ViewportCommand::Close);
            }
        }

        self.apply_actions(actions, &ctx);

        // 缩放/分辨率变化后的夹取与复验放在根视口末尾：此时本帧所有视口都已登记，
        // send_viewport_cmd_safe 才能识别到便签视口，不会漏发 OuterPosition。
        if ui::viewport_fit::note_reflow_pending(&ctx) {
            let mut moved: Vec<(String, [f32; 2])> = Vec::new();
            let mut any_window = false;
            for n in &self.notes {
                if n.hidden {
                    continue;
                }
                let hwnd = win32::find_window(&n.window_title());
                if let Some(origin) = win32::window_origin_physical(hwnd) {
                    any_window = true;
                    let np = ui::viewport_fit::fit_note_pos(origin, n.pos, n.size);
                    if (np[0] - n.pos[0]).abs() > 0.5 || (np[1] - n.pos[1]).abs() > 0.5 {
                        moved.push((n.id.clone(), np));
                    }
                }
            }
            // 启动首帧根视口早于便签视口：没有 HWND 时保留 pending，下一帧重试。
            if any_window {
                let mut targets = HashMap::new();
                let mut changed = false;
                for (id, np) in moved {
                    if let Some(n) = self.note_mut(&id) {
                        n.pos = np;
                    }
                    targets.insert(id.clone(), np);
                    let vid = ViewportId::from_hash_of(id.as_str());
                    send_viewport_cmd_safe(
                        &ctx,
                        vid,
                        ViewportCommand::OuterPosition(Pos2::new(np[0], np[1])),
                    );
                    changed = true;
                }
                // 复验期继续冻结几何回写并持续重发命令，防止窗口被重置到默认位置。
                ui::viewport_fit::begin_note_reflow_verify(
                    &ctx,
                    targets,
                    Instant::now() + ui::viewport_fit::NOTE_VERIFY,
                );
                if changed {
                    self.mark_dirty();
                }
            }
        } else {
            // 复验期：窗口若还没到夹取目标就重发 OuterPosition；全部到位则解除冻结。
            let targets = ui::viewport_fit::note_reflow_targets(&ctx);
            if !targets.is_empty() {
                let mut all_ok = true;
                for (id, np) in &targets {
                    let hwnd = win32::find_window(&format!("SliPin::Note::{id}"));
                    let ok = win32::window_origin_physical(hwnd)
                        .is_some_and(|o| (o[0] - np[0]).abs() <= 2.0 && (o[1] - np[1]).abs() <= 2.0);
                    if ok {
                        let vid = ViewportId::from_hash_of(id.as_str());
                        send_viewport_cmd_safe(
                            &ctx,
                            vid,
                            ViewportCommand::OuterPosition(Pos2::new(np[0], np[1])),
                        );
                    } else {
                        all_ok = false;
                    }
                }
                if all_ok {
                    ui::viewport_fit::finish_note_reflow_verify(&ctx);
                }
            }
        }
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

    // ---- 「便签场景」子菜单：5 组 + 管理入口 ----
    let scene_sub = Submenu::with_id("scene_root", crate::i18n::t("便签场景"), true);
    let mut scene_items: Vec<MenuItem> = Vec::new();
    for i in 0..crate::scene::MAX_SCENE_GROUPS {
        let configured = scenes.groups.get(i).is_some_and(|g| !g.items.is_empty());
        let label = scenes.numbered_name(i);
        let name = if configured {
            label
        } else {
            crate::i18n::fmt("{} · 未设置", &[&label])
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
