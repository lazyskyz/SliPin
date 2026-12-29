//! 「节假日设置」窗口：编辑 exe 同目录的 `holidays.yaml`（放假 / 调休补班）。

use egui::Ui;
use std::path::Path;

const STATE_ID: &str = "slipin_holiday_editor_state";

#[derive(Clone, Debug, Default)]
struct EditorState {
    off: String,
    makeup: String,
    message: String,
    loaded: bool,
}

fn load_state(ctx: &egui::Context) -> EditorState {
    ctx.data(|d| d.get_temp::<EditorState>(egui::Id::unique(STATE_ID)))
        .unwrap_or_default()
}

fn save_state(ctx: &egui::Context, st: EditorState) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(STATE_ID), st));
}

fn fmt_list(v: &[String]) -> String {
    v.join("\n")
}

fn parse_list(s: &str) -> Vec<String> {
    s.split([',', '，', ';', '；', '\n', '\r'])
        .map(|x| x.trim().to_owned())
        .filter(|x| !x.is_empty())
        .collect()
}

/// 渲染「节假日设置」窗口；关闭由标题栏 × 或 Esc 接管。
pub fn show(ui: &mut Ui, dir: &Path) {
    let mut st = load_state(ui.ctx());
    if !st.loaded {
        let cur = crate::holiday::current_file();
        st.off = fmt_list(&cur.off);
        st.makeup = fmt_list(&cur.makeup);
        st.message.clear();
        st.loaded = true;
    }

    let t = crate::i18n::t;
    // 与其余设置弹窗统一内宽，说明与下方两组灰框左右边界一致。
    const PANEL_INNER_W: f32 = 420.0;
    egui::Frame::group(ui.style())
        .inner_margin(egui::vec2(10.0, 8.0))
        .show(ui, |ui| {
            ui.set_min_width(PANEL_INNER_W);
            ui.label(
                egui::RichText::new(t("工作日循环提醒按此表推算；日期格式 YYYY-MM-DD，逗号或换行分隔。"))
                    .size(12.0),
            );
            if let Some(range) = crate::holiday::year_range() {
                let now_year = crate::platform::win32::local_now_parts().0;
                let warn = now_year > range.1;
                let mut color = ui.visuals().weak_text_color();
                if warn {
                    color = ui.visuals().error_fg_color;
                }
                let line = if warn {
                    crate::i18n::fmt("表内仅到 {} 年；{} 年按周一～周五推算，请补充放假与调休日期", &[&range.1, &now_year])
                } else {
                    crate::i18n::fmt("表内范围 {}–{}；超出按周一～周五推算，请自行补充", &[&range.0, &range.1])
                };
                ui.label(egui::RichText::new(line).size(11.5).color(color));
            }
            if let Some(err) = crate::holiday::last_error() {
                ui.label(egui::RichText::new(err).size(12.0).color(ui.visuals().error_fg_color));
            }
        });
    ui.add_space(6.0);
    crate::ui::settings_view::section_title(ui, t("放假日（off）"));
    egui::Frame::group(ui.style()).inner_margin(8.0).show(ui, |ui| {
        ui.set_min_width(PANEL_INNER_W);
        egui::ScrollArea::vertical().max_height(132.0).show(ui, |ui| {
            ui.add_sized(
                egui::vec2(PANEL_INNER_W, 132.0),
                egui::TextEdit::multiline(&mut st.off).font(egui::TextStyle::Monospace),
            );
        });
    });
    ui.add_space(6.0);

    crate::ui::settings_view::section_title(ui, t("调休上班日（makeup）"));
    egui::Frame::group(ui.style()).inner_margin(8.0).show(ui, |ui| {
        ui.set_min_width(PANEL_INNER_W);
        egui::ScrollArea::vertical().max_height(66.0).show(ui, |ui| {
            ui.add_sized(
                egui::vec2(PANEL_INNER_W, 66.0),
                egui::TextEdit::multiline(&mut st.makeup).font(egui::TextStyle::Monospace),
            );
        });
    });
    ui.add_space(6.0);

    if !st.message.is_empty() {
        ui.label(egui::RichText::new(st.message.clone()).size(12.0));
        ui.add_space(4.0);
    }

    // 主操作「保存」在左，次操作「恢复官方预置」在右（与设置类弹窗 [确定][取消] 一致）。
    // 固定单行高，避免 with_layout 吃掉剩余高度。
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 24.0),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            if ui.button(t("恢复官方预置")).clicked() {
                let f = crate::holiday::official();
                st.off = fmt_list(&f.off);
                st.makeup = fmt_list(&f.makeup);
                st.message = t("已填入 2026/2027 官方安排，点「保存」生效").to_owned();
            }
            if ui.button(t("保存")).clicked() {
                let file = crate::holiday::HolidayFile {
                    off: parse_list(&st.off),
                    makeup: parse_list(&st.makeup),
                };
                let (res, invalid) = crate::holiday::save(dir, &file);
                let saved = crate::holiday::current_file();
                st.off = fmt_list(&saved.off);
                st.makeup = fmt_list(&saved.makeup);
                st.message = match res {
                    Ok(()) if invalid.is_empty() => t("已保存并立即生效").to_owned(),
                    Ok(()) => crate::i18n::fmt("已保存；忽略 {} 个无效日期", &[&invalid.len()]),
                    Err(e) => crate::i18n::fmt("保存失败：{}", &[&e.to_string()]),
                };
            }
        },
    );

    save_state(ui.ctx(), st);
}
