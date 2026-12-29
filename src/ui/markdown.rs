//! 展示态的轻量 Markdown 渲染（只解析 + 排版，不引入渲染框架）。
//!
//! 用 `pulldown-cmark` 的 Event 流构造 `egui::text::LayoutJob`：
//! 标题 / 粗体 / 斜体 / 删除线 / 行内代码 / 代码块 / 引用 / 有序与无序列表都支持。
//! 有序列表在渲染时按事件顺序重新编号，因此即使源文件里是 1,2,5，界面也显示 1,2,3。

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontFamily, FontId, Pos2, Rect, Stroke, Ui};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

fn base_format(ink: Color32, family: &FontFamily) -> TextFormat {
    TextFormat::simple(FontId::new(15.0, family.clone()), ink)
}

fn heading_format(level: HeadingLevel, ink: Color32, family: &FontFamily) -> TextFormat {
    let size = match level {
        HeadingLevel::H1 => 24.0,
        HeadingLevel::H2 => 20.0,
        HeadingLevel::H3 => 18.0,
        _ => 16.0,
    };
    TextFormat::simple(FontId::new(size, family.clone()), ink)
}

fn code_format(ink: Color32) -> TextFormat {
    let mut f = TextFormat::simple(FontId::monospace(14.0), ink);
    f.background = Color32::from_rgba_unmultiplied(255, 255, 255, 55);
    f
}

/// 展示态字号缩放乘数：基准 15px 映射到用户字号，并叠加 Ctrl+滚轮缩放。
fn display_scale(base_size: f32, font_scale: f32) -> f32 {
    font_scale * (base_size / 15.0)
}

struct Renderer<'a> {
    ui: &'a mut Ui,
    ink: Color32,
    family: FontFamily,
    /// 展示态把 15px 基准映射到用户字号的乘数；必须在每次重建 TextFormat 时重新应用，
    /// 否则 flush()→reset_job() 会把正文打回固定 15px（字号改动在展示态失效）。
    scale: f32,
    /// 行距倍率 1.0..=2.5，与编辑态共用同一语义。
    line_spacing: f32,
    /// 当前字体默认行高 / 字号，用于把行距倍率换算成显式 line_height。
    row_ratio: f32,
    job: LayoutJob,
    fmt: TextFormat,
    style_stack: Vec<TextFormat>,
    /// (是否有序, 下一个编号)
    list_stack: Vec<(bool, u64)>,
    in_code_block: bool,
    /// 当前列表项是否为已勾选复选框：勾选整行加删除线。
    task_done: bool,
    /// 列表项的项目符号前缀：Item 时先存起，普通正文项在首个 Text 时补上；
    /// 任务项由 TaskListMarker 的 ⭕/✔ 代替，不再画圆点。
    pending_prefix: Option<String>,
    /// 是否在 `==高亮==` 区间内。
    highlight: bool,
    /// 本帧时间戳，用于识别行内 `@时间 [重复规则]` 标记以弱化渲染。
    now: u64,
    /// 已渲染到的源码行号（用于还原原文真实空行）。
    rendered_through_line: usize,
    /// 展示态里检测到的链接：(屏幕矩形, URL)。渲染后由 note_view 做点击命中。
    /// 用 LayoutJob 的字符索引配合 galley.pos_from_cursor 定位每个链接的矩形。
    pub links: Vec<(Rect, String)>,
    /// 当前正在解析的链接：(当前 job 内起始字符索引, URL)。
    open_link: Option<(usize, String)>,
    /// 当前 job 内等待 flush 时转成矩形的链接区间：(起, 止, URL)。
    link_spans: Vec<(usize, usize, String)>,
    /// 按 flush 顺序记录实际落笔的每一行文本，便于回归测试断言显示态内容。
    rendered_lines: Vec<String>,
    /// 表格解析状态：Tag::Table 内累积单元格文本，End(Table) 时一次性绘制。
    in_table: bool,
    table_rows: Vec<Vec<String>>,
    table_row: Vec<String>,
    table_cell: String,
}

impl<'a> Renderer<'a> {
    fn new(
        ui: &'a mut Ui,
        ink: Color32,
        family: FontFamily,
        scale: f32,
        line_spacing: f32,
        row_ratio: f32,
    ) -> Self {
        let mut job = LayoutJob::default();
        job.wrap.max_width = ui.available_width().max(40.0);
        let mut fmt = base_format(ink, &family);
        fmt.font_id.size *= scale;
        Self {
            ui,
            ink,
            family,
            scale,
            line_spacing,
            row_ratio,
            job,
            fmt,
            style_stack: Vec::new(),
            list_stack: Vec::new(),
            in_code_block: false,
            task_done: false,
            pending_prefix: None,
            highlight: false,
            now: crate::note::now_sec(),
            rendered_through_line: 0,
            links: Vec::new(),
            open_link: None,
            link_spans: Vec::new(),
            rendered_lines: Vec::new(),
            in_table: false,
            table_rows: Vec::new(),
            table_row: Vec::new(),
            table_cell: String::new(),
        }
    }

    /// 按当前缩放构造正文格式：所有需要“重新起一段样式”的地方都走这里，
    /// 避免重置后退回固定 15px。
    fn base_format_scaled(&self) -> TextFormat {
        let mut f = base_format(self.ink, &self.family);
        f.font_id.size *= self.scale;
        f
    }

    fn heading_format_scaled(&self, level: HeadingLevel) -> TextFormat {
        let mut f = heading_format(level, self.ink, &self.family);
        f.font_id.size *= self.scale;
        f
    }

    fn reset_job(&mut self) {
        // 列表前缀在 `Start(Item)` 时挂起、首个 `Event::Text` 时才落笔；
        // 之间的空行补齐与宽松列表的 `Start(Paragraph)` 都会触发 flush()→reset_job()。
        // 若在此清空，空行后的项目符号 / 编号就会在显示态丢失（任务列表因自带
        // TaskListMarker 不受影响）。前缀只在 End(Item) / TaskListMarker / Text 处置空。
        let pending_prefix = self.pending_prefix.take();
        let task_done = self.task_done;
        let mut job = LayoutJob::default();
        job.wrap.max_width = self.ui.available_width().max(40.0);
        self.job = job;
        self.fmt = self.base_format_scaled();
        self.style_stack.clear();
        self.highlight = false;
        self.task_done = task_done;
        self.pending_prefix = pending_prefix;
        self.link_spans.clear();
        self.open_link = None;
    }

    /// 统一给本段所有文本节设置显式行高，覆盖标题/代码/粗体/空行等全部样式。
    /// 1.0× 时保持 None，完全沿用 egui 默认行高，不影响原有排版。
    fn apply_line_height(&self, job: &mut LayoutJob) {
        if self.line_spacing <= 1.0 {
            return;
        }
        for section in &mut job.sections {
            section.format.line_height = Some(
                (self.row_ratio * section.format.font_id.size * self.line_spacing).round(),
            );
        }
    }

    fn flush(&mut self) {
        if !self.job.text.is_empty() {
            self.rendered_lines.push(self.job.text.clone());
            let mut job = std::mem::take(&mut self.job);
            self.apply_line_height(&mut job);
            let link_spans = std::mem::take(&mut self.link_spans);
            // 用 Label::layout_in_ui 拿到 galley 及其绘制原点 pos，
            // 才能把链接的字符区间精确换算成屏幕矩形（ui.label 拿不到这两者）。
            // 注意：layout_in_ui 只布局不绘制！必须自己调 painter.galley 把文字画出来，
            // 否则展示态全部正文都消失（曾导致「加了链接后正文被隐藏」）。
            // selectable(false) 是关键：默认 selectable_labels=true 会让 Label 注册一个
            // click_and_drag widget 盖在文字上，抢走每帧唯一的 clicked 名额（egui 每帧
            // 只有一个 widget 拿到 clicked），导致便签背景 resp.clicked() 永远为 false，
            // 链接点击检测不执行——表现为"链接显示正常、点了没反应"。
            let (pos, galley, _resp) = egui::Label::new(egui::WidgetText::from(job))
                .selectable(false)
                .layout_in_ui(self.ui);
            self.ui.painter().galley(pos, galley.clone(), self.ink);
            // 把本段落的链接字符区间换算成屏幕矩形，交给 note_view 做点击命中。
            for (a, b, url) in link_spans {
                let ca = egui::text::CCursor::new(a);
                let cb = egui::text::CCursor::new(b);
                let ra = galley.pos_from_cursor(ca);
                let rb = galley.pos_from_cursor(cb);
                let rect = Rect::from_min_max(
                    pos + ra.min.to_vec2(),
                    pos + rb.max.to_vec2(),
                );
                // 链接文字行只有十几像素高，竖直方向各留 3px 命中余量，
                // 避免"明明点在链接上却没反应"；水平方向不扩，防止误吞相邻文字。
                let rect = Rect::from_min_max(
                    Pos2::new(rect.min.x, rect.min.y - 3.0),
                    Pos2::new(rect.max.x, rect.max.y + 3.0),
                );
                self.links.push((rect, url));
            }
        }
        self.reset_job();
    }

    fn append(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let f = if self.in_code_block {
            let mut cf = code_format(self.ink);
            cf.font_id.size *= self.scale;
            cf
        } else {
            self.fmt.clone()
        };
        self.job.append(s, 0.0, f);
    }

    /// 追加正文片段，并把其中合法的 `@时间 [重复规则]` 标记缩到 78% 字号、
    /// 淡化墨色；只改渲染，不改原文。代码块内不做弱化。
    fn append_with_reminder_marks(&mut self, seg: &str) {
        if self.in_code_block || !seg.contains('@') {
            self.append(seg);
            return;
        }
        for line in seg.split_inclusive('\n') {
            let body = line.trim_end_matches(['\n', '\r']);
            match crate::reminder::first_stamp_in_line(body, self.now) {
                Some(m) => {
                    self.append(&line[..m.start]);
                    let mut f = self.fmt.clone();
                    f.font_id.size = crate::ui::reminder_mark_font_size(f.font_id.size);
                    f.color = crate::ui::reminder_mark_color(f.color);
                    self.job.append(&body[m.start..m.end], 0.0, f);
                    self.append(&body[m.end..]);
                    self.append(&line[body.len()..]);
                }
                None => self.append(line),
            }
        }
    }

    /// 追加列表项前缀（圆点/编号/任务标记），并把其实测宽度设为首 section 的
    /// wrap_indent：egui 只对段落首 section 的 wrap_indent 生效，使折行续行
    /// 与项目符号后的正文左对齐，而不是顶格回到「•」左侧。
    fn append_list_prefix(&mut self, prefix: &str, fmt: TextFormat) {
        let indent = self.ui.fonts_mut(|f| {
            f.layout_no_wrap(prefix.to_owned(), fmt.font_id.clone(), fmt.color)
                .size()
                .x
        });
        self.job.append(prefix, 0.0, fmt);
        if let Some(section) = self.job.sections.last_mut() {
            section.wrap_indent = indent;
        }
    }

    /// 原文真实空行：画一个只有一行高度的空白 galley，把后续内容下移一行，
    /// 与编辑态所见空行保持一致（普通段落 flush 之间不会自带行距）。
    fn blank_line(&mut self) {
        self.flush();
        let f = self.base_format_scaled();
        self.job.append(" ", 0.0, f);
        self.flush();
    }

    fn push_style(&mut self) {
        self.style_stack.push(self.fmt.clone());
    }

    fn pop_style(&mut self) {
        if let Some(f) = self.style_stack.pop() {
            self.fmt = f;
        }
    }

    /// 把累积的表格画成真正的网格：列宽按内容分配并限制在可用宽度内，
    /// 表头加一层淡底；用 allocate_exact_size 占位，后续内容自然下移。
    fn draw_table(&mut self) {
        self.flush();
        if self.table_rows.is_empty() {
            self.in_table = false;
            return;
        }
        let cols = self.table_rows.iter().map(|r| r.len()).max().unwrap_or(1).max(1);
        let font_size = 15.0 * self.scale;
        let font_id = FontId::new(font_size, self.family.clone());
        let pad_x = 10.0;
        let pad_y = 4.0;
        let row_h = (font_size * self.row_ratio * self.line_spacing.max(1.0) + pad_y * 2.0).max(22.0);
        let avail_w = self.ui.available_width().max(80.0);
        let mut col_ws: Vec<f32> = (0..cols).map(|c| {
            let max_text_w = self.table_rows.iter().filter_map(|r| r.get(c))
                .map(|s| {
                    self.ui.fonts_mut(|f| {
                        f.layout_no_wrap(s.clone(), font_id.clone(), self.ink).size().x
                    })
                })
                .fold(0.0f32, f32::max);
            (max_text_w + pad_x * 2.0).max(44.0)
        }).collect();
        let total: f32 = col_ws.iter().sum();
        if total > avail_w {
            let k = avail_w / total;
            for w in &mut col_ws { *w *= k; }
        }
        let total_w: f32 = col_ws.iter().sum();
        let total_h = row_h * self.table_rows.len() as f32;
        let (rect, _) = self.ui.allocate_exact_size(egui::vec2(total_w, total_h), egui::Sense::hover());
        let border = self.ink.gamma_multiply(0.45);
        let stroke = egui::Stroke::new(1.0, border);
        // 表头淡底色，与任意便签纸面色都协调。
        self.ui.painter().rect_filled(
            Rect::from_min_size(rect.min, egui::vec2(total_w, row_h)),
            0.0,
            Color32::from_black_alpha(18),
        );
        self.ui.painter().rect(
            rect,
            0.0,
            Color32::TRANSPARENT,
            stroke,
            egui::StrokeKind::Inside,
        );
        let mut x = rect.min.x;
        for w in &col_ws[..cols - 1] {
            x += w;
            self.ui.painter().line_segment(
                [Pos2::new(x, rect.min.y), Pos2::new(x, rect.max.y)],
                stroke,
            );
        }
        let mut y = rect.min.y;
        for _ in 1..self.table_rows.len() {
            y += row_h;
            self.ui.painter().line_segment(
                [Pos2::new(rect.min.x, y), Pos2::new(rect.max.x, y)],
                stroke,
            );
        }
        for (ri, row) in self.table_rows.iter().enumerate() {
            let mut x = rect.min.x;
            for (ci, w) in col_ws.iter().enumerate() {
                if let Some(text) = row.get(ci) {
                    if !text.is_empty() {
                        let galley = self.ui.fonts_mut(|f| {
                            f.layout_no_wrap(text.clone(), font_id.clone(), self.ink)
                        });
                        let pos = Pos2::new(
                            x + pad_x,
                            rect.min.y + ri as f32 * row_h + (row_h - galley.size().y) * 0.5,
                        );
                        self.ui.painter().galley(pos, galley, self.ink);
                    }
                }
                x += w;
            }
            self.rendered_lines.push(row.join(" | "));
        }
        self.in_table = false;
        self.table_rows.clear();
        self.table_row.clear();
        self.table_cell.clear();
    }
}

/// 在当前 Ui 中渲染一段 Markdown 文本。
/// `base_size` 为正文基准字号（便签设置面板可调），`font_scale` 为 Ctrl+滚轮全局缩放。
pub fn render(
    ui: &mut Ui,
    text: &str,
    ink: Color32,
    base_size: f32,
    font_scale: f32,
    family: FontFamily,
    line_spacing: f32,
) -> Vec<(Rect, String)> {
    render_to_text(ui, text, ink, base_size, font_scale, family, line_spacing).0
}

/// 同 `render`，同时返回实际落笔的每一行文本（供回归测试断言显示态内容）。
fn render_to_text(
    ui: &mut Ui,
    text: &str,
    ink: Color32,
    base_size: f32,
    font_scale: f32,
    family: FontFamily,
    line_spacing: f32,
) -> (Vec<(Rect, String)>, Vec<String>) {
    if text.trim().is_empty() {
        ui.label(
            egui::RichText::new(crate::i18n::t("（空便签 · 单击编辑）"))
                .color(ink.gamma_multiply(0.55))
                .italics(),
        );
        return (Vec::new(), Vec::new());
    }

    let mut options = Options::empty();
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_TABLES);

    let scale = display_scale(base_size, font_scale);
    let row_ratio = ui.fonts_mut(|f| f.row_height(&FontId::new(100.0, family.clone())) / 100.0);
    let mut r = Renderer::new(ui, ink, family, scale, line_spacing, row_ratio);
    // 统一规范化：兼容旧数据样式包裹编号、重排连续有序列表、阻断列表后正文的懒续行，
    // 保证展示态与编辑态所见行结构、编号完全一致。
    // real_blanks 标记原文中用户真正敲出的空行，解析用补的空行不计入，避免多出空行。
    let (normalized, real_blanks) = crate::ui::rich_edit::normalize_for_display_with_blanks(text);
    let blank_lines: Vec<usize> = real_blanks
        .iter()
        .enumerate()
        .filter_map(|(i, &b)| b.then_some(i))
        .collect();
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(normalized.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let line_of = |offset: usize| -> usize {
        match line_starts.binary_search(&offset) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    };
    let parser = Parser::new_ext(&normalized, options).into_offset_iter();

    for (event, range) in parser {
        // 表格单元格内的内容只累积文本，等 End(Table) 一次性画成网格，不进普通段落流；
        // 单元格/表格的起止事件仍交给下方 match 处理。
        if r.in_table && matches!(
            event,
            Event::Text(_)
                | Event::Code(_)
                | Event::Html(_)
                | Event::InlineHtml(_)
                | Event::InlineMath(_)
                | Event::DisplayMath(_)
                | Event::FootnoteReference(_)
                | Event::SoftBreak
                | Event::HardBreak
        ) {
            match event {
                Event::Text(t) | Event::Code(t) => r.table_cell.push_str(&t),
                Event::Html(t) | Event::InlineHtml(t) | Event::InlineMath(t) | Event::DisplayMath(t) => {
                    r.table_cell.push_str(&t)
                }
                Event::FootnoteReference(f) => r.table_cell.push_str(&format!("[{f}]")),
                Event::SoftBreak | Event::HardBreak => r.table_cell.push(' '),
                _ => {}
            }
            continue;
        }
        // 仅在实际内容事件前补齐其间的原文真实空行（列表/段落起止事件范围跨越整块，
        // 不参与推进行号，以免漏掉块内空行）。
        if matches!(
            event,
            Event::Text(_)
                | Event::Code(_)
                | Event::Html(_)
                | Event::InlineHtml(_)
                | Event::TaskListMarker(_)
                | Event::Rule
                | Event::InlineMath(_)
                | Event::DisplayMath(_)
                | Event::FootnoteReference(_)
        ) {
            let start_line = line_of(range.start);
            let end_line = line_of(range.end.saturating_sub(1));
            for &b in &blank_lines {
                if b > r.rendered_through_line && b < start_line {
                    r.blank_line();
                }
            }
            r.rendered_through_line = r.rendered_through_line.max(end_line);
        }
        match event {
            Event::Start(Tag::Paragraph) => r.flush(),
            Event::End(TagEnd::Paragraph) => r.flush(),

            Event::Start(Tag::Heading { level, .. }) => {
                r.flush();
                r.fmt = r.heading_format_scaled(level);
                r.fmt.underline = Stroke::new(if level == HeadingLevel::H1 { 1.0 } else { 0.0 }, r.ink);
            }
            Event::End(TagEnd::Heading(_)) => r.flush(),

            Event::Start(Tag::List(start)) => {
                r.flush();
                r.list_stack.push((start.is_some(), start.unwrap_or(1)));
            }
            Event::End(TagEnd::List(_)) => {
                r.flush();
                r.list_stack.pop();
            }
            Event::Start(Tag::Item) => {
                r.flush();
                r.task_done = false;
                let prefix = match r.list_stack.last_mut() {
                    Some((true, next)) => {
                        let n = *next;
                        *next += 1;
                        format!("{n}.  ")
                    }
                    Some((false, _)) => "•  ".to_owned(),
                    None => "•  ".to_owned(),
                };
                // 不立即画：任务项由 TaskListMarker 的 ⭕/✔ 代替圆点。
                r.pending_prefix = Some(prefix);
            }
            Event::End(TagEnd::Item) => {
                r.flush();
                r.task_done = false;
                r.pending_prefix = None;
            },

            Event::Start(Tag::BlockQuote(_)) => {
                r.flush();
                let mut f = r.base_format_scaled();
                f.color = r.ink.gamma_multiply(0.5);
                r.job.append("│  ", 0.0, f);
            }
            Event::End(TagEnd::BlockQuote(_)) => r.flush(),

            Event::Start(Tag::CodeBlock(_)) => {
                r.flush();
                r.in_code_block = true;
            }
            Event::End(TagEnd::CodeBlock) => {
                r.flush();
                r.in_code_block = false;
            }

            Event::Start(Tag::Strong) => {
                r.push_style();
                r.fmt.font_id.size += 1.0;
                r.fmt.color = r.ink.gamma_multiply(1.35);
            }
            Event::End(TagEnd::Strong) => r.pop_style(),
            Event::Start(Tag::Emphasis) => {
                r.push_style();
                r.fmt.italics = true;
            }
            Event::End(TagEnd::Emphasis) => r.pop_style(),
            Event::Start(Tag::Strikethrough) => {
                r.push_style();
                r.fmt.strikethrough = Stroke::new(1.0, r.ink);
            }
            Event::End(TagEnd::Strikethrough) => r.pop_style(),

            // 链接：记录字符区间用于点击命中，并给文字加蓝色下划线（记事本风格）。
            Event::Start(Tag::Link { dest_url, .. }) => {
                r.push_style();
                r.fmt.color = Color32::from_rgb(70, 130, 220);
                r.fmt.underline = Stroke::new(1.0, r.fmt.color);
                let start = r.job.text.chars().count();
                r.open_link = Some((start, dest_url.to_string()));
            }
            Event::End(TagEnd::Link) => {
                r.pop_style();
                if let Some((start, url)) = r.open_link.take() {
                    let end = r.job.text.chars().count();
                    r.link_spans.push((start, end, url));
                }
            }
            Event::Start(Tag::Image { .. }) => r.append(crate::i18n::t("[图片] ")),
            Event::End(TagEnd::Image) => {}

            Event::Text(t) => {
                // 普通列表项：在首个文本片段前补项目符号/编号；任务项已在
                // TaskListMarker 里清掉 pending_prefix，只显示 ⭕/✔。
                if let Some(prefix) = r.pending_prefix.take() {
                    let mut pf = r.base_format_scaled();
                    pf.color = r.ink.gamma_multiply(0.65);
                    r.append_list_prefix(&prefix, pf);
                }
                // `==高亮==`：按 `==` 切段，段内加淡蓝底色（截图里的高亮样式）。
                for part in t.split("==").enumerate() {
                    let (idx, seg) = part;
                    if idx % 2 == 1 && !r.highlight {
                        r.flush();
                        r.highlight = true;
                    } else if idx % 2 == 0 && r.highlight {
                        r.flush();
                        r.highlight = false;
                    }
                    if seg.is_empty() {
                        continue;
                    }
                    let saved = r.fmt.clone();
                    if r.highlight {
                        let mut hf = r.base_format_scaled();
                        hf.background = Color32::from_rgb(110, 190, 240);
                        hf.strikethrough = Stroke::new(1.0, r.ink);
                        r.fmt = hf;
                    }
                    if r.task_done {
                        let mut sf = r.fmt.clone();
                        // 完成态：删除线 + 浅灰正文。只在展示层改色，不写回 markdown 源。
                        sf.strikethrough = Stroke::new(1.0, r.ink.gamma_multiply(0.7));
                        sf.color = r.ink.lerp_to_gamma(Color32::from_gray(150), 0.55);
                        r.fmt = sf;
                    }
                    r.append_with_reminder_marks(seg);
                    r.fmt = saved;
                }
                if r.highlight {
                    r.flush();
                    r.highlight = false;
                }
            }
            Event::Code(t) => {
                let mut f = code_format(r.ink);
                f.font_id.size *= r.scale;
                r.job.append(&format!(" {t} "), 0.0, f);
            }
            Event::Html(h) | Event::InlineHtml(h) => r.append(&h),
            Event::InlineMath(m) | Event::DisplayMath(m) => r.append(&m),
            Event::FootnoteReference(f) => r.append(&format!("[{f}]")),
            // 本程序是记事本式所见即所得：正文里的单个换行必须真换行，
            // 不能按 CommonMark 软换行折叠成空格（否则编辑态三行，退回显示态变一行）。
            // 表格单元格内的 SoftBreak 已在上游累加为空格，不受影响。
            Event::SoftBreak | Event::HardBreak => r.append("\n"),
            Event::Rule => {
                r.flush();
                let mut f = r.base_format_scaled();
                f.color = r.ink.gamma_multiply(0.4);
                r.job.append("────────────────\n", 0.0, f);
                r.flush();
            }
            Event::TaskListMarker(done) => {
                r.flush();
                r.task_done = done;
                // 任务项自带 ⭕/✔，不再画项目符号圆点。
                r.pending_prefix = None;
                // 未完成 ○、完成 √（由删除线联动 - [x] 触发）；避开 msyh/Segoe UI 缺失的字形。
                let mark = if done { "√ " } else { "○ " };
                let mut f = r.base_format_scaled();
                f.font_id.size = 16.0 * r.scale;
                r.append_list_prefix(mark, f);
            },

            Event::Start(Tag::Table(_)) => {
                r.flush();
                r.in_table = true;
                r.table_rows.clear();
                r.table_row.clear();
                r.table_cell.clear();
            }
            Event::Start(Tag::TableCell) => r.table_cell.clear(),
            Event::End(TagEnd::TableCell) => {
                r.table_row.push(std::mem::take(&mut r.table_cell));
            }
            Event::End(TagEnd::TableHead) | Event::End(TagEnd::TableRow) => {
                if !r.table_row.is_empty() {
                    r.table_rows.push(std::mem::take(&mut r.table_row));
                }
            }
            Event::End(TagEnd::Table) => r.draw_table(),

            // 其余未启用的扩展（脚注定义 / 定义列表等）直接忽略其边界事件。
            _ => {}
        }
    }
    r.flush();
    (r.links, r.rendered_lines)
}


#[cfg(test)]
mod edit_tests {
    use super::{display_scale, render, render_to_text};
    use egui::Color32;

    /// 工具栏生成的链接常被自动编号成 `1. [example](url)`。回归验证：
    /// 这种段落必须解析出一条链接，且命中矩形的宽度只覆盖链接文字（example），
    /// 不能退化成零宽（点不中）也不该覆盖整行（吞掉编号）。
    #[test]
    fn toolbar_link_hit_rect_is_nonempty_and_scoped() {
        egui::__run_test_ui(|ui| {
            let links = render(
                ui,
                "1. [example](https://example.com/)",
                Color32::BLACK,
                15.0,
                1.0,
                egui::FontFamily::Proportional,
                1.0,
            );
            assert_eq!(links.len(), 1, "带编号的链接段落应解析出恰好一条链接");
            let (rect, url) = &links[0];
            assert_eq!(url, "https://example.com/");
            assert!(rect.width() > 8.0, "链接命中矩形过窄，点击会落空: {rect:?}");
            assert!(rect.height() > 6.0, "链接命中矩形过扁，点击会落空: {rect:?}");
            // 矩形高度应约等于一行文字（含上下各 3px 余量），不应是整段多行高。
            assert!(rect.height() < 60.0, "链接矩形异常高，可能吞掉整段: {rect:?}");
        });
    }

    #[test]
    fn display_base_size_flows_through_reset() {
        // 用户把字号设成 24px：基准 15px × 1.6 = 24px。
        let scale = display_scale(24.0, 1.0);
        assert!((15.0 * scale - 24.0).abs() < 0.01);
        // 标题同样按倍率放大，不能退回固定 24px。
        assert!((24.0 * scale - 38.4).abs() < 0.01);
    }

    /// 工具栏「插入表格」生成的源码必须在展示态渲染成网格，而不是原样显示 | --- |。
    #[test]
    fn markdown_table_renders_as_grid_not_raw_syntax() {
        use crate::ui::editor_view::markdown_table_source;
        let src = markdown_table_source(3, 3);
        egui::__run_test_ui(|ui| {
            let (_links, lines) = render_to_text(
                ui,
                &src,
                Color32::BLACK,
                15.0,
                1.0,
                egui::FontFamily::Proportional,
                1.0,
            );
            assert!(!lines.iter().any(|l| l.contains("---")), "分隔符行不应显示: {lines:?}");
            assert_eq!(lines.len(), 3, "3×3 表格应落笔 3 行: {lines:?}");
        });
    }

    #[test]
    fn display_font_scale_still_applies() {
        let scale = display_scale(15.0, 1.5);
        assert!((15.0 * scale - 22.5).abs() < 0.01);
    }

    /// 行内 `@时间 [重复规则]` 在展示态用 78% 字号与淡化墨色，且原文一字不改。
    #[test]
    fn inline_reminder_mark_is_smaller_and_muted_in_display() {
        egui::__run_test_ui(|ui| {
            let scale = display_scale(18.0, 1.0);
            let mut r = super::Renderer::new(
                ui,
                Color32::BLACK,
                egui::FontFamily::Proportional,
                scale,
                1.0,
                1.3,
            );
            let src = "交报表 @2026-12-29 09:00 每天 备注";
            r.append_with_reminder_marks(src);
            assert_eq!(r.job.text, src, "仅改样式，不改动显示文本");
            let body = r.job.sections.first().expect("正文节应存在");
            assert!((body.format.font_id.size - 15.0 * scale).abs() < 0.01);
            assert_eq!(body.format.color, Color32::BLACK);
            let mark = r.job.sections.iter()
                .find(|s| r.job.text[s.byte_range.start.0..s.byte_range.end.0].contains("@2026"))
                .expect("提醒标记节应存在");
            assert_eq!(
                mark.format.font_id.size,
                crate::ui::reminder_mark_font_size(15.0 * scale)
            );
            assert_eq!(mark.format.color, crate::ui::reminder_mark_color(Color32::BLACK));
            assert!(mark.format.color.a() < 255, "浅纸墨色应淡化");
        });
    }

    /// 用户实测场景：编号列表、任务列表、项目符号列表、编号列表之间各隔一个真实空行。
    /// 空行补齐不能吃掉列表项尚未落笔的项目符号 / 编号前缀。
    #[test]
    fn list_markers_survive_blank_lines() {
        let src = concat!(
            "1. **第一条待办；**\n",
            "2. **第二条待办；**\n",
            "3. 《项目计划》调整说明；\n",
            "4. [补充材料整理；](https://example.com/)\n",
            "5. 信息回复汇总；\n",
            "\n",
            "- [ ] 测试任务列表\n",
            "\n",
            "- 测试项目符号列表\n",
            "\n",
            "1. 测试编号列表",
        );
        egui::__run_test_ui(|ui| {
            let (_links, lines) = render_to_text(
                ui,
                src,
                Color32::BLACK,
                15.0,
                1.0,
                egui::FontFamily::Proportional,
                1.0,
            );
            assert!(lines.contains(&"1.  第一条待办；".to_owned()), "{lines:?}");
            assert!(lines.contains(&"5.  信息回复汇总；".to_owned()), "{lines:?}");
            assert!(lines.contains(&"○ 测试任务列表".to_owned()), "{lines:?}");
            assert!(lines.contains(&"•  测试项目符号列表".to_owned()), "{lines:?}");
            assert!(lines.contains(&"1.  测试编号列表".to_owned()), "{lines:?}");
            // 三个段落间各有一个真实空行（" " 占一行高度）。
            assert_eq!(lines.iter().filter(|l| l.as_str() == " ").count(), 3, "{lines:?}");
        });
    }

    /// 回归：编辑态三行纯文本，回到显示态必须仍是三行，不能被 Markdown
    /// 软换行规则折叠成「第一行 第二行 第三行」（保存的源码本身一直带 \n）。
    #[test]
    fn plain_three_lines_keep_line_breaks_in_display() {
        let src = "第一行\n第二行\n第三行";
        egui::__run_test_ui(|ui| {
            let (_links, lines) = render_to_text(
                ui,
                src,
                Color32::BLACK,
                15.0,
                1.0,
                egui::FontFamily::Proportional,
                1.0,
            );
            assert_eq!(lines, vec!["第一行\n第二行\n第三行".to_owned()], "{lines:?}");
        });
    }

    /// 回归：列表项前缀必须在首 section 上设 wrap_indent，
    /// 让长条目折行续行与项目符号后的正文对齐，而非顶格回到「•」左侧。
    #[test]
    fn list_prefix_sets_hanging_indent() {
        egui::__run_test_ui(|ui| {
            let ink = Color32::BLACK;
            let family = egui::FontFamily::Proportional;
            let pf = super::base_format(ink, &family);
            let bullet_w = {
                let mut r = super::Renderer::new(ui, ink, family.clone(), 1.0, 1.0, 1.0);
                r.append_list_prefix("•  ", pf.clone());
                assert_eq!(r.job.sections.len(), 1);
                r.job.sections[0].wrap_indent
            };
            let numbered_w = {
                let mut r = super::Renderer::new(ui, ink, family, 1.0, 1.0, 1.0);
                r.append_list_prefix("12.  ", pf);
                r.job.sections[0].wrap_indent
            };
            assert!(bullet_w > 0.0, "圆点前缀应设置悬挂缩进");
            assert!(numbered_w > bullet_w, "编号前缀应比圆点更宽");
        });
    }
}


