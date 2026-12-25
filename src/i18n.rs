//! 界面多语言：以现有中文文案为 key，英文表给出对应译文。
//! 中文态直接返回 key 本身，因此中文界面零改动；未收录的 key 回退中文。

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    ZhCn,
    En,
}

impl Lang {
    pub fn from_code(code: &str) -> Self {
        if code.eq_ignore_ascii_case("en") {
            Lang::En
        } else {
            Lang::ZhCn
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::ZhCn => "zh-cn",
            Lang::En => "en",
        }
    }

    /// 语言名始终以各自母语显示。
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::ZhCn => "简体中文",
            Lang::En => "English",
        }
    }
}

/// 品牌 Slogan，中英同句，不随语言切换。
pub const SLOGAN: &str = "Slip it. Pin it.";

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn current() -> Lang {
    if LANG.load(Ordering::Relaxed) == 1 {
        Lang::En
    } else {
        Lang::ZhCn
    }
}

pub fn set(lang: Lang) {
    LANG.store(match lang {
        Lang::ZhCn => 0,
        Lang::En => 1,
    }, Ordering::Relaxed);
}

/// 取当前语言的界面文案；英文缺失时回退中文，保证不出现空白。
pub fn t(zh: &'static str) -> &'static str {
    if current() == Lang::ZhCn {
        return zh;
    }
    en(zh).unwrap_or(zh)
}

/// 带 `{}` 占位符的模板替换；按出现顺序消费 args。
pub fn fmt(zh: &'static str, args: &[&dyn std::fmt::Display]) -> String {
    let mut out = String::new();
    let mut rest = t(zh);
    let mut it = args.iter();
    while let Some(pos) = rest.find("{}") {
        out.push_str(&rest[..pos]);
        if let Some(a) = it.next() {
            use std::fmt::Write;
            let _ = write!(out, "{a}");
        }
        rest = &rest[pos + 2..];
    }
    out.push_str(rest);
    out
}

/// 英文译文表。占位符 `{}` 的数量与顺序必须与中文一致。
fn en(zh: &'static str) -> Option<&'static str> {
    Some(match zh {
        // ---- 通用 ----
        "确定" => "OK",
        "取消" => "Cancel",
        "应用" => "Apply",
        "打开" => "Open",
        "清空" => "Clear",
        "无标题" => "Untitled",
        "（暂无便签）" => "(No notes yet)",
        "（空便签 · 单击编辑）" => "(Empty note · Click to edit)",
        "（空便签）" => "(Empty note)",
        "[图片] " => "[Image] ",
        "恢复默认" => "Reset to Defaults",
        "按下按键…" => "Press keys…",
        "已更新" => "Updated",
        "点击改绑「{}」" => "Click to rebind \"{}\"",
        "请按下新的组合键（Esc 取消）" => "Press a new key combination (Esc to cancel)",
        "点右侧键位按钮即可改绑" => "Click a shortcut button on the right to rebind",
        "与「{}」冲突，请换一个组合" => "Conflicts with \"{}\". Choose a different combination.",
        "3 秒内再点一次删除以确认" => "Click Delete again within 3 seconds to confirm",
        "已移到回收站" => "Moved to Trash",
        "查看" => "View",
        "提示" => "Notice",
        "{}：{}" => "{}: {}",

        // ---- 托盘 / 窗口标题 ----
        "SliPin - 桌面便签" => "SliPin - Desktop Notes",
        "菜单" => "Menu",
        "设置菜单" => "Settings Menu",
        "SliPin 设置" => "SliPin Settings",
        "便签中心 · 搜索" => "Search Notes",
        "在所有便签中查找内容" => "Search across all notes",
        "便签设置" => "Note Settings",
        "快捷键设置" => "Shortcut Settings",
        "临时提起便签" => "Peek at Pinned Notes",
        "双击选定修饰键临时提起已钉便签，按退回键恢复桌面原位置" => "Double-tap the selected modifier key to temporarily raise pinned notes; press the restore key to return them to their original desktop position",
        "双击提起键" => "Double-Tap Key",
        "双击间隔" => "Double-Tap Interval",
        "退回桌面键" => "Restore Key",
        "关于 SliPin" => "About SliPin",
        "版本 {} · 贴桌面的便携便签" => "Version {} · Portable desktop sticky notes",
        "作者 {}   ·   开源许可 MIT" => "Author {}   ·   License MIT",
        "便签场景" => "Note Workspaces",
        "场景 {}" => "Workspace {}",
        "场景 {} —— 点此改名" => "Workspace {} — Click to rename",
        "{}  (Ctrl+Alt+{}) · 未设置" => "{}  (Ctrl+Alt+{}) · Not set",

        // ---- 齿轮菜单 ----
        "便签设置…" => "Note Settings…",
        "快捷键设置…" => "Shortcut Settings…",
        "使用说明…" => "User Guide…",
        "使用说明" => "User Guide",
        "关于…" => "About…",
        "语言" => "Language",
        "设置（便签 / 字体 / 快捷键 / 使用说明 / 关于）" => "Settings (Note / Font / Shortcuts / User Guide / About)",

        // ---- 右键菜单 ----
        "提醒已到期" => "Reminder due",
        "{} 分钟后" => "In {} min",
        "{} 小时后" => "In {} hr",
        "便签提醒：{}" => "Note Reminder: {}",
        "重命名便签" => "Rename Note",
        "重命名便签…" => "Rename Note…",
        "便签 {} / {}" => "Note {} / {}",
        "复制" => "Copy",
        "剪切" => "Cut",
        "粘贴" => "Paste",
        "全选" => "Select All",
        "完成编辑（保存）" => "Finish Editing (Save)",
        "编辑内容…" => "Edit Content…",
        "隐藏到托盘" => "Hide to Tray",
        "取消钉到桌面" => "Unpin from Desktop",
        "钉到桌面上（Win+D 不隐藏）" => "Pin to Desktop (Unaffected by Win+D)",
        "取消窗口置顶" => "Turn Off Always on Top",
        "窗口置顶" => "Always on Top",
        "便签颜色" => "Note Color",
        "添加到便签场景" => "Add to Note Workspace",
        "便签中心（搜索）" => "Search Notes",
        "显示全部便签" => "Show All Notes",
        "全部隐藏" => "Hide All",
        "开机自动启动" => "Start with Windows",
        "删除此便签" => "Delete This Note",
        "回收站 ({})" => "Trash ({})",
        "回收站" => "Trash",
        "回收站为空" => "Trash is empty",
        "共 {} 条 · {} 天后自动彻底删除" => "{} items · Permanently deleted after {} days",
        "还原" => "Restore",
        "彻底删除" => "Delete Permanently",
        "清空回收站" => "Empty Trash",
        "剩余 {} 天" => "{} days left",
        "删除于" => "Deleted",
        "退出 SliPin" => "Exit SliPin",
        "退出" => "Exit",

        // ---- 编辑态工具条 ----
        "最后修改时间" => "Last modified",
        "关闭此便签（隐藏到托盘，数据保留）" => "Close this note (hide to tray; data is kept)",
        "隐藏正文内容（再点显示）" => "Hide note content (click again to show)",
        "显示正文内容" => "Show note content",
        "已钉到桌面上，点击解除" => "Pinned to desktop — click to unpin",
        "当前置顶，点击取消" => "Always on top — click to turn off",
        "在此输入内容 …" => "Start typing here …",
        "+ 行" => "+ Row",
        "+ 列" => "+ Col",
        "- 行" => "- Row",
        "- 列" => "- Col",
        "为选中的文字添加超链接" => "Add a hyperlink to the selected text",
        "插入表" => "Insert Table",
        "{} 列 × {} 行" => "{} cols × {} rows",
        "选择行列" => "Select rows and columns",
        "标题" => "Title",
        "副标题" => "Subtitle",
        "正文" => "Body",
        "标题级别：标题 / 副标题 / 正文" => "Heading level: Title / Subtitle / Body",
        "列表：项目符号 / 编号 / 任务" => "List style: Bullet / Numbered / Task",
        "列表样式" => "List Style",
        "•  项目符号列表" => "•  Bullet List",
        "1.  编号列表" => "1.  Numbered List",
        "⭕ 任务列表" => "⭕ Task List",
        "粗体" => "Bold",
        "斜体" => "Italic",
        "删除线" => "Strikethrough",
        "插入链接" => "Insert Link",
        "插入表格" => "Insert Table",
        "清除格式设置" => "Clear Formatting",
        "新建便签" => "New Note",
        "提醒" => "Reminder",
        "5 分钟后" => "In 5 minutes",
        "30 分钟后" => "In 30 minutes",
        "1 小时后" => "In 1 hour",
        "本行提醒：{}" => "Line reminder: {}",
        "点击清除" => "Click to clear",
        "自定义…" => "Custom…",
        "自定义提醒" => "Custom Reminder",
        "日期" => "Date",
        "时间" => "Time",
        "请选择未来的时间" => "Choose a future date and time",
        "日 一 二 三 四 五 六" => "Su Mo Tu We Th Fr Sa",
        "上一月" => "Previous month",
        "下一月" => "Next month",
        "行内提醒" => "Inline Reminders",
        "行内提醒：{} · 共 {} 条" => "Inline reminders: {} · {} total",
        "提醒清单" => "Reminder List",
        "提醒清单…" => "Reminder List…",
        "提醒清单（{}）…" => "Reminder List ({})…",
        "暂无提醒" => "No reminders yet",
        "在任意行尾写 @HH:MM，或用下方快捷设置" => "Add @HH:MM to the end of any line, or use the quick actions below",
        "共 {} 条提醒 · 按到期时间排序" => "{} reminders · sorted by due time",
        "跳转" => "Jump",
        "清除" => "Clear",
        "为当前行设置提醒" => "Set reminder for current line",
        "清除本行提醒" => "Clear current line reminder",
        "第 {} 行" => "Line {}",

        // ---- 便签设置 ----
        "黄色" => "Yellow",
        "红色" => "Red",
        "绿色" => "Green",
        "松石青" => "Teal",
        "蓝色" => "Blue",
        "紫色" => "Purple",
        "酒红" => "Burgundy",
        "钴蓝" => "Cobalt Blue",
        "明黄" => "Marigold",
        "驼棕" => "Tan",
        "关闭" => "Close",
        "靛墨蓝" => "Indigo Ink",
        "象牙白" => "Ivory Ink",
        "靛墨" => "Indigo",
        "象牙" => "Ivory",
        "自\n定\n义" => "C\nU\nS\nT\nO\nM",
        "自定义" => "Custom",
        "默认" => "Default",
        "恢复默认字体颜色" => "Reset to Default Text Color",
        "预设{}便签" => "Preset {} Note",
        "自定义纸面颜色" => "Custom Paper Color",
        "不透明度" => "Opacity",
        "字体与字号" => "Font & Size",
        "字体" => "Font",
        "系统默认" => "System Default",
        "字号" => "Font Size",
        "字体颜色" => "Text Color",
        "自定义字体颜色" => "Custom Text Color",
        "行间距" => "Line Spacing",
        "大小" => "Size",
        "宽度" => "Width",
        "高度" => "Height",
        "锁定纵横比" => "Lock Aspect Ratio",
        "微软雅黑" => "Microsoft YaHei",
        "宋体" => "SimSun",
        "黑体" => "SimHei",
        "楷体" => "KaiTi",
        "等线" => "DengXian",

        // ---- 场景管理 ----
        "勾选便签" => "Select Notes",
        "最多 {} 张；勾选即记录当前颜色/位置/大小/置顶/锁定" => "Select up to {} notes; their current color, position, size, always-on-top, and pinned state are saved in the snapshot",
        "刷新状态" => "Refresh Status",
        "用当前状态覆盖已勾选便签的快照" => "Overwrite the snapshots of selected notes with their current state",
        "管理场景…" => "Manage Workspaces…",
        "打开便签" => "Open Notes",

        // ---- 快捷键分组与动作 ----
        "便签操作" => "Note Actions",
        "便签状态" => "Note State",
        "工具" => "Tools",
        "编辑格式" => "Formatting",
        "编辑内容" => "Edit Content",
        "完成编辑" => "Finish Editing",
        "显示全部" => "Show All",
        "隐藏/显示正文" => "Toggle Content",
        "钉到桌面上" => "Pin to Desktop",
        "切换便签颜色" => "Cycle Note Color",
        "便签中心/搜索" => "Search Notes",
        "字体放大" => "Zoom In",
        "字体缩小" => "Zoom Out",
        "恢复默认字号" => "Reset Zoom",
        "一级标题" => "Heading 1",
        "二级标题" => "Heading 2",
        "清除标题" => "Clear Heading",
        "清除格式" => "Clear Formatting",
        "任务列表" => "Task List",
        "项目符号" => "Bullet List",
        "字体/字号" => "Font / Size",
        "字体 / 字号" => "Font / Size",
        "退出程序" => "Exit Program",

        _ => return None,
    })
}
