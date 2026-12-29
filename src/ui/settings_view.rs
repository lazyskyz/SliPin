//! 「便签设置」面板：预设八色与自定义 RGB、字体字号与三色墨色、行间距、不透明度与尺寸。
//! 颜色控件全部画在设置窗口内部，不用窗口外弹层，避免被原生窗口边界裁切。
//! 改动即时写回单张便签的 NoteStyle；关闭统一走标题栏 ×。

use crate::note::{InkPreset, Note, NoteColor};
use crate::ui::{fonts, NoteAction};
use egui::{Color32, RichText, Stroke, Ui};

const FONT_SIZE_MIN: f32 = 8.0;
const FONT_SIZE_MAX: f32 = 40.0;

fn to_rgb(c: Color32) -> [u8; 3] {
    [c.r(), c.g(), c.b()]
}

fn fmt_hex(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

/// 色块文字按底色亮度自动取黑/白，保证深色自定义色也能看清「自定义」。
fn contrast_ink(rgb: [u8; 3]) -> Color32 {
    let lum = rgb[0] as f32 * 0.299 + rgb[1] as f32 * 0.587 + rgb[2] as f32 * 0.114;
    if lum > 150.0 {
        Color32::from_gray(35)
    } else {
        Color32::WHITE
    }
}

/// 左标签 + 右控件的紧凑行；标签定宽，保证各分组列对齐。
/// 中文标签列宽 = 4 个汉字的自然宽度（最长行「字体颜色」），逐字分散对齐：
/// 首字贴左、末字贴右，两字标签与四字标签左右两端齐平；
/// 标签列与右侧控件之间统一留 12px 空白（item_spacing 8 + 补白 4）。
pub(crate) fn field_row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    const LABEL_GAP: f32 = 12.0;
    ui.horizontal(|ui| {
        let ink = ui.visuals().text_color();
        let font_id = ui
            .style()
            .text_styles
            .get(&egui::TextStyle::Body)
            .cloned()
            .unwrap_or_default();
        let chars: Vec<char> = label.chars().collect();
        let (col_w, step) = if crate::i18n::current() == crate::i18n::Lang::En {
            // 英文字母不等宽且单词较长：左对齐并加宽标签列。
            (96.0, None)
        } else {
            let char_w = ui.fonts_mut(|f| f.glyph_width(&font_id, '字'));
            let col_w = char_w * 4.0;
            let step = if chars.len() > 1 {
                (col_w - char_w) / (chars.len() - 1) as f32
            } else {
                0.0
            };
            (col_w, Some(step))
        };
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(col_w, 24.0), egui::Sense::hover());
        if let Some(step) = step {
            for (i, ch) in chars.iter().enumerate() {
                ui.painter().text(
                    egui::pos2(rect.min.x + i as f32 * step, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    ch.to_string(),
                    font_id.clone(),
                    ink,
                );
            }
        } else {
            ui.painter().text(
                egui::pos2(rect.min.x, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label.to_owned(),
                font_id,
                ink,
            );
        }
        resp.on_hover_text(label);
        ui.add_space((LABEL_GAP - ui.spacing().item_spacing.x).max(0.0));
        add(ui);
    });
}

/// 字号步进按钮宽度；字号数值右对齐线 = 列宽 - 2×按钮宽 - 2×项间距。
const FONT_STEP_BTN_W: f32 = 30.0;
/// 「字体颜色」行的「默认」与「自定义」色块统一尺寸，保证同高同宽对齐。
const TEXT_SWATCH_W: f32 = 52.0;
/// 「自定义」色块保留横排四字所需的宽度，其余三色略缩给同行 RGB 让位。
const CUSTOM_SWATCH_W: f32 = 62.0;
const TEXT_SWATCH_H: f32 = 28.0;

/// 分组标题：加粗，后面跟一条细线，避免大块留白。
pub(crate) fn section_title(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(text).strong().size(15.0));
        ui.add(egui::Separator::default().horizontal().grow(5.0));
    });
}

/// 标准 RGB 通道色：红 #FF0000 / 绿 #008000 / 蓝 #0000FF。
const RGB_CHANNELS: [(&str, usize, Color32); 3] = [
    ("红色", 0, Color32::from_rgb(255, 0, 0)),
    ("绿色", 1, Color32::from_rgb(0, 128, 0)),
    ("蓝色", 2, Color32::from_rgb(0, 0, 255)),
];

struct CustomColorInput {
    rgb: Option<[u8; 3]>,
    clicked: bool,
}

/// 单个「自定义」色块 + 红色/绿色/蓝色数值输入。
/// `vertical_rgb = true`：窄竖排色块 + 竖排三行 RGB，三行总高锁定 61px 与两排预设齐平；
/// `vertical_rgb = false`：`before_swatch` 的预设墨色 + 自定义色块 + 横排三通道同行。
/// 色块底色实时跟随 rgb；两组控件用 push_id 隔离，避免 egui 自动 id 撞车。
fn custom_color_field(
    ui: &mut Ui,
    rgb: [u8; 3],
    label: &str,
    id_salt: &str,
    swatch_w: f32,
    swatch_h: f32,
    vertical_rgb: bool,
    before_swatch: impl FnOnce(&mut Ui),
) -> CustomColorInput {
    let mut out = CustomColorInput { rgb: None, clicked: false };
    ui.push_id(id_salt, |ui| {
        let mut cur = rgb;
        let mut changed = false;
        let label_rt = if vertical_rgb {
            RichText::new(crate::i18n::t("自\n定\n义")).strong().color(contrast_ink(rgb))
        } else {
            RichText::new(crate::i18n::t("自定义")).strong().color(contrast_ink(rgb))
        };
        let swatch = egui::Button::new(label_rt)
            .fill(Color32::from_rgb(rgb[0], rgb[1], rgb[2]))
            .min_size(egui::vec2(swatch_w, swatch_h))
            .corner_radius(6.0)
            .stroke(Stroke::NONE);

        if vertical_rgb {
            // 顶对齐：让色块与右侧三行 RGB 的第一行齐平，也与左侧双排第一排齐平。
            ui.horizontal_top(|ui| {
                before_swatch(ui);
                out.clicked = ui
                    .add(swatch)
                    .on_hover_text(crate::i18n::fmt("{}：{}", &[&label, &fmt_hex(rgb)]))
                    .clicked();

                // 每行固定 19px、行距 2px：3 × 19 + 2 × 2 = 61px，
                // 与竖排自定义色块（28 + 5 + 28 = 61）上下边界严格齐平。
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 2.0);
                    for &(ch, idx, label_ink) in &RGB_CHANNELS {
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 19.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.label(RichText::new(crate::i18n::t(ch)).strong().color(label_ink));
                                let mut v = cur[idx] as i32;
                                if ui
                                    .add_sized(
                                        [54.0, 18.0],
                                        egui::DragValue::new(&mut v).range(0..=255).speed(1.0),
                                    )
                                    .changed()
                                {
                                    cur[idx] = v.clamp(0, 255) as u8;
                                    changed = true;
                                }
                            },
                        );
                    }
                });
            });
        } else {
            // 字体颜色区：三种预设墨色 + 自定义色块 + RGB 三项同行；
            // 宽度不够时把「红色/绿色/蓝色」缩成「红/绿/蓝」（英文 Red/Green/Blue → R/G/B）。
            let gap = 8.0;
            let inner_gap = 4.0;
            let ch_gap = 6.0;
            let dv_min = 34.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                before_swatch(ui);
                out.clicked = ui
                    .add(swatch)
                    .on_hover_text(crate::i18n::fmt("{}：{}", &[&label, &fmt_hex(rgb)]))
                    .clicked();

                let avail = ui.available_width();
                let font_id = ui
                    .style()
                    .text_styles
                    .get(&egui::TextStyle::Body)
                    .cloned()
                    .unwrap_or_default();
                let label_w = |s: &str| -> f32 {
                    ui.fonts_mut(|f| s.chars().map(|c| f.glyph_width(&font_id, c)).sum())
                };
                let full: Vec<&str> = RGB_CHANNELS.iter().map(|(ch, _, _)| crate::i18n::t(ch)).collect();
                let short = [crate::i18n::t("红"), crate::i18n::t("绿"), crate::i18n::t("蓝")];
                let required = |labels: &[&str]| -> f32 {
                    labels.iter().map(|s| label_w(s)).sum::<f32>()
                        + dv_min * 3.0 + inner_gap * 3.0 + ch_gap * 2.0
                };
                let use_short = required(&full) > avail;
                let labels: Vec<&str> = if use_short { short.to_vec() } else { full };
                let labels_w: f32 = labels.iter().map(|s| label_w(s)).sum();
                let dv_w = ((avail - labels_w - inner_gap * 3.0 - ch_gap * 2.0) / 3.0)
                    .clamp(dv_min, 52.0);
                ui.spacing_mut().item_spacing.x = ch_gap;
                for (i, &(_, idx, label_ink)) in RGB_CHANNELS.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = inner_gap;
                        ui.label(RichText::new(labels[i]).strong().color(label_ink));
                        let mut v = cur[idx] as i32;
                        if ui
                            .add_sized(
                                [dv_w, 24.0],
                                egui::DragValue::new(&mut v).range(0..=255).speed(1.0),
                            )
                            .changed()
                        {
                            cur[idx] = v.clamp(0, 255) as u8;
                            changed = true;
                        }
                    });
                }
            });
        }
        out.rgb = changed.then_some(cur);
    });
    out
}

/// 渲染一张便签的设置面板（由 app 在根 ctx 上以 egui::Window 弹出）。
pub fn show(ui: &mut Ui, note: &mut Note, actions: &mut Vec<NoteAction>) {
    let id = note.id.clone();
    let ink_default = to_rgb(note.color.ink());
    let paper_default = to_rgb(note.color.paper());

    let old_spacing = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing = egui::vec2(8.0, 5.0);

    // 三个分组统一内宽，保证右侧灰框上下对齐；禁用 available_width() 避免
    // 与 dialog 视口按窗口矩形回写 InnerSize 的机制形成宽度正反馈。
    const PANEL_INNER_W: f32 = 484.0;
    const PRESET_SWATCH_H: f32 = 28.0;
    // 左侧 8 预设等宽两行（每行 4 个），右侧窄竖排「自定义」色块 + 三行 RGB。
    // 预设区宽 = 总内宽 - 竖排自定义 30 - RGB 88 - 两处 8px 间隔。
    let custom_narrow_w = 30.0;
    let rgb_w = 88.0;
    let preset_area_w = PANEL_INNER_W - custom_narrow_w - rgb_w - 8.0 * 2.0;
    let swatch_w = (preset_area_w - 8.0 * 3.0) / 4.0;
    // 「自定义」色块竖跨两排预设，与两排上下齐平（2×28 + 1×5）。
    let tall_swatch_h = PRESET_SWATCH_H * 2.0 + 5.0;

    // ---- 便签颜色：左侧 8 预设 2×4 两行（等宽同字号），右侧自定义色块 + 竖排 RGB ----
    section_title(ui, crate::i18n::t("便签颜色"));
    egui::Frame::group(ui.style()).inner_margin(8.0).show(ui, |ui| {
        ui.set_min_width(PANEL_INNER_W);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let preset_selected = note.style.paper_rgb.is_none();
            ui.vertical(|ui| {
                for row in NoteColor::all().chunks(4) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        for c in row {
                            let selected = preset_selected && note.color == *c;
                            // 默认墨色随纸面（浅纸纯黑、钴蓝与酒红纯白）；选中态用「√」标记。
                            let label = if selected {
                                format!("√ {}", c.label())
                            } else {
                                c.label().to_owned()
                            };
                            let text = RichText::new(label)
                                .color(c.ink())
                                .strong()
                                .size(13.0);
                            let btn = egui::Button::new(text)
                                .fill(c.paper())
                                .min_size(egui::vec2(swatch_w, PRESET_SWATCH_H))
                                .corner_radius(6.0)
                                // 预设色块一律无边框：选中态靠「√」区分。
                                .stroke(Stroke::NONE)
                                .truncate();
                            if ui
                                .add_sized([swatch_w, PRESET_SWATCH_H], btn)
                                .on_hover_text(crate::i18n::fmt("预设{}便签", &[&c.label()]))
                                .clicked()
                            {
                                note.style.paper_rgb = None;
                                actions.push(NoteAction::SetColor(id.clone(), *c));
                            }
                        }
                    });
                }
            });

            let paper_rgb = note.style.paper_rgb.unwrap_or(paper_default);
            let input = custom_color_field(
                ui, paper_rgb, crate::i18n::t("自定义纸面颜色"), "paper_rgb", custom_narrow_w, tall_swatch_h, true,
                |_| {},
            );
            if let Some(rgb) = input.rgb {
                note.style.paper_rgb = Some(rgb);
                actions.push(NoteAction::StyleChanged(id.clone()));
            } else if input.clicked {
                note.style.paper_rgb = Some(paper_rgb);
                actions.push(NoteAction::StyleChanged(id.clone()));
            }
        });

        field_row(ui, crate::i18n::t("不透明度"), |ui| {
            ui.push_id("opacity", |ui| {
                let mut pct = (note.style.opacity * 100.0).round() as i32;
                let w = ui.available_width().max(60.0);
                if ui.add_sized([w, 24.0], egui::Slider::new(&mut pct, 10..=100).suffix("%")).changed() {
                    note.style.opacity = (pct as f32 / 100.0).clamp(0.05, 1.0);
                    actions.push(NoteAction::StyleChanged(id.clone()));
                }
            });
        });
    });

    // ---- 字体与字号：字体、字号（+/-）、字体颜色（字号下面）、行间距 ----
    section_title(ui, crate::i18n::t("字体与字号"));
    egui::Frame::group(ui.style()).inner_margin(8.0).show(ui, |ui| {
        ui.set_min_width(PANEL_INNER_W);
        field_row(ui, crate::i18n::t("字体"), |ui| {
            let current_font_label = if note.style.font_family.is_empty() {
                crate::i18n::t("系统默认").to_owned()
            } else {
                fonts::available()
                    .find(|(key, _)| *key == note.style.font_family)
                    .map(|(_, label)| label.to_owned())
                    .unwrap_or_else(|| note.style.font_family.clone())
            };
            let col_w = ui.available_width().max(70.0);
            let arrow_cx = col_w - 8.0; // 下拉箭头贴右缘，与字号行右侧步进按钮齐平
            let ink = ui.visuals().text_color();
            let font_id = ui
                .style()
                .text_styles
                .get(&egui::TextStyle::Body)
                .cloned()
                .unwrap_or_default();
            // 字体名左缘与字号行「18 px」左缘对齐，下拉箭头仍贴右缘。
            let text_right =
                (col_w - FONT_STEP_BTN_W * 2.0 - ui.spacing().item_spacing.x * 2.0).max(0.0);
            let size_text = format!("{} px", note.style.font_size.round() as i32);
            let size_w: f32 = ui
                .fonts_mut(|f| size_text.chars().map(|c| f.glyph_width(&font_id, c)).sum());
            let name_dx = (text_right - size_w).max(0.0);
            let mut changed = false;
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(col_w, 24.0), egui::Sense::click());
            ui.painter().text(
                egui::pos2(rect.min.x + name_dx, rect.center().y),
                egui::Align2::LEFT_CENTER,
                current_font_label.clone(),
                font_id,
                ink,
            );
            // 与字号行 + 中心对齐的向下小三角。
            ui.painter().add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(rect.min.x + arrow_cx - 4.0, rect.center().y - 2.0),
                    egui::pos2(rect.min.x + arrow_cx + 4.0, rect.center().y - 2.0),
                    egui::pos2(rect.min.x + arrow_cx, rect.center().y + 3.0),
                ],
                ink,
                egui::Stroke::NONE,
            ));
            let popup_id = egui::Id::unique(("note_font", id.as_str())).with("popup");
            egui::Popup::menu(&resp)
                .id(popup_id)
                .width(col_w.max(150.0))
                .show(|ui| {
                    if ui.selectable_label(note.style.font_family.is_empty(), crate::i18n::t("系统默认")).clicked() {
                        note.style.font_family.clear();
                        changed = true;
                    }
                    for (key, label) in fonts::available() {
                        if ui.selectable_label(note.style.font_family == key, label).clicked() {
                            note.style.font_family = key.to_owned();
                            changed = true;
                        }
                    }
                });
            if changed {
                note.style.style_customized = true;
                actions.push(NoteAction::StyleChanged(id.clone()));
            }
        });
        field_row(ui, crate::i18n::t("字号"), |ui| {
            ui.push_id("font_size_stepper", |ui| {
                // -/+ 右缘与列右缘齐平，与「字体」行下拉箭头统一右边界。
                let col_w = ui.available_width().max(70.0);
                let gap = ui.spacing().item_spacing.x;
                let btn_w = FONT_STEP_BTN_W;
                let text_right = (col_w - btn_w * 2.0 - gap * 2.0).max(0.0);
                let ink = ui.visuals().text_color();
                let font_id = ui
                    .style()
                    .text_styles
                    .get(&egui::TextStyle::Body)
                    .cloned()
                    .unwrap_or_default();
                let mut minus_clicked = false;
                let mut plus_clicked = false;
                ui.allocate_ui_with_layout(
                    egui::vec2(col_w, 24.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(text_right, 24.0),
                            egui::Sense::hover(),
                        );
                        ui.painter().text(
                            egui::pos2(rect.min.x + text_right, rect.center().y),
                            egui::Align2::RIGHT_CENTER,
                            format!("{} px", note.style.font_size.round() as i32),
                            font_id,
                            ink,
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            plus_clicked = ui
                                .add_sized([btn_w, 24.0], egui::Button::new("+"))
                                .clicked();
                            minus_clicked = ui
                                .add_sized([btn_w, 24.0], egui::Button::new("-"))
                                .clicked();
                        });
                    },
                );
                let mut size = note.style.font_size;
                if minus_clicked {
                    size = (size - 1.0).max(FONT_SIZE_MIN);
                }
                if plus_clicked {
                    size = (size + 1.0).min(FONT_SIZE_MAX);
                }
                if (size - note.style.font_size).abs() > f32::EPSILON {
                    note.style.font_size = size;
                    actions.push(NoteAction::StyleChanged(id.clone()));
                }
            });
        });
        let text_rgb = note.style.text_rgb.unwrap_or(ink_default);
        let active_ink = note
            .style
            .text_rgb
            .and_then(InkPreset::from_rgb)
            .unwrap_or(InkPreset::Black);
        field_row(ui, crate::i18n::t("字体颜色"), |ui| {
            // 三种配套墨色（纯黑默认 / 靛墨蓝 / 象牙白）与「自定义」色块同尺寸、同基线。
            // 浅色块用黑字并加细描边，深色块用白字；选纯黑时把 text_rgb 置回 None。
            let id_for_ink = id.clone();
            let input = custom_color_field(
                ui, text_rgb, crate::i18n::t("自定义字体颜色"), "text_rgb", CUSTOM_SWATCH_W, TEXT_SWATCH_H, false,
                |ui| {
                    for preset in InkPreset::all() {
                        let selected = active_ink == preset;
                        let label = if selected {
                            format!("√ {}", preset.short_label())
                        } else {
                            preset.short_label().to_owned()
                        };
                        let stroke = if preset == InkPreset::Ivory {
                            Stroke::new(0.8, Color32::from_rgb(150, 146, 138))
                        } else {
                            Stroke::NONE
                        };
                        let btn = egui::Button::new(
                            RichText::new(label).strong().color(preset.button_text_color()),
                        )
                        .fill(preset.color())
                        .min_size(egui::vec2(TEXT_SWATCH_W, TEXT_SWATCH_H))
                        .corner_radius(6.0)
                        .stroke(stroke);
                        let hex = fmt_hex(preset.rgb());
                        let hover = crate::i18n::fmt(
                            "{}：{}",
                            &[&preset.label() as &dyn std::fmt::Display, &hex.as_str()],
                        );
                        if ui.add(btn).on_hover_text(hover).clicked() {
                            note.style.text_rgb = if preset == InkPreset::Black {
                                None
                            } else {
                                Some(preset.rgb())
                            };
                            note.style.style_customized = true;
                            actions.push(NoteAction::StyleChanged(id_for_ink.clone()));
                        }
                    }
                },
            );
            if let Some(rgb) = input.rgb {
                note.style.text_rgb = Some(rgb);
                note.style.style_customized = true;
                actions.push(NoteAction::StyleChanged(id.clone()));
            } else if input.clicked {
                note.style.text_rgb = Some(text_rgb);
                note.style.style_customized = true;
                actions.push(NoteAction::StyleChanged(id.clone()));
            }
        });
        field_row(ui, crate::i18n::t("行间距"), |ui| {
            ui.push_id("line_spacing", |ui| {
                let mut spacing = note.style.line_spacing.clamp(1.0, 2.5);
                let w = ui.available_width().max(60.0);
                if ui.add_sized([w, 24.0], egui::Slider::new(&mut spacing, 1.0..=2.5).step_by(0.05).suffix("×")).changed() {
                    note.style.line_spacing = spacing;
                    actions.push(NoteAction::StyleChanged(id.clone()));
                }
            });
        });
    });

    section_title(ui, crate::i18n::t("大小"));
    egui::Frame::group(ui.style())
        .inner_margin(8.0)
        .show(ui, |ui| {
            ui.set_min_width(PANEL_INNER_W);
            let mut w = note.size[0];
            let mut h = note.size[1];
            let ratio = if h > 1.0 { w / h } else { 1.0 };
            // 「宽度」「高度」各占一行，走同一套 field_row；复选框右对齐并与两行垂直居中。
            let right_w = 120.0;
            let left_w = PANEL_INNER_W - right_w - ui.spacing().item_spacing.x;
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(left_w, 53.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        field_row(ui, crate::i18n::t("宽度"), |ui| {
                            if ui.add_sized([88.0, 24.0], egui::DragValue::new(&mut w).range(180.0..=1600.0).speed(1.0)).changed() {
                                if note.style.lock_aspect { h = w / ratio; }
                            }
                            ui.label("px");
                        });
                        field_row(ui, crate::i18n::t("高度"), |ui| {
                            if ui.add_sized([88.0, 24.0], egui::DragValue::new(&mut h).range(120.0..=1200.0).speed(1.0)).changed() {
                                if note.style.lock_aspect { w = h * ratio; }
                            }
                            ui.label("px");
                        });
                    },
                );
                ui.add_space((ui.available_width() - right_w).max(0.0));
                ui.allocate_ui_with_layout(
                    egui::vec2(right_w, 53.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.checkbox(&mut note.style.lock_aspect, crate::i18n::t("锁定纵横比"));
                    },
                );
            });
            note.size = [w, h];
            // 把新尺寸下发到对应视口。
            let ctx = ui.ctx();
            ctx.send_viewport_cmd_to(
                egui::ViewportId::from_hash_of(&id),
                egui::ViewportCommand::InnerSize(egui::vec2(w, h)),
            );
        });

    ui.spacing_mut().item_spacing = old_spacing;
}
