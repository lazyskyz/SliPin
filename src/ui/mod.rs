//! UI 层：每张便签 = 一个 eframe 原生视口（viewport）。
//! 展示态平时零工具栏，鼠标悬停浮出顶部工具条；编辑态再加底部格式栏。

pub mod about_view;
pub mod editor_view;
pub mod fonts;
pub mod help_view;
pub mod holiday_view;
pub mod hotkeys;
pub mod icon_paths;
pub mod icons;
pub mod markdown;
pub mod menu;
pub mod note_view;
pub mod reminder_popup;
pub mod reminder_view;
pub mod rich_edit;
pub mod scene_view;
pub mod settings_view;
pub mod table_edit;
pub mod trash_view;
pub mod update_view;
pub mod viewport_fit;

use crate::note::NoteColor;
use egui::Color32;

/// 行内提醒标记（`@时间 [重复规则]`）的弱化字号比与最小字号：
/// 展示态、编辑态与提醒清单共用，标记清楚可读但不抢正文风头。
pub const REMINDER_MARK_SIZE_RATIO: f32 = 0.78;
pub const REMINDER_MARK_MIN_SIZE: f32 = 10.5;

/// 提醒标记字号：随正文与全局缩放同比缩小，设下限防极端缩放下糊掉。
pub fn reminder_mark_font_size(body_size: f32) -> f32 {
    (body_size * REMINDER_MARK_SIZE_RATIO).max(REMINDER_MARK_MIN_SIZE)
}

/// 提醒标记墨色：浅纸黑墨降到 55% 不透明度呈柔灰；
/// 深纸白墨降到 80%，保证钴蓝/酒红纸面上仍清晰。
pub fn reminder_mark_color(ink: Color32) -> Color32 {
    let light_ink = ink.r() > 128 || ink.g() > 128 || ink.b() > 128;
    ink.gamma_multiply(if light_ink { 0.80 } else { 0.55 })
}

/// 提醒清单里重复规则徽标的弱化蓝：在正文弱色上混入少量蓝，
/// 保留「循环」辨识度但不像原亮蓝那样抢眼。
pub fn reminder_rule_color(ink: Color32) -> Color32 {
    reminder_mark_color(ink).lerp_to_gamma(Color32::from_rgb(48, 110, 170), 0.35)
}

/// 编辑态右键菜单的编辑命令：菜单画在独立视口，需经 ctx data 送回便签视口的 TextEdit。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditCommand {
    #[default]
    Copy,
    Cut,
    Paste,
    SelectAll,
}

/// 二级子菜单种类：语言 / 便签颜色 / 添加到便签场景，共用同一套独立视口白卡。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SubmenuKind {
    Language,
    Color,
    Scene,
}

/// 二级子菜单的打开请求：作用便签 + 屏幕坐标。
#[derive(Clone, Debug)]
pub(crate) struct SubmenuTarget {
    pub kind: SubmenuKind,
    /// Color / Scene 作用的便签 id；Language 为空串。
    pub note_id: String,
    pub pos: [f32; 2],
}

/// 对话框窗口专用的标题栏 frame：把 title_frame 顶部内边距归零。
///
/// egui 默认 title_frame 顶部约 8px 的 inner_margin 会露出 window_frame 的浅色底，
/// 在标题栏上方形成一条多余的白色衬底带。归零后标题栏背景直接贴到窗口顶边。
pub fn dialog_title_frame(ctx: &egui::Context) -> egui::Frame {
    let style = ctx.style_of(ctx.theme());
    let base = egui::Frame::window(&style);
    // 顶部/左右/底部 margin 全归零：标题栏背景直接铺到窗口内边缘，
    // 不再露出 window_frame 的浅色底形成白带。
    base.inner_margin(egui::Margin::ZERO)
}

/// 对话框窗口的外框：左右 8px，顶部收紧到 2px 避免标题栏上方露出白带，
/// 底部留 8px 与左右协调，避免最后一块内容贴边。
pub fn dialog_window_frame(ctx: &egui::Context) -> egui::Frame {
    let style = ctx.style_of(ctx.theme());
    let base = egui::Frame::window(&style);
    base.inner_margin(egui::Margin {
        left: 8,
        right: 8,
        top: 2,
        bottom: 8,
    })
}

/// 视口 UI 回调产生的动作，交回 `App` 统一处理（避免在视口闭包里改动全局状态）。
#[derive(Clone, Debug)]
pub enum NoteAction {
    /// 进入编辑态。
    Edit(String),
    /// 完成编辑：重编号 + 保存 + 回展示态。
    FinishEdit(String),
    /// 隐藏到托盘。
    Hide(String),
    /// 显示全部 / 全部隐藏。
    ShowAll,
    HideAll,
    /// 锁定 / 解除锁定到桌面。
    SetLocked(String, bool),
    /// 临时提起态退回桌面：还原原坐标并压回桌面底层，不改 locked 存档。
    ExitPeek,
    /// 窗口置顶开关。
    SetTopmost(String, bool),
    /// 切换便签颜色。
    SetColor(String, NoteColor),
    /// 新建便签。
    New,
    /// 删除便签（工具栏垃圾桶入口：3 秒内连点确认后移入回收站，7 天后自动彻底删除）。
    Delete(String),
    /// 删除便签（右键菜单 / 快捷键入口：单次触发即移入回收站，7 天后自动彻底删除）。
    DeleteImmediate(String),
    /// 打开回收站窗口。
    OpenTrash,
    /// 从回收站还原一条或多条便签。
    RestoreTrash(Vec<String>),
    /// 彻底删除回收站中的一条或多条便签。
    PurgeTrash(Vec<String>),
    /// 清空回收站。
    ClearTrash,
    /// 开机自启开关。
    Autostart(bool),
    /// 退出程序。
    Quit,
    /// 正文被修改（触发防抖保存 + 更新修改时间）。携带便签 id。
    TextChanged(String),
    // ---- 便签标题 ----
    /// 重命名便签（便签 id、新标题）。
    RenameNote(String, String),
    /// 点击左上角便签名：直接打开该便签的重命名输入态。
    StartRename(String),
    // ---- 行内提醒 ----
    /// 在指定正文行写入或清除 `@时间`（Unix 秒；None 表示清除该行）。
    /// `repeat` 为 Some 时写入 `@锚点 <规则>` 循环标记；
    /// 末位 `focus_minutes` 为 true 时，写入后把便签切到编辑态并选中标记里的两位分钟，
    /// 方便直接改分钟（提醒清单里的相对/次日预设用）。
    SetLineReminder(String, usize, Option<u64>, bool, Option<crate::reminder::Recurrence>),
    /// 去掉指定行的重复规则尾巴，保留绝对锚点（退化为一次性提醒）。
    StopRecurrence(String, usize),
    /// 打开自定义日期时间选择器（目标便签 id、行号）。
    OpenCustomReminder(String, usize),
    /// 打开提醒清单汇总窗口（触发铃铛的便签 id、光标行号）。
    OpenReminderList(String, usize),
    /// 从提醒清单跳转到某条提醒（便签 id、行号）。
    FocusReminder(String, usize),
    /// 清除指定便签某行上的 `@时间` 标记。
    ClearLineReminder(String, usize),
    /// 确认已接收当前提醒弹窗中的全部条目（写入 fired，不再重复弹）。
    ReminderAcknowledge,
    /// 当前提醒弹窗中的全部条目按「稍后提醒时长」顺延重响。
    ReminderSnooze,
    /// 汇总弹窗中仅对某一条执行「稍后提醒」。
    ReminderSnoozeOne(String, u64, usize),
    // ---- 编辑辅助 ----
    /// 字体缩放步数（每步 10%，Windows 记事本规则：Ctrl+滚轮 / Ctrl+±）。
    FontZoom(i32),
    /// 恢复默认字号（Ctrl+0 = 100%）。
    FontZoomReset,
    // ---- 便签中心 ----
    OpenFinder,
    // ---- 正文可见 ----
    /// 切换正文可见/不可见（眼睛斜线按钮）。
    ToggleContentVisible(String),
    /// 字体/字号等样式已改：按需加载字体并触发持久化。
    StyleChanged(String),
    // ---- 独立右键菜单 ----
    /// 在某便签上右键：打开一个不受便签窗口大小限制的独立菜单视口。
    OpenMenu(String),
    /// 点齿轮按钮：打开独立齿轮菜单视口（便签小窗口会裁掉 MenuButton 弹层）。
    OpenGearMenu(String),
    /// 左键点击了便签：关闭当前打开的右键菜单（点菜单外关闭）。
    DismissMenu,
    // ---- 齿轮设置菜单（新功能入口）----
    /// 打开「便签设置」面板（字体/字号/颜色/行间距/透明度/尺寸），携带目标便签 id。
    OpenSettings(String),
    /// 打开「快捷键设置」窗口。
    OpenShortcuts,
    /// 打开「节假日设置」窗口（全局，编辑 holidays.yaml）。
    OpenHolidays,
    /// 打开「使用说明」窗口。
    OpenHelp,
    /// 打开「关于」窗口。
    OpenAbout,
    // ---- 便签场景 ----
    /// 打开「便签场景」管理窗口。
    OpenSceneManager,
    /// 打开/收起第 N 组场景（0..4，对应 Ctrl+Alt+1~5，同键切换）。
    OpenScene(usize),
    /// 设置「呼出场景时隐藏其他便签」开关。
    SetHideOthersOnOpen(bool),
    /// 收起第 N 组场景前确认是否用当前状态刷新快照（idx、是否刷新并收起）。
    ConfirmSceneSnapshot(usize, bool),
    /// 用当前便签的勾选状态保存第 N 组场景快照。
    SaveScene(usize),
    /// 清空第 N 组场景。
    ClearScene(usize),
    /// 重命名第 N 组场景。
    RenameScene(usize, String),
    /// 显示单个便签（托盘菜单「打开便签」项）。
    ShowNote(String),
    /// 把便签加入/移出第 N 组场景（右键菜单「添加到场景」）。
    ToggleNoteInScene(String, usize),
    /// 编辑态右键菜单的编辑命令，跨视口送回便签 TextEdit 执行。
    EditCommand(String, crate::ui::EditCommand),
    // ---- 自动更新 ----
    /// 检查新版本（manual=true 时失败给出提示）。
    CheckUpdate(bool),
    /// 下载并校验新版本，随后启动 helper 替换 exe。
    StartUpdateDownload(crate::update::ReleaseInfo),
    /// 取消正在进行的更新下载，丢弃旧代次的落盘结果。
    CancelUpdateDownload,
    /// 设置「自动检查更新」开关并写盘。
    SetAutoCheckUpdate(bool),
    /// 跳过指定版本并写盘。
    SkipUpdateVersion(String),
    /// 本次会话稍后再提醒更新。
    SnoozeUpdate,
    /// 关闭一次性更新提示。
    DismissUpdateNotice,
}
