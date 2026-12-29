//! 所见即所得编辑层：正文在磁盘上仍是 Markdown（`*.md` 可直接用记事本打开），
//! 但编辑态把 Markdown 标记符解析成「纯文本 + 逐字符样式」——用户选中文字点
//! B/I/H1 时只改样式，看不到 `*` / `#`。停止编辑时把样式编码回 Markdown 源。
//!
//! - `parse()`：Markdown 源 → (纯文本, 每 char 的样式)。标记符不进纯文本，
//!   所以 TextEdit 里看到的字符与光标索引完全对应，不再有淡化的 `*`。
//! - `encode()`：纯文本 + 样式 → Markdown 源。样式区间边界处插入标记符。
//! - 序号 `1. `、任务框 `- [ ] ` 属于可见文本，保留在纯文本里，与自动编号兼容。

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, Stroke};

/// 单个字符携带的格式（对应记事本格式栏的按钮）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CharStyle {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    /// 标题级别：0=正文，1=H1（标题），2=H2（副标题）。
    pub heading: u8,
    /// 链接目标 URL；非空表示该字符落在链接内。
    pub link: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleKind {
    Bold,
    Italic,
    Strike,
}

/// 无选区时按格式按钮进入的「待输入样式」状态（记事本状态机）。
///
/// - `None`   ：该样式未锁定，新增字符继承插入点左侧的样式（默认行为）。
/// - `Some(on)`：该样式已锁定，从光标处输入的新字符强制设为 on；
///              再点一次按钮切换 on/off。这样「点 B → 打字 → 再点 B 关掉」
///              能真正关闭，而不是退回继承左侧仍旧是粗体。
///
/// 只对 B/I/删除线三个「开关型」样式有意义，标题/链接不走这里。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PendingStyle {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub strike: Option<bool>,
}

impl PendingStyle {
    /// 取某个样式当前的锁定值。
    pub fn get(&self, kind: StyleKind) -> Option<bool> {
        match kind {
            StyleKind::Bold => self.bold,
            StyleKind::Italic => self.italic,
            StyleKind::Strike => self.strike,
        }
    }

    /// 切换某个样式的锁定值：未锁定则按 `current`（当前位置实际样式）取反后锁定，
    /// 已锁定则直接翻转。返回切换后的结果。
    pub fn toggle(&mut self, kind: StyleKind, current: bool) -> bool {
        let slot = match kind {
            StyleKind::Bold => &mut self.bold,
            StyleKind::Italic => &mut self.italic,
            StyleKind::Strike => &mut self.strike,
        };
        let next = Some(match *slot {
            Some(v) => !v,
            None => !current,
        });
        *slot = next;
        next.unwrap()
    }

    /// 把锁定的样式覆盖到新字符上；未锁定的位保持继承值不动。
    pub fn apply_to(&self, style: &mut CharStyle) {
        if let Some(v) = self.bold { style.bold = v; }
        if let Some(v) = self.italic { style.italic = v; }
        if let Some(v) = self.strike { style.strike = v; }
    }

    /// 供按钮高亮：锁定为 on 时点亮。
    pub fn is_on(&self, kind: StyleKind) -> bool {
        self.get(kind) == Some(true)
    }
}

impl CharStyle {
    pub fn has(&self, kind: StyleKind) -> bool {
        match kind {
            StyleKind::Bold => self.bold,
            StyleKind::Italic => self.italic,
            StyleKind::Strike => self.strike,
        }
    }
    pub fn toggle(&mut self, kind: StyleKind) {
        match kind {
            StyleKind::Bold => self.bold = !self.bold,
            StyleKind::Italic => self.italic = !self.italic,
            StyleKind::Strike => self.strike = !self.strike,
        }
    }
}

/// 解析结果：纯文本 + 与 chars 一一对应的样式数组。
#[derive(Clone, Debug)]
pub struct RichText {
    pub plain: String,
    pub styles: Vec<CharStyle>,
}

/// 行首标题前缀 → (标记长度, 级别)。
fn heading_prefix(chars: &[char]) -> (usize, u8) {
    let n = chars.iter().take_while(|&&c| c == '#').count();
    if (1..=6).contains(&n) && chars.get(n) == Some(&' ') {
        (n + 1, n.min(2) as u8)
    } else {
        (0, 0)
    }
}

/// 行内标记 → (标记长度, 样式种类)。kind: 0=粗体 1=斜体 2=删除线。
fn inline_mark(chars: &[char], i: usize, to: usize) -> Option<(usize, u8)> {
    if i + 2 <= to {
        if chars[i] == '*' && chars[i + 1] == '*' {
            return Some((2, 0));
        }
        if chars[i] == '~' && chars[i + 1] == '~' {
            return Some((2, 2));
        }
    }
    if i + 1 <= to && chars[i] == '*' {
        return Some((1, 1));
    }
    None
}

fn find_close(chars: &[char], from: usize, to: usize, mark: char, len: usize) -> Option<usize> {
    let mut i = from;
    while i + len <= to {
        if chars[i..i + len].iter().all(|&c| c == mark) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// 解析 `[文字](url)` → (']' 位置, ')' 之后位置, url)。
fn parse_link(chars: &[char], from: usize, to: usize) -> Option<(usize, usize, String)> {
    let bracket = (from..to).find(|&i| chars[i] == ']')?;
    if chars.get(bracket + 1) != Some(&'(') {
        return None;
    }
    let url_start = bracket + 2;
    let paren = (url_start..to).find(|&i| chars[i] == ')')?;
    if paren <= url_start {
        return None;
    }
    let url: String = chars[url_start..paren].iter().collect();
    Some((bracket, paren + 1, url))
}

/// 递归套用行内样式；只写 out[from..to]，标记符不进正文字符。
fn parse_inline(
    chars: &[char],
    out_plain: &mut String,
    out_styles: &mut Vec<CharStyle>,
    from: usize,
    to: usize,
    base: &CharStyle,
) {
    let mut i = from;
    let mut run = from;
    while i < to {
        if chars[i] == '[' {
            if let Some((bracket, end, url)) = parse_link(chars, i + 1, to) {
                if bracket > i + 1 {
                    for &c in &chars[run..i] {
                        out_plain.push(c);
                        out_styles.push(base.clone());
                    }
                    let mut ls = base.clone();
                    ls.link = url;
                    parse_inline(chars, out_plain, out_styles, i + 1, bracket, &ls);
                    i = end;
                    run = i;
                    continue;
                }
            }
        }
        let Some((len, kind)) = inline_mark(chars, i, to) else {
            i += 1;
            continue;
        };
        let mark = chars[i];
        let Some(close) = find_close(chars, i + len, to, mark, len) else {
            i += len;
            continue;
        };
        if close <= i + len {
            i += len;
            continue;
        }
        for &c in &chars[run..i] {
            out_plain.push(c);
            out_styles.push(base.clone());
        }
        let mut inner = base.clone();
        match kind {
            0 => inner.bold = true,
            1 => inner.italic = true,
            2 => inner.strike = true,
            _ => {}
        }
        parse_inline(chars, out_plain, out_styles, i + len, close, &inner);
        i = close + len;
        run = i;
    }
    for &c in &chars[run..to] {
        out_plain.push(c);
        out_styles.push(base.clone());
    }
}

/// 行首列表标记的字符数（`1. `=3、`- [ ] `=6、`- `=2），非列表行返回 0。
/// 标记均为 ASCII，故字符数==字节数，可直接用于字符串切片。
pub fn list_marker_len(line: &str) -> usize {
    for m in ["- [ ] ", "- [x] ", "- ", "* ", "+ "] {
        if line.starts_with(m) {
            return m.chars().count();
        }
    }
    let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && line[digits..].starts_with(". ") {
        return digits + 2;
    }
    0
}

/// 兼容旧数据：编辑态全选加粗时曾把 `1. xxx` 写成 `**1. xxx**`。
/// pulldown-cmark 不认「以样式标记开头的行」为列表项，会把相邻列表项合并、
/// 并从 1 重新编号，于是编辑态的 1~5 在显示态变成「1、2 挤一行 + 1、2、3」。
/// 这里把行首样式标记移到列表标记之后，恢复标准 markdown：`**1. xxx**`
/// → `1. **xxx**`。编辑态 parse 与显示态 markdown::render 共用，保证两态一致。
pub fn normalize_styled_list_markers(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    for part in text.split_inclusive('\n') {
        let has_nl = part.ends_with('\n');
        let line = part.strip_suffix('\n').unwrap_or(part);
        // 收集行首成对的样式开启标记：** / ~~ / *
        let mut prefix = 0usize;
        loop {
            let rest = &line[prefix..];
            if rest.starts_with("**") || rest.starts_with("~~") {
                prefix += 2;
            } else if rest.starts_with('*') {
                prefix += 1;
            } else {
                break;
            }
        }
        if prefix > 0 {
            let after = &line[prefix..];
            let marker_len = list_marker_len(after);
            if marker_len > 0 {
                // 列表标记原样前置，样式开启标记移到标记之后；结尾闭合标记保留原位。
                out.push_str(&after[..marker_len]);
                out.push_str(&line[..prefix]);
                out.push_str(&after[marker_len..]);
            } else {
                out.push_str(line);
            }
        } else {
            out.push_str(line);
        }
        if has_nl {
            out.push('\n');
        }
    }
    out
}

/// 回车续写列表：在刚插入的换行后自动补上同类型的下一项标记。
/// 用 old_plain 与 rich.plain 的公共前缀精确定位回车插入点，避免误判粘贴 / 删除。
/// 返回插入标记的 char 数（调用方据此把光标移到标记之后），无需续写时返回 None。
pub fn continue_list_on_enter(rich: &mut RichText, old_plain: &str) -> Option<usize> {
    let old: Vec<char> = old_plain.chars().collect();
    let new: Vec<char> = rich.plain.chars().collect();
    // 只处理「恰好在光标处插入一个 \n」的纯回车，避免干扰粘贴整段文本。
    if new.len() != old.len() + 1 {
        return None;
    }
    let mut pre = 0usize;
    while pre < old.len() && old[pre] == new[pre] {
        pre += 1;
    }
    if new.get(pre) != Some(&'\n') || pre == 0 {
        return None;
    }
    let line_start = old[..pre]
        .iter()
        .rposition(|&c| c == '\n')
        .map(|i| i + 1)
        .unwrap_or(0);
    let line: String = old[line_start..pre].iter().collect();
    let indent_len = line.chars().take_while(|&c| c == ' ' || c == '\t').count();
    let trimmed: String = line.chars().skip(indent_len).collect();
    let body = strip_any_marker(&trimmed);
    if body.chars().count() == trimmed.chars().count() {
        return None; // 不是列表行
    }
    // 空列表项再回车 = 结束列表，不续写。
    if body.trim().is_empty() {
        return None;
    }
    let marker = if trimmed.starts_with("- [ ] ") || trimmed.starts_with("- [x] ") {
        "- [ ] ".to_owned()
    } else if trimmed.starts_with("- ") {
        "- ".to_owned()
    } else if trimmed.starts_with("* ") {
        "* ".to_owned()
    } else if trimmed.starts_with("+ ") {
        "+ ".to_owned()
    } else {
        let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && trimmed[digits..].starts_with(". ") {
            let num: u64 = trimmed[..digits].parse().unwrap_or(1);
            format!("{}. ", num.saturating_add(1))
        } else {
            return None;
        }
    };
    let indent: String = line.chars().take(indent_len).collect();
    let ins = format!("{indent}{marker}");
    let ins_chars: Vec<char> = ins.chars().collect();
    let at = pre + 1; // char 索引，紧跟在换行之后
    let byte_at = rich
        .plain
        .char_indices()
        .nth(at)
        .map(|(b, _)| b)
        .unwrap_or(rich.plain.len());
    if rich.styles.len() < new.len() {
        rich.styles.resize(new.len(), CharStyle::default());
    }
    // 标记本身用默认样式，避免继承上一行的粗体 / 链接 / 标题。
    rich.styles.splice(
        at..at,
        std::iter::repeat_n(CharStyle::default(), ins_chars.len()),
    );
    rich.plain.insert_str(byte_at, &ins);
    Some(ins_chars.len())
}

/// 显示态专用的 Markdown 规范化，返回 (规范化文本, 每行是否为「原文真实空行」)。
/// 1. 修复旧数据 `**1. xxx**` 的样式包裹编号；
/// 2. 连续有序列表块重编号 1,2,3…（与编辑态所见编号一致）；
/// 3. 在「列表项之后的非列表正文行」前补一个空行，阻断 CommonMark 的懒续行，
///    否则 `5. 信息回复汇总；\n测试` 会被解析成 `5. 信息回复汇总；测试`，
///    与编辑态「两行」的显示不一致。
///
/// 第 3 步补的空行只用于解析，标记 `false`，渲染时不会多出空行；原文里用户
/// 真正敲出的空行标记 `true`，显示态据此还原空行高度，与编辑态所见一致。
pub fn normalize_for_display_with_blanks(text: &str) -> (String, Vec<bool>) {
    let styled = normalize_styled_list_markers(text);
    let orig_lines: Vec<&str> = text.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(styled.lines().count() + 4);
    let mut real_blanks: Vec<bool> = Vec::with_capacity(out.capacity());
    let mut counters: Vec<(usize, u64)> = Vec::new();
    let mut in_fence = false;
    let mut prev_is_list = false;
    let mut orig_idx = 0usize;

    for line in styled.split('\n') {
        let trimmed = line.trim_start_matches([' ', '\t']);
        let indent = line.len() - trimmed.len();
        let orig_blank = orig_lines
            .get(orig_idx)
            .is_some_and(|l| l.trim().is_empty());
        orig_idx += 1;

        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            counters.clear();
            out.push(line.to_owned());
            real_blanks.push(false);
            prev_is_list = false;
            continue;
        }
        if in_fence {
            out.push(line.to_owned());
            real_blanks.push(false);
            continue;
        }

        let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
        let after = &trimmed[digits..];
        let is_ordered = digits > 0 && (after.starts_with(". ") || after.starts_with(") "));
        let is_bullet = ["- [ ] ", "- [x] ", "- ", "* ", "+ "]
            .iter()
            .any(|m| trimmed.starts_with(m));

        if is_ordered {
            while counters.last().is_some_and(|(ind, _)| *ind > indent) {
                counters.pop();
            }
            let number = match counters.last_mut() {
                Some((ind, next)) if *ind == indent => {
                    *next += 1;
                    *next
                }
                _ => {
                    counters.push((indent, 1));
                    1
                }
            };
            out.push(format!("{}{number}{}{}", &line[..indent], &after[..2], &after[2..]));
            real_blanks.push(false);
            prev_is_list = true;
        } else if is_bullet {
            counters.clear();
            out.push(line.to_owned());
            real_blanks.push(false);
            prev_is_list = true;
        } else {
            if !trimmed.is_empty() {
                counters.clear();
                // 列表项后紧跟的非列表正文：补空行结束列表，避免懒续行合并。
                if prev_is_list && out.last().is_some_and(|s| !s.is_empty()) {
                    out.push(String::new());
                    real_blanks.push(false);
                }
                prev_is_list = false;
            }
            out.push(line.to_owned());
            real_blanks.push(orig_blank);
        }
    }
    (out.join("\n"), real_blanks)
}

#[allow(dead_code)]
pub fn normalize_for_display(text: &str) -> String {
    normalize_for_display_with_blanks(text).0
}

/// Markdown 源 → 所见即所得的 (纯文本, 样式)。
pub fn parse(src: &str) -> RichText {
    let normalized = normalize_styled_list_markers(src);
    let src = normalized.as_str();
    let mut rich = RichText {
        plain: String::new(),
        styles: Vec::new(),
    };
    for part in src.split_inclusive('\n') {
        let line = part.strip_suffix('\n').unwrap_or(part);
        let chars: Vec<char> = line.chars().collect();
        if chars.is_empty() {
            if part.ends_with('\n') {
                rich.plain.push('\n');
                rich.styles.push(CharStyle::default());
            }
            continue;
        }
        let (prefix, level) = heading_prefix(&chars);
        let mut base = CharStyle::default();
        base.heading = level;
        parse_inline(&chars, &mut rich.plain, &mut rich.styles, prefix, chars.len(), &base);
        if part.ends_with('\n') {
            rich.plain.push('\n');
            rich.styles.push(CharStyle::default());
        }
    }
    rich
}

/// 给一段字符序列追加样式标记，返回 Markdown 文本。
fn encode_inline(chars: &[char], styles: &[CharStyle]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let s = &styles[i];
        let prev = if i > 0 { &styles[i - 1] } else { &CharStyle::default() };
        // 关闭：链接 → 删除线 → 斜体 → 粗体
        if prev.link != s.link && !prev.link.is_empty() {
            out.push_str("](");
            out.push_str(&prev.link);
            out.push(')');
        }
        if prev.strike && !s.strike {
            out.push_str("~~");
        }
        if prev.italic && !s.italic {
            out.push('*');
        }
        if prev.bold && !s.bold {
            out.push_str("**");
        }
        // 开启：粗体 → 斜体 → 删除线 → 链接
        if !prev.bold && s.bold {
            out.push_str("**");
        }
        if !prev.italic && s.italic {
            out.push('*');
        }
        if !prev.strike && s.strike {
            out.push_str("~~");
        }
        if prev.link != s.link && !s.link.is_empty() {
            out.push('[');
        }
        out.push(chars[i]);
        i += 1;
    }
    if let Some(last) = styles.last() {
        if !last.link.is_empty() {
            out.push_str("](");
            out.push_str(&last.link);
            out.push(')');
        }
        if last.strike {
            out.push_str("~~");
        }
        if last.italic {
            out.push('*');
        }
        if last.bold {
            out.push_str("**");
        }
    }
    out
}

/// 纯文本 + 样式 → Markdown 源。标题级别在行首加 `#`/`##`。
pub fn encode(rich: &RichText) -> String {
    let chars: Vec<char> = rich.plain.chars().collect();
    let mut out = String::new();
    let mut line_idx = 0usize;
    let mut first = true;
    for part in rich.plain.split_inclusive('\n') {
        if !first {
            out.push('\n');
        }
        first = false;
        let has_nl = part.ends_with('\n');
        let n = part.chars().count() - if has_nl { 1 } else { 0 };
        let lc: Vec<char> = chars[line_idx..line_idx + n].to_vec();
        let ls: Vec<CharStyle> = rich
            .styles
            .get(line_idx..line_idx + n)
            .unwrap_or(&[])
            .to_vec();
        let level = ls.first().map(|s| s.heading).unwrap_or(0);
        if level > 0 {
            for _ in 0..level {
                out.push('#');
            }
            out.push(' ');
        }
        // 列表标记必须露在样式标记之外（写成 `1. **xxx**` 而非 `**1. xxx**`），
        // 否则显示态的 markdown 解析器不认它是列表项，会把整段重新编号。
        let line_str: String = lc.iter().collect();
        let marker_len = if level > 0 { 0 } else { list_marker_len(&line_str) };
        if marker_len > 0 {
            out.push_str(&line_str[..marker_len]);
            out.push_str(&encode_inline(&lc[marker_len..], &ls[marker_len.min(ls.len())..]));
        } else {
            out.push_str(&encode_inline(&lc, &ls));
        }
        line_idx += n + if has_nl { 1 } else { 0 };
    }
    out
}

/// 用逐字符样式构造编辑态 LayoutJob：只渲染纯文本，标记符不出现。
/// `line_spacing` / `row_ratio` 与展示态共用，1.0× 时保持 egui 默认行高。
pub fn edit_job(
    rich: &RichText,
    font_id: FontId,
    ink: Color32,
    wrap_width: f32,
    line_spacing: f32,
    row_ratio: f32,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    let base = TextFormat::simple(font_id.clone(), ink);
    // 与展示态同一套标记识别口径，编辑态里 `@时间 [重复规则]` 同样弱化。
    let mut in_mark = vec![false; rich.plain.chars().count()];
    let mark_len = in_mark.len();
    for (a, b) in crate::reminder::inline_marker_char_ranges(&rich.plain, crate::note::now_sec()) {
        for v in in_mark.iter_mut().take(b.min(mark_len)).skip(a.min(mark_len)) {
            *v = true;
        }
    }
    for (idx, ch) in rich.plain.chars().enumerate() {
        let s = rich.styles.get(idx).cloned().unwrap_or_default();
        let mut f = base.clone();
        if s.heading == 1 {
            f.font_id.size = font_id.size * 1.6;
        } else if s.heading == 2 {
            f.font_id.size = font_id.size * 1.35;
        }
        if s.bold {
            f.font_id.size += 1.0;
            f.color = ink.gamma_multiply(1.35);
        }
        if s.italic {
            f.italics = true;
        }
        if s.strike {
            f.strikethrough = Stroke::new(1.0, ink);
        }
        if !s.link.is_empty() {
            f.color = Color32::from_rgb(70, 130, 220);
            f.underline = Stroke::new(1.0, f.color);
        }
        if in_mark[idx] {
            f.font_id.size = crate::ui::reminder_mark_font_size(f.font_id.size);
            f.color = crate::ui::reminder_mark_color(f.color);
        }
        if line_spacing > 1.0 {
            f.line_height = Some((row_ratio * f.font_id.size * line_spacing).round());
        }
        job.append(&ch.to_string(), 0.0, f);
    }
    job
}

/// 对字符区间 [a,b) 应用「切换」样式：区间内全部已设置则取消，否则全部设置。
pub fn toggle_style(rich: &mut RichText, a: usize, b: usize, kind: StyleKind) {
    let a = a.min(rich.styles.len());
    let b = b.min(rich.styles.len()).max(a);
    if a == b {
        return;
    }
    let all_on = rich.styles[a..b].iter().all(|s| s.has(kind));
    for s in &mut rich.styles[a..b] {
        if all_on {
            match kind {
                StyleKind::Bold => s.bold = false,
                StyleKind::Italic => s.italic = false,
                StyleKind::Strike => s.strike = false,
            }
        } else {
            s.toggle(kind);
        }
    }
}

/// 对区间所在行的所有字符设置标题级别（0 = 正文）。
pub fn set_heading(rich: &mut RichText, a: usize, b: usize, level: u8) {
    let n = rich.styles.len();
    if n == 0 {
        return;
    }
    let a = a.min(n - 1);
    let b = b.min(n).max(a + 1);
    let chars: Vec<char> = rich.plain.chars().collect();
    let line_of = |idx: usize| -> (usize, usize) {
        let start = chars[..idx.min(chars.len())]
            .iter()
            .rposition(|&c| c == '\n')
            .map(|p| p + 1)
            .unwrap_or(0);
        let end = chars[idx.min(chars.len())..]
            .iter()
            .position(|&c| c == '\n')
            .map(|p| idx + p)
            .unwrap_or(chars.len());
        (start, end)
    };
    let (s0, e0) = line_of(a);
    let (s1, e1) = line_of(b.saturating_sub(1));
    for s in &mut rich.styles[s0..e0.min(n)] {
        s.heading = level;
    }
    if s1 != s0 {
        for s in &mut rich.styles[s1..e1.min(n)] {
            s.heading = level;
        }
    }
}

/// 给区间设置链接 URL；URL 为空则清除链接。
pub fn set_link(rich: &mut RichText, a: usize, b: usize, url: &str) {
    let a = a.min(rich.styles.len());
    let b = b.min(rich.styles.len()).max(a);
    for s in &mut rich.styles[a..b] {
        s.link = url.to_owned();
    }
}

/// 识别 plain 中 pos 所在行的行首列表标记，返回规范化 marker。
pub fn list_marker_at(plain: &str, pos: usize) -> Option<String> {
    let chars: Vec<char> = plain.chars().collect();
    let n = chars.len();
    if n == 0 {
        return None;
    }
    let p = pos.min(n);
    let ls = chars[..p].iter().rposition(|&c| c == '\n').map(|i| i + 1).unwrap_or(0);
    let le = chars[p..].iter().position(|&c| c == '\n').map(|i| p + i).unwrap_or(n);
    let line: String = chars[ls..le].iter().collect();
    let t = line.trim_start();
    if t.starts_with("- [ ] ") || t.starts_with("- [x] ") {
        return Some("- [ ] ".to_owned());
    }
    if t.starts_with("- ") {
        return Some("- ".to_owned());
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && t[digits..].starts_with(". ") {
        return Some("1. ".to_owned());
    }
    None
}

/// 列表标记种类：判断「再次点击是否取消」时按种类比较，
/// 这样编号列表的 `1. ` / `2. ` 与任务的 `- [ ] ` / `- [x] ` 也能正确识别。
#[derive(Clone, Copy, PartialEq, Eq)]
enum ListKind {
    Bullet,
    Ordered,
    Task,
}

fn marker_kind(marker: &str) -> Option<ListKind> {
    let t = marker.trim_start();
    if t.starts_with("- [ ] ") || t.starts_with("- [x] ") {
        Some(ListKind::Task)
    } else if t.starts_with("- ") {
        Some(ListKind::Bullet)
    } else {
        let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && t[digits..].starts_with(". ") {
            Some(ListKind::Ordered)
        } else {
            None
        }
    }
}

/// 把选区 [a,b) 涉及的所有行统一设为列表样式；无选区时只处理光标所在行。
/// 与 Windows 记事本一致：选区跨多行时每行都加标记，编号按 1. 2. 3. 递增；
/// 若这些行已全部是同一种列表，则再次点击取消列表。
/// 返回新 plain 中「受影响行」的区间，供格式栏恢复选区（连续点三个列表按钮）。
/// 按钮菜单与 Alt+X 快捷键共用此逻辑。
pub fn set_list_marker(rich: &mut RichText, a: usize, b: usize, marker: &str) -> Option<(usize, usize)> {
    let chars: Vec<char> = rich.plain.chars().collect();
    let n = chars.len();
    if n == 0 {
        return None;
    }
    let kind = marker_kind(marker)?;

    // 无选区（光标单点）退化到光标所在行；选区端点落在行首时不误带下一行。
    let had_selection = b > a;
    let a = a.min(n - 1);
    let b = if b <= a { a + 1 } else { b.min(n) };

    // 收集所有被选区碰到的完整行（不含换行符本身）。
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    while i < n {
        let end = chars[i..].iter().position(|&c| c == '\n').map(|p| i + p).unwrap_or(n);
        if i < b && end >= a {
            spans.push((i, end));
        }
        i = if end < n { end + 1 } else { n };
    }
    if spans.is_empty() {
        return None;
    }

    // 全部已是同一种列表 → 取消；否则统一转成目标列表。
    let all_same = spans.iter().all(|&(s, e)| {
        let line: String = chars[s..e].iter().collect();
        marker_kind(line.trim_start()) == Some(kind)
    });

    let old_styles = &rich.styles;
    let mut next_chars: Vec<char> = Vec::with_capacity(n + spans.len() * 6);
    let mut next_styles: Vec<CharStyle> = Vec::with_capacity(n + spans.len() * 6);
    // 编号列表要续接上方紧邻的同级有序列表，而不是永远从 1 开始。
    // 例：已有 1~5 项，光标在第 6 行点「编号列表」应得到 6. 而非 1.，
    // 否则退出编辑时 store::normalize_ordered_lists 又会重排成 6.，两态跳变。
    let first_start = spans.first().map(|&(s, _)| s).unwrap_or(n);
    let first_indent = spans
        .first()
        .map(|&(s, e)| {
            let line: String = chars[s..e].iter().collect();
            line.chars().take_while(|c| c.is_whitespace()).count()
        })
        .unwrap_or(0);
    let mut order_no = 1usize;
    if kind == ListKind::Ordered {
        let mut i = first_start;
        while i > 0 {
            // 定位上一条完整行
            let prev_end = i - 1; // 跳过换行符
            let line_start = chars[..prev_end]
                .iter()
                .rposition(|&c| c == '\n')
                .map(|p| p + 1)
                .unwrap_or(0);
            let line: String = chars[line_start..prev_end].iter().collect();
            let indent = line.chars().take_while(|c| c.is_whitespace()).count();
            let trimmed = line.trim_start();
            let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
            let is_ordered = digits > 0 && trimmed[digits..].starts_with(". ");
            if is_ordered {
                if indent == first_indent {
                    if let Ok(num) = trimmed[..digits].parse::<usize>() {
                        order_no = num + 1;
                    }
                    break;
                }
                if indent < first_indent {
                    break; // 更浅一级：属于另一个列表，不续接
                }
                // 更深的嵌套列表：继续往上找同级父项
            } else if !trimmed.is_empty() {
                break; // 非空非列表行：列表块结束
            }
            i = line_start;
        }
    }


    let tail_start = spans.last().map(|&(_, e)| if e < n { e + 1 } else { n }).unwrap_or(n);

    // 选区之前的行原样保留（第一段受影响行可能不是第 1 行）。
    next_chars.extend(chars[..first_start].iter());
    next_styles.extend((0..first_start).map(|k| old_styles.get(k).cloned().unwrap_or_default()));

    for &(s, e) in &spans {
        let line: String = chars[s..e].iter().collect();
        let indent_chars = line.chars().take_while(|c| c.is_whitespace()).count();
        let trimmed: String = line.chars().skip(indent_chars).collect();
        let body = strip_any_marker(&trimmed);
        let marker_chars = trimmed.chars().count() - body.chars().count();
        let body_start = indent_chars + marker_chars;

        let line_styles: Vec<CharStyle> = (s..e)
            .map(|k| old_styles.get(k).cloned().unwrap_or_default())
            .collect();
        let inherit = line_styles
            .get(body_start)
            .or_else(|| line_styles.last())
            .cloned()
            .unwrap_or_default();

        // 缩进沿用原样式，正文沿用原样式；新增/移除的标记字符继承正文首字符样式。
        next_chars.extend(chars[s..s + indent_chars.min(e - s)].iter());
        next_styles.extend(line_styles[..indent_chars.min(line_styles.len())].iter().cloned());

        if !all_same {
            let applied = match kind {
                ListKind::Ordered => format!("{}. ", order_no),
                ListKind::Bullet | ListKind::Task => marker.to_owned(),
            };
            if kind == ListKind::Ordered {
                order_no += 1;
            }
            next_chars.extend(applied.chars());
            next_styles.extend(std::iter::repeat_n(inherit.clone(), applied.chars().count()));
        }

        let body_chars: Vec<char> = body.chars().collect();
        next_chars.extend(body_chars.iter());
        let from = body_start.min(line_styles.len());
        let mut body_styles: Vec<CharStyle> = line_styles[from..].to_vec();
        body_styles.resize(body_chars.len(), inherit.clone());
        next_styles.extend(body_styles);

        if e < n {
            next_chars.push('\n');
            next_styles.push(old_styles.get(e).cloned().unwrap_or_default());
        }
    }

    let selected_end_in_new = next_chars.len();
    // 把未触及的尾部（若选区没到文末）拼回去。
    next_chars.extend(chars[tail_start..].iter());
    next_styles.extend((tail_start..n).map(|k| old_styles.get(k).cloned().unwrap_or_default()));

    rich.plain = next_chars.into_iter().collect();
    rich.styles = next_styles;

    had_selection.then_some((first_start, selected_end_in_new))
}

/// 剥掉行首的列表标记，保留正文。
fn strip_any_marker(line: &str) -> &str {
    for m in ["- [ ] ", "- [x] ", "- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(m) {
            return rest;
        }
    }
    let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && line[digits..].starts_with(". ") {
        return &line[digits + 2..];
    }
    line
}

/// 删除线与任务完成态联动：在选区涉及的行上把 `- [ ] ` ↔ `- [x] ` 同步切换。
/// done=true（加删除线）→ 勾选 ✔；done=false（取消删除线）→ 退回 ⭕。
/// 供底部删除线按钮与 Ctrl+Shift+G 快捷键共用。
pub fn toggle_task_done(rich: &mut RichText, a: usize, b: usize, done: bool) {
    let n = rich.plain.chars().count();
    if n == 0 {
        return;
    }
    let a = a.min(n.saturating_sub(1));
    let b = b.min(n).max(a + 1);
    let chars: Vec<char> = rich.plain.chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(n);
    let mut i = 0usize;
    while i < n {
        let line_start = i;
        let line_end = chars[i..].iter().position(|&c| c == '\n').map(|p| i + p).unwrap_or(n);
        let line: String = chars[line_start..line_end].iter().collect();
        let intersects = line_start < b && line_end >= a;
        let trimmed = line.trim_start();
        let indent_len = line.len() - trimmed.len();
        let replaced = if intersects && done && trimmed.starts_with("- [ ] ") {
            format!("{}{}", &line[..indent_len], trimmed.replacen("- [ ] ", "- [x] ", 1))
        } else if intersects && !done && trimmed.starts_with("- [x] ") {
            format!("{}{}", &line[..indent_len], trimmed.replacen("- [x] ", "- [ ] ", 1))
        } else {
            line.clone()
        };
        out.extend(replaced.chars());
        if line_end < n {
            out.push('\n');
        }
        i = if line_end < n { line_end + 1 } else { n };
    }
    rich.plain = out.into_iter().collect();
}

/// 清除区间内所有样式（保留字符本身）。
pub fn clear_format(rich: &mut RichText, a: usize, b: usize) {
    let a = a.min(rich.styles.len());
    let b = b.min(rich.styles.len()).max(a);
    for s in &mut rich.styles[a..b] {
        *s = CharStyle::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, FontId};

    #[test]
    fn normalize_styled_list_marker_keeps_list_semantics() {
        // 旧数据：编辑态全选加粗把编号包进了样式标记。
        let old = "**1. 第一条待办；**\n**2. 第二条待办；**\n1. 《项目计划》调整说明；\n2. 补充材料整理；\n3. 信息回复汇总；";
        let fixed = normalize_styled_list_markers(old);
        assert_eq!(
            fixed,
            "1. **第一条待办；**\n2. **第二条待办；**\n1. 《项目计划》调整说明；\n2. 补充材料整理；\n3. 信息回复汇总；"
        );
        // 规范化后再 parse：编号是普通正文，粗体只作用在正文上。
        let r = parse(&fixed);
        assert_eq!(
            r.plain,
            "1. 第一条待办；\n2. 第二条待办；\n1. 《项目计划》调整说明；\n2. 补充材料整理；\n3. 信息回复汇总；"
        );
        assert!(!r.styles[0].bold, "列表编号不应继承粗体");
        assert!(r.styles[3].bold, "列表正文应保持粗体");
    }

    #[test]
    fn encode_keeps_list_marker_outside_style() {
        // 构造「整行粗体」的所见即所得缓冲，写回时编号必须露在 ** 之外。
        let mut rich = parse("1. 第一条待办；");
        for s in &mut rich.styles {
            s.bold = true;
        }
        assert_eq!(encode(&rich), "1. **第一条待办；**");
    }

    #[test]
    fn parse_strips_bold_markers() {
        let r = parse("**粗体**测试");
        assert_eq!(r.plain, "粗体测试");
        assert!(r.styles[0].bold && r.styles[1].bold);
        assert!(!r.styles[2].bold);
    }

    #[test]
    fn parse_strips_heading_markers() {
        let r = parse("## 你好\n正文");
        assert_eq!(r.plain, "你好\n正文");
        assert_eq!(r.styles[0].heading, 2);
        assert_eq!(r.styles[3].heading, 0);
    }

    #[test]
    fn roundtrip_bold_italic() {
        let src = "**粗体**和*斜体*";
        assert_eq!(encode(&parse(src)), src);
    }

    #[test]
    fn roundtrip_heading_and_strike() {
        let src = "# 标题\n普通 ~~删除~~ 文字";
        assert_eq!(encode(&parse(src)), src);
    }

    #[test]
    fn roundtrip_link() {
        let src = "访问 [腾讯](https://qq.com) 官网";
        let r = parse(src);
        assert_eq!(r.plain, "访问 腾讯 官网");
        assert_eq!(encode(&r), src);
    }

    #[test]
    fn set_link_applies_only_to_frozen_range() {
        // 链接弹窗跨帧后必须用在打开时冻结的区间，而不是失焦后的空光标区间。
        let mut r = parse("1. 示例站点名称");
        // 空区间 [c,c) 不应写入任何链接（这正是之前的 bug）。
        set_link(&mut r, 3, 3, "https://example.com");
        assert_eq!(encode(&r), "1. 示例站点名称");
        // 冻结区间 [3,9) 只给这 6 个字加链接，前后缀保持纯文本。
        set_link(&mut r, 3, 9, "https://example.com");
        assert_eq!(encode(&r), "1. [示例站点名称](https://example.com)");
    }

    #[test]
    fn toggle_task_done_links_strike_to_checkbox() {
        let mut r = parse("- [ ] 待办事项\n- [ ] 第二项");
        let n = r.plain.chars().count();
        // 加删除线 → 两行都勾选
        toggle_task_done(&mut r, 0, n, true);
        assert_eq!(r.plain, "- [x] 待办事项\n- [x] 第二项");
        // 取消 → 退回未完成
        toggle_task_done(&mut r, 0, n, false);
        assert_eq!(r.plain, "- [ ] 待办事项\n- [ ] 第二项");
    }

    #[test]
    fn set_list_marker_replaces_existing_marker() {
        let mut r = parse("- 项目一");
        // 项目符号 → 编号 → 任务，正文「项目一」始终保留。
        set_list_marker(&mut r, 0, 0, "1. ");
        assert_eq!(r.plain, "1. 项目一");
        set_list_marker(&mut r, 0, 0, "- [ ] ");
        assert_eq!(r.plain, "- [ ] 项目一");
        assert_eq!(list_marker_at(&r.plain, 0).as_deref(), Some("- [ ] "));
    }

    #[test]
    fn set_list_marker_applies_to_every_selected_line() {
        let src = "1. 第一条待办\n- 第二条待办\n1. 《项目计划》调整\n2. 补充数据整理";
        let mut r = parse(src);

        // 每次操作都用新 plain 的区间（格式栏会把选区恢复到受影响行）。
        let n = r.plain.chars().count();
        let restored = set_list_marker(&mut r, 0, n, "- ");
        assert_eq!(restored, Some((0, r.plain.chars().count())));
        assert_eq!(
            r.plain,
            "- 第一条待办\n- 第二条待办\n- 《项目计划》调整\n- 补充数据整理"
        );

        // 编号按记事本顺序重排，而不是每行都写 1.。
        let n = r.plain.chars().count();
        set_list_marker(&mut r, 0, n, "1. ");
        assert_eq!(
            r.plain,
            "1. 第一条待办\n2. 第二条待办\n3. 《项目计划》调整\n4. 补充数据整理"
        );

        let n = r.plain.chars().count();
        set_list_marker(&mut r, 0, n, "- [ ] ");
        assert_eq!(
            r.plain,
            "- [ ] 第一条待办\n- [ ] 第二条待办\n- [ ] 《项目计划》调整\n- [ ] 补充数据整理"
        );

        // 再次点击同一种列表：整段取消，正文与换行保持不变。
        let n = r.plain.chars().count();
        set_list_marker(&mut r, 0, n, "- [ ] ");
        assert_eq!(
            r.plain,
            "第一条待办\n第二条待办\n《项目计划》调整\n补充数据整理"
        );
    }

    #[test]
    fn set_list_marker_keeps_bold_and_unselected_lines() {
        let mut r = parse("**首行粗体**\n第二行\n未触及行");
        assert!(r.styles[0].bold);
        let a = r.plain.chars().position(|c| c == '第').unwrap();
        let b = r.plain.chars().count();
        set_list_marker(&mut r, a, b, "- ");
        assert_eq!(r.plain, "首行粗体\n- 第二行\n- 未触及行");
        // 首行未被选区碰到，样式与文本都保持原样。
        assert!(r.styles[0].bold);
        // 第二行正文「第二行」的样式仍在，列表标记自身继承该样式。
        let second = r.plain.chars().position(|c| c == '第').unwrap();
        assert_eq!(r.plain.chars().nth(second), Some('第'));
        assert_eq!(r.styles.len(), r.plain.chars().count());
    }

    #[test]
    fn enter_continues_ordered_bullet_and_task_lists() {
        let src = "1. 第一条待办；\n2. 第二条待办；\n3. 《项目计划》调整说明；\n4. [补充材料整理；](https://example.com/)\n5. 信息回复汇总；";
        let mut r = parse(src);
        let old = r.plain.clone();
        // 模拟在文末回车：只插入一个 \n（随后用户输入「测试」之前）。
        r.plain.push('\n');
        r.styles.push(CharStyle::default());
        assert_eq!(continue_list_on_enter(&mut r, &old), Some(3));
        assert!(r.plain.ends_with("\n6. "));
        assert_eq!(r.styles.len(), r.plain.chars().count());
        // 标记本身不带粗体/链接，不会被写进样式标记里。
        let marker_start = r.plain.chars().count() - 3;
        assert!(r.styles[marker_start..].iter().all(|s| s == &CharStyle::default()));
        // 再输入「测试」后编码，写盘是标准 6. 测试。
        r.plain.push_str("测试");
        r.styles.resize(r.plain.chars().count(), CharStyle::default());
        assert!(encode(&r).ends_with("\n6. 测试"));

        // 项目符号 / 任务列表同样续写，任务项续为未勾选。
        let mut b = parse("- 甲");
        b.plain.push('\n');
        b.styles.push(CharStyle::default());
        assert_eq!(continue_list_on_enter(&mut b, "- 甲"), Some(2));
        assert_eq!(b.plain, "- 甲\n- ");

        let mut t = parse("- [x] 甲");
        t.plain.push('\n');
        t.styles.push(CharStyle::default());
        assert_eq!(continue_list_on_enter(&mut t, "- [x] 甲"), Some(6));
        assert_eq!(t.plain, "- [x] 甲\n- [ ] ");

        // 空列表项再回车：结束列表，不续写。
        let mut e = parse("1. 甲\n5. ");
        e.plain.push('\n');
        e.styles.push(CharStyle::default());
        assert_eq!(continue_list_on_enter(&mut e, "1. 甲\n5. "), None);
        assert_eq!(e.plain, "1. 甲\n5. \n");

        // 普通段落回车不续写。
        let mut p = parse("普通文字");
        p.plain.push('\n');
        p.styles.push(CharStyle::default());
        assert_eq!(continue_list_on_enter(&mut p, "普通文字"), None);
    }

    #[test]
    fn set_list_marker_continues_preceding_ordered_list() {
        let src = "1. 第一条待办；\n2. 第二条待办；\n3. 《项目计划》调整说明；\n4. 补充材料整理；\n5. 信息回复汇总；\n测试";
        let mut r = parse(src);
        let a = r.plain.chars().position(|c| c == '测').unwrap();
        set_list_marker(&mut r, a, a, "1. ");
        assert_eq!(
            r.plain,
            "1. 第一条待办；\n2. 第二条待办；\n3. 《项目计划》调整说明；\n4. 补充材料整理；\n5. 信息回复汇总；\n6. 测试"
        );
        assert_eq!(
            crate::store::normalize_ordered_lists(&encode(&r)),
            r.plain
        );
    }

    #[test]
    fn normalize_for_display_prevents_list_lazy_continuation() {
        // 旧数据 + 无编号续行：展示态不得把「测试」并进第 5 项，也不得重新编号。
        let raw = "1. **第一条待办；**\n2. **第二条待办；**\n3. 《项目计划》调整说明；\n4. [补充材料整理；](https://example.com/)\n5. 信息回复汇总；\n测试";
        let norm = normalize_for_display(raw);
        assert_eq!(
            norm,
            "1. **第一条待办；**\n2. **第二条待办；**\n3. 《项目计划》调整说明；\n4. [补充材料整理；](https://example.com/)\n5. 信息回复汇总；\n\n测试"
        );
        // 已有空行时保持幂等。
        assert_eq!(normalize_for_display(&norm), norm);
        // 连续编号块即使源里写 1,1 也能重排成 1,2,3。
        assert_eq!(
            normalize_for_display("1. A\n1. 测试"),
            "1. A\n2. 测试"
        );
        // 项目符号后的正文同样不并入列表项。
        assert_eq!(normalize_for_display("- A\n测试"), "- A\n\n测试");
    }

    #[test]
    fn display_blank_lines_distinguish_real_from_synthetic() {
        // 原文真实空行（列表项与「你好」之间）必须标记 true；
        // 为阻断懒续行而补的解析用空行必须标记 false，避免显示态多出空行。
        let real = "- [ ] 哦哦哦\n\n你好";
        let (norm, blanks) = normalize_for_display_with_blanks(real);
        assert_eq!(norm, "- [ ] 哦哦哦\n\n你好");
        assert_eq!(blanks, vec![false, true, false]);

        let synthetic = "- [ ] 哦哦哦\n你好";
        let (norm, blanks) = normalize_for_display_with_blanks(synthetic);
        assert_eq!(norm, "- [ ] 哦哦哦\n\n你好");
        assert_eq!(blanks, vec![false, false, false]);
        assert_eq!(norm.lines().count(), blanks.len());
    }

    #[test]
    fn user_scenario_edit_and_display_stay_identical() {
        // 复现用户操作链：进入编辑 → 末行回车输入「测试」→ 退出编辑 → 展示态解析。
        let disk = "1. **第一条待办；**\n2. **第二条待办；**\n3. 《项目计划》调整说明；\n4. [补充材料整理；](https://example.com/)\n5. 信息回复汇总；";
        let mut r = parse(disk);
        let old = r.plain.clone();
        // 回车插入 \n 并输入「测试」，sync_styles 对齐样式（此处均为默认）。
        r.plain.push('\n');
        r.styles.push(CharStyle::default());
        assert_eq!(continue_list_on_enter(&mut r, &old), Some(3));
        r.plain.push_str("测试");
        r.styles.resize(r.plain.chars().count(), CharStyle::default());
        let edited_plain = r.plain.clone();
        let saved = crate::store::normalize_ordered_lists(&normalize_styled_list_markers(&encode(&r)));
        // 保存后的 markdown 再 parse 回来，编辑态所见与编辑中完全一致。
        assert_eq!(parse(&saved).plain, edited_plain);
        // 展示态规范化后，「测试」是独立的第 6 项，不会并进第 5 项。
        assert_eq!(
            normalize_for_display(&saved),
            "1. **第一条待办；**\n2. **第二条待办；**\n3. 《项目计划》调整说明；\n4. [补充材料整理；](https://example.com/)\n5. 信息回复汇总；\n6. 测试"
        );
    }

    #[test]
    fn toggle_bold_on_selection() {
        let mut r = parse("中国武汉");
        toggle_style(&mut r, 2, 4, StyleKind::Bold);
        assert_eq!(encode(&r), "中国**武汉**");
        toggle_style(&mut r, 2, 4, StyleKind::Bold);
        assert_eq!(encode(&r), "中国武汉");
    }

    #[test]
    fn set_heading_on_second_line() {
        let mut r = parse("第一行\n实验\n第三行");
        let a = r.plain.chars().position(|c| c == '实').unwrap();
        set_heading(&mut r, a, a + 2, 1);
        assert_eq!(r.plain, "第一行\n实验\n第三行");
        assert_eq!(encode(&r), "第一行\n# 实验\n第三行");
    }

    #[test]
    fn clear_format_removes_all_markers() {
        let mut r = parse("**粗**体");
        clear_format(&mut r, 0, 2);
        assert_eq!(encode(&r), "粗体");
    }

    #[test]
    fn edit_job_has_no_marker_characters() {
        let r = parse("**粗体**");
        let job = edit_job(&r, FontId::proportional(14.0), Color32::BLACK, 100.0, 1.0, 1.35);
        assert_eq!(job.text, "粗体");
    }

    // ---- 记事本式待输入样式状态机 ----

    #[test]
    fn pending_first_click_uses_current_style_then_toggles() {
        let mut p = PendingStyle::default();
        // 光标在普通文字处（current=false）：首次点 B → 锁定开。
        assert!(p.toggle(StyleKind::Bold, false));
        assert_eq!(p.bold, Some(true));
        // 再点一次 → 锁定关（关键：能真正关掉，而不是退回继承）。
        assert!(!p.toggle(StyleKind::Bold, false));
        assert_eq!(p.bold, Some(false));
        // 第三次 → 又开。
        assert!(p.toggle(StyleKind::Bold, false));
        assert_eq!(p.bold, Some(true));
    }

    #[test]
    fn pending_first_click_in_bold_text_turns_off() {
        let mut p = PendingStyle::default();
        // 光标在粗体文字处（current=true）：首次点 B → 锁定关。
        assert!(!p.toggle(StyleKind::Bold, true));
        assert_eq!(p.bold, Some(false));
    }

    #[test]
    fn pending_apply_overrides_only_locked_bits() {
        let mut p = PendingStyle::default();
        p.bold = Some(true); // 只锁定粗体
        let mut s = CharStyle {
            bold: false,
            italic: true,  // 未锁定，应保留继承值
            strike: true,  // 未锁定，应保留继承值
            heading: 0,
            link: String::new(),
        };
        p.apply_to(&mut s);
        assert!(s.bold, "锁定的粗体应覆盖为开");
        assert!(s.italic, "未锁定的斜体应保留继承值 true");
        assert!(s.strike, "未锁定的删除线应保留继承值 true");

        // 锁定为关时也应覆盖（真正关闭继承来的粗体）。
        p.bold = Some(false);
        let mut s2 = CharStyle { bold: true, ..Default::default() };
        p.apply_to(&mut s2);
        assert!(!s2.bold, "锁定为关应覆盖继承来的粗体");
    }

    #[test]
    fn pending_does_not_leak_between_kinds() {
        let mut p = PendingStyle::default();
        p.toggle(StyleKind::Bold, false);
        assert!(p.is_on(StyleKind::Bold));
        assert!(!p.is_on(StyleKind::Italic));
        assert!(!p.is_on(StyleKind::Strike));
        p.toggle(StyleKind::Italic, false);
        assert!(p.is_on(StyleKind::Bold), "切斜体不应影响粗体锁定");
        assert!(p.is_on(StyleKind::Italic));
    }

    #[test]
    fn edit_job_mutes_inline_reminder_marker() {
        let rich = RichText {
            plain: "交报表 @2026-12-29 09:00 每天 备注".to_owned(),
            styles: vec![CharStyle::default(); "交报表 @2026-12-29 09:00 每天 备注".chars().count()],
        };
        let job = edit_job(&rich, FontId::proportional(18.0), Color32::BLACK, 400.0, 1.0, 1.3);
        assert_eq!(job.text, rich.plain, "编辑态不得改动原文");
        let body = &job.sections[0];
        assert!((body.format.font_id.size - 18.0).abs() < 0.01);
        let mark = job.sections.iter()
            .find(|s| job.text[s.byte_range.start.0..s.byte_range.end.0].contains("@2026"))
            .expect("标记节应存在");
        assert_eq!(mark.format.font_id.size, crate::ui::reminder_mark_font_size(18.0));
        assert_eq!(mark.format.color, crate::ui::reminder_mark_color(Color32::BLACK));
    }
}
