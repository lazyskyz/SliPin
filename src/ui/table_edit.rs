//! 块级编辑模型：把 Markdown 表格源码从纯文本流中识别为独立表格块，
//! 让编辑态能以网格形态呈现并直接填写单元格；写盘仍编码回标准 Markdown 表格。

use crate::ui::rich_edit::{encode, parse, CharStyle, RichText};

/// 表格块：第一行为表头，其余为数据行；列宽取所有行最大值。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableBlock {
    pub rows: Vec<Vec<String>>,
}

/// 编辑态正文块：文本段保留逐字符样式，表格段保存单元格纯文本。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditBlock {
    Text { plain: String, styles: Vec<CharStyle> },
    Table(TableBlock),
}

/// 拆分一行 `| a | b |` 的单元格，支持 `\|` 转义竖线，不去空白。
fn cells(line: &str) -> Vec<String> {
    let t = line.trim();
    if t.len() < 2 || !t.starts_with('|') || !t.ends_with('|') {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = t[1..t.len() - 1].chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            cur.push('|');
            chars.next();
        } else if c == '|' {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    out.push(cur);
    out
}

/// 是否为 Markdown 表格数据行：首尾 `|`，中间至少有一根分隔竖线。
fn is_table_row(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|') && t.ends_with('|') && t.len() >= 3 && t[1..t.len() - 1].contains('|')
}

/// 是否为表格分隔行：`| --- | :---: |`。
fn is_separator_row(line: &str) -> bool {
    let cs = cells(line);
    !cs.is_empty()
        && cs.iter().all(|c| {
            let s = c.trim().trim_start_matches(':').trim_end_matches(':');
            s.len() >= 3 && s.chars().all(|ch| ch == '-')
        })
}

fn escape_cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

/// 解析 Markdown 表格源码为表格块；非合法表格返回 None。
pub fn parse_table_source(src: &str) -> Option<TableBlock> {
    let lines: Vec<&str> = src.lines().collect();
    if lines.len() < 2 || !is_table_row(lines[0]) || !is_separator_row(lines[1]) {
        return None;
    }
    let cols = cells(lines[0]).len();
    let mut rows = Vec::with_capacity(lines.len() - 1);
    for (i, line) in lines.iter().enumerate() {
        if i == 1 {
            continue;
        }
        let cs = cells(line);
        if !is_table_row(line) || cs.len() != cols {
            return None;
        }
        rows.push(cs.into_iter().map(|c| c.trim().to_owned()).collect());
    }
    Some(TableBlock { rows })
}

/// 表格块编码为标准 Markdown 表格源码（第二行为分隔行）。
pub fn encode_table(t: &TableBlock) -> String {
    let cols = t.rows.first().map_or(0, Vec::len);
    if cols == 0 || t.rows.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    let write_row = |out: &mut String, row: &[String]| {
        out.push('|');
        for c in 0..cols {
            out.push(' ');
            out.push_str(&escape_cell(row.get(c).map_or("", String::as_str)));
            out.push_str(" |");
        }
        out.push('\n');
    };
    write_row(&mut out, &t.rows[0]);
    out.push('|');
    for _ in 0..cols {
        out.push_str(" --- |");
    }
    out.push('\n');
    for row in t.rows.iter().skip(1) {
        write_row(&mut out, row);
    }
    out
}

/// 把 RichText 按 Markdown 表格源码切分为文本段与表格段。
/// 只有「数据行 + 分隔行 + 同列数后续行」的连续块才识别为表格，避免误伤正文中的竖线。
pub fn split_blocks(rich: &RichText) -> Vec<EditBlock> {
    let chars: Vec<char> = rich.plain.chars().collect();
    // (行内容不含 \n, 行内各字符样式, 原行是否以 \n 结尾)
    let mut lines: Vec<(String, Vec<CharStyle>, bool)> = Vec::new();
    let mut idx = 0usize;
    for part in rich.plain.split_inclusive('\n') {
        let has_nl = part.ends_with('\n');
        let n = part.chars().count() - usize::from(has_nl);
        let text: String = chars[idx..idx + n].iter().collect();
        let st = rich.styles.get(idx..idx + n).unwrap_or(&[]).to_vec();
        lines.push((text, st, has_nl));
        idx += n + usize::from(has_nl);
    }

    let mut blocks = Vec::new();
    let mut buf_plain = String::new();
    let mut buf_styles = Vec::new();
    let mut i = 0usize;
    while i < lines.len() {
        if i + 1 < lines.len() && is_table_row(&lines[i].0) && is_separator_row(&lines[i + 1].0) {
            let cols = cells(&lines[i].0).len();
            let mut j = i;
            let mut src = String::new();
            while j < lines.len()
                && is_table_row(&lines[j].0)
                && (j <= i + 1 || cells(&lines[j].0).len() == cols)
            {
                src.push_str(&lines[j].0);
                src.push('\n');
                j += 1;
            }
            if let Some(table) = parse_table_source(&src) {
                if !buf_plain.is_empty() {
                    blocks.push(EditBlock::Text {
                        plain: std::mem::take(&mut buf_plain),
                        styles: std::mem::take(&mut buf_styles),
                    });
                }
                blocks.push(EditBlock::Table(table));
                i = j;
                continue;
            }
        }
        buf_plain.push_str(&lines[i].0);
        buf_styles.extend(lines[i].1.iter().cloned());
        if lines[i].2 {
            buf_plain.push('\n');
            buf_styles.push(CharStyle::default());
        }
        i += 1;
    }
    if !buf_plain.is_empty() {
        blocks.push(EditBlock::Text { plain: buf_plain, styles: buf_styles });
    }
    blocks
}

/// 块序列编码回 Markdown 文档；文本段保留 B/I/标题/链接等样式。
pub fn encode_blocks(blocks: &[EditBlock]) -> String {
    let mut out = String::new();
    for (i, b) in blocks.iter().enumerate() {
        match b {
            EditBlock::Text { plain, styles } => {
                if !plain.is_empty() {
                    out.push_str(&encode(&RichText {
                        plain: plain.clone(),
                        styles: styles.clone(),
                    }));
                }
            }
            EditBlock::Table(t) => {
                if i > 0 && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(&encode_table(t));
            }
        }
    }
    out
}

/// 块序列重建为 RichText，供 note.edit_rich 同步。
pub fn blocks_to_rich(blocks: &[EditBlock]) -> RichText {
    parse(&encode_blocks(blocks))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_encode_table_roundtrip() {
        let src = "| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n";
        let t = parse_table_source(src).expect("合法表格");
        assert_eq!(t.rows.len(), 3);
        assert_eq!(t.rows[0], vec!["甲", "乙"]);
        assert_eq!(encode_table(&t), src);
    }

    #[test]
    fn split_blocks_isolates_table_from_surrounding_text() {
        let md = "1. 第一条待办；\n| A | B |\n| --- | --- |\n| x | y |\n测试\n";
        let blocks = split_blocks(&parse(md));
        assert_eq!(blocks.len(), 3);
        assert_eq!(encode_blocks(&blocks), md.trim_end());
    }

    #[test]
    fn multiline_text_around_table_keeps_line_breaks() {
        let md = "1. 第一行\n2. 第二行\n| A | B |\n| --- | --- |\n| x | y |\n后一行\n后二行";
        let blocks = split_blocks(&parse(md));
        assert_eq!(blocks.len(), 3);
        assert_eq!(encode_blocks(&blocks), md);
    }

    #[test]
    fn cell_with_pipe_is_escaped() {
        let t = TableBlock {
            rows: vec![vec!["a|b".to_owned(), "c".to_owned()]],
        };
        let src = encode_table(&t);
        assert!(src.contains("a\\|b"));
        assert_eq!(parse_table_source(&src), Some(t));
    }
}
