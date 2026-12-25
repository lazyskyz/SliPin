//! UI 层：每张便签 = 一个 eframe 原生视口（viewport）。
//! 展示态平时零工具栏，鼠标悬停浮出顶部工具条；编辑态再加底部格式栏。

pub mod about_view;
pub mod editor_view;
pub mod fonts;
pub mod help_view;
pub mod hotkeys;
pub mod icon_paths;
pub mod icons;
pub mod markdown;
pub mod menu;
pub mod note_view;
pub mod reminder_view;
pub mod rich_edit;
pub mod scene_view;
pub mod settings_view;
pub mod table_edit;
pub mod trash_view;

use crate::note::NoteColor;

/// 编辑态右键菜单的编辑命令：菜单画在独立视口，需经 ctx data 送回便签视口的 TextEdit。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditCommand {
    #[default]
    Copy,
    Cut,
    Paste,
    SelectAll,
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
    // ---- 行内提醒 ----
    /// 在指定正文行写入或清除 `@时间`（Unix 秒；None 表示清除该行）。
    SetLineReminder(String, usize, Option<u64>),
    /// 打开自定义日期时间选择器（目标便签 id、行号）。
    OpenCustomReminder(String, usize),
    /// 打开提醒清单汇总窗口（触发铃铛的便签 id、光标行号）。
    OpenReminderList(String, usize),
    /// 从提醒清单跳转到某条提醒（便签 id、行号）。
    FocusReminder(String, usize),
    /// 清除指定便签某行上的 `@时间` 标记。
    ClearLineReminder(String, usize),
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
    /// 打开「使用说明」窗口。
    OpenHelp,
    /// 打开「关于」窗口。
    OpenAbout,
    // ---- 便签场景 ----
    /// 打开「便签场景」管理窗口。
    OpenSceneManager,
    /// 打开第 N 组场景（0..3，对应 Ctrl+Alt+1~4）。
    OpenScene(usize),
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
}
