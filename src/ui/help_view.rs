//! 内置用户向使用说明：中英两份 Markdown 编译期内嵌，随界面语言切换。
//! 与仓库 README.md 分离：README 面向 GitHub 开发者（含编译、验收记录），
//! 这里只保留面向最终用户的功能、操作、快捷键与常见问题。

use egui::Ui;

const HELP_ZH: &str = include_str!("../../docs/help_zh-cn.md");
const HELP_EN: &str = include_str!("../../docs/help_en.md");
const TITLE_ZH: &str = "# 使用说明\n";
const TITLE_EN: &str = "# User Guide\n";

/// 当前语言对应的文档正文（去掉与窗口标题重复的一级标题）。
pub fn current_text() -> &'static str {
    let (raw, title) = match crate::i18n::current() {
        crate::i18n::Lang::ZhCn => (HELP_ZH, TITLE_ZH),
        crate::i18n::Lang::En => (HELP_EN, TITLE_EN),
    };
    raw.strip_prefix(title).unwrap_or(raw).trim_start()
}

/// 在对话框视口内渲染可滚动的使用说明。
pub fn show(ui: &mut Ui) {
    egui::ScrollArea::vertical()
        .id_salt("slipin_help_scroll")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            crate::ui::markdown::render(
                ui,
                current_text(),
                ui.visuals().text_color(),
                13.0,
                1.0,
                egui::FontFamily::Proportional,
                1.2,
            );
        });
}

#[cfg(test)]
mod tests {
    #[test]
    fn embedded_guides_are_complete_and_localized() {
        assert!(super::HELP_ZH.starts_with(super::TITLE_ZH));
        assert!(super::HELP_EN.starts_with(super::TITLE_EN));
        assert!(super::HELP_ZH.contains("钉到桌面") && super::HELP_ZH.contains("Ctrl+小键盘"));
        let en_lower = super::HELP_EN.to_ascii_lowercase();
        assert!(en_lower.contains("pin to desktop") && en_lower.contains("numpad"));
        assert!(!super::current_text().contains(super::TITLE_ZH));
        assert!(!super::current_text().contains(super::TITLE_EN));
        // 不应把开发向内容带进用户说明。
        assert!(!super::HELP_ZH.contains("cargo build") && !super::HELP_EN.contains("cargo build"));
        assert!(!super::HELP_ZH.contains("MD5") && !super::HELP_EN.contains("MD5"));
    }
}
