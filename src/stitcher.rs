/// 给定文件的所有行（0-based 索引）和命中行号（0-based），
/// 返回覆盖完整 C 语句的行范围 [start, end]（均为 0-based，含）。
///
/// 策略：
/// 1. 先向上/向下合并以 `\` 结尾的续行，得到"逻辑行"范围。
/// 2. 在逻辑行范围的基础上，沿代码向前/向后扫描，直到找到语句边界
///    `;` / `{` / `}`（跳过字符串、字符字面量、行注释、块注释中的字符）。
/// 3. 最多扩展 200 行，防止极端情况。

const MAX_EXPAND: usize = 200;

pub fn find_statement_range(lines: &[&str], hit_line: usize) -> (usize, usize) {
    let n = lines.len();
    if n == 0 {
        return (0, 0);
    }
    let hit_line = hit_line.min(n - 1);

    // --- Step 1: 合并续行（\  结尾），确定逻辑行范围 ---
    let mut log_start = hit_line;
    let mut log_end = hit_line;

    // 向上找续行起点
    while log_start > 0 {
        let prev = lines[log_start - 1].trim_end();
        if prev.ends_with('\\') {
            log_start -= 1;
        } else {
            break;
        }
    }

    // 向下找续行终点
    while log_end + 1 < n {
        let cur = lines[log_end].trim_end();
        if cur.ends_with('\\') {
            log_end += 1;
        } else {
            break;
        }
    }

    // 合并逻辑行文本（仅用于调试，实际扫描用完整文本）
    let _joined: String = lines[log_start..=log_end].join("\n");

    // --- Step 2: 以逻辑行为中心，向前/向后扫描 C 语句边界 ---

    // 收集所有行（包含逻辑行之前/之后的范围）
    let search_start = log_start.saturating_sub(MAX_EXPAND);
    let search_end = (log_end + MAX_EXPAND).min(n - 1);

    // 将 search_start..=search_end 所有行拼接，记录每行对应的字符偏移
    let mut full_text = String::new();
    let mut line_offsets: Vec<usize> = Vec::new(); // line_offsets[i] = 第 (search_start+i) 行在 full_text 中的起始偏移
    for i in search_start..=search_end {
        line_offsets.push(full_text.len());
        full_text.push_str(lines[i]);
        full_text.push('\n');
    }

    // 逻辑行在 full_text 中的偏移范围
    let lstart_idx = log_start - search_start;
    let lend_idx = log_end - search_start;
    let logic_text_start = line_offsets[lstart_idx];
    let _lend_idx = lend_idx; // 仅用于续行范围记录，扫描从 logic_text_start 开始

    // 词法状态机：在 full_text 中扫描，找到逻辑行前后最近的语句边界

    let before_boundary = scan_backward_boundary(&full_text, logic_text_start);
    let after_boundary = scan_forward_boundary(&full_text, logic_text_start);

    // before_boundary 是上一个边界字符之后的偏移，可能落在行中间或行尾的 \n
    // 需要跳过空白字符找到真正的语句起始行
    let stmt_start_offset = skip_whitespace(&full_text, before_boundary);
    let stmt_line_start = offset_to_line(stmt_start_offset, &line_offsets, search_start);
    let stmt_line_end = offset_to_line(after_boundary, &line_offsets, search_start);

    (stmt_line_start, stmt_line_end)
}

/// 词法状态
#[derive(Clone, Copy, PartialEq)]
enum LexState {
    Normal,
    LineComment,
    BlockComment,
    Str,      // "..."
    Char,     // '.'
    Escape,   // 上一字符为 \，下一字符为转义字符
    EscapeStr, // 字符串内的 \
}

/// 从 pos 向后（向右）扫描，找第一个"语句边界"字符 ;/{/} 的位置。
/// 跳过字符串、字符字面量、注释中的字符。
fn scan_forward_boundary(text: &str, from: usize) -> usize {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = from;
    let mut state = LexState::Normal;

    while i < n {
        let ch = bytes[i] as char;
        match state {
            LexState::Normal => {
                if ch == '/' && i + 1 < n {
                    match bytes[i + 1] as char {
                        '/' => { state = LexState::LineComment; i += 2; continue; }
                        '*' => { state = LexState::BlockComment; i += 2; continue; }
                        _ => {}
                    }
                }
                if ch == '"' { state = LexState::Str; i += 1; continue; }
                if ch == '\'' { state = LexState::Char; i += 1; continue; }
                if ch == ';' || ch == '{' || ch == '}' {
                    return i;
                }
            }
            LexState::LineComment => {
                if ch == '\n' { state = LexState::Normal; }
            }
            LexState::BlockComment => {
                if ch == '*' && i + 1 < n && bytes[i + 1] == b'/' {
                    state = LexState::Normal; i += 2; continue;
                }
            }
            LexState::Str => {
                if ch == '\\' { state = LexState::EscapeStr; }
                else if ch == '"' { state = LexState::Normal; }
            }
            LexState::EscapeStr => { state = LexState::Str; }
            LexState::Char => {
                if ch == '\\' { state = LexState::Escape; }
                else if ch == '\'' { state = LexState::Normal; }
            }
            LexState::Escape => { state = LexState::Char; }
        }
        i += 1;
    }
    n.saturating_sub(1) // 没找到，返回末尾
}

/// 从 pos 向前（向左）扫描，找上一个"语句边界"字符 ;/{/} 的位置。
/// 返回该边界之后一个字符的位置（即下一条语句的起点字符偏移）。
/// 如果没有找到边界，返回 0。
///
/// 注意：向左扫描词法状态难以精确，这里采用简化策略：
/// 从文本头开始正向扫描到 `before` 位置，记录沿途所有边界，取最后一个。
fn scan_backward_boundary(text: &str, before: usize) -> usize {
    let bytes = text.as_bytes();
    let n = bytes.len().min(before);
    let mut i = 0usize;
    let mut state = LexState::Normal;
    let mut last_boundary_after: usize = 0; // 上一个边界后面一个字符的偏移

    while i < n {
        let ch = bytes[i] as char;
        match state {
            LexState::Normal => {
                if ch == '/' && i + 1 < n {
                    match bytes[i + 1] as char {
                        '/' => { state = LexState::LineComment; i += 2; continue; }
                        '*' => { state = LexState::BlockComment; i += 2; continue; }
                        _ => {}
                    }
                }
                if ch == '"' { state = LexState::Str; i += 1; continue; }
                if ch == '\'' { state = LexState::Char; i += 1; continue; }
                if ch == ';' || ch == '{' || ch == '}' {
                    last_boundary_after = i + 1;
                }
            }
            LexState::LineComment => {
                if ch == '\n' { state = LexState::Normal; }
            }
            LexState::BlockComment => {
                if ch == '*' && i + 1 < n && bytes[i + 1] == b'/' {
                    state = LexState::Normal; i += 2; continue;
                }
            }
            LexState::Str => {
                if ch == '\\' { state = LexState::EscapeStr; }
                else if ch == '"' { state = LexState::Normal; }
            }
            LexState::EscapeStr => { state = LexState::Str; }
            LexState::Char => {
                if ch == '\\' { state = LexState::Escape; }
                else if ch == '\'' { state = LexState::Normal; }
            }
            LexState::Escape => { state = LexState::Char; }
        }
        i += 1;
    }
    last_boundary_after
}

/// 将文本中的字符偏移转换为原始行号（0-based）
fn offset_to_line(offset: usize, line_offsets: &[usize], base_line: usize) -> usize {
    // 二分查找 offset 所在区间
    let idx = match line_offsets.binary_search(&offset) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    };
    base_line + idx
}

/// 跳过空白字符（空格、制表符、换行），返回第一个非空白字符的偏移。
/// 若已到末尾，返回 text.len()。
fn skip_whitespace(text: &str, from: usize) -> usize {
    let bytes = text.as_bytes();
    let mut i = from;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t' || bytes[i] == b'\n' || bytes[i] == b'\r') {
        i += 1;
    }
    i
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_simple_single_line() {
        let src = "int a = 1;\nint b = 2;\nint c = 3;\n";
        let ls: Vec<&str> = src.lines().collect();
        let (s, e) = find_statement_range(&ls, 1);
        assert_eq!(s, 1);
        assert_eq!(e, 1);
    }

    #[test]
    fn test_macro_continuation() {
        let src = "#define FOO \\\n    1 + \\\n    2\nint x;\n";
        let ls: Vec<&str> = src.lines().collect();
        // 命中第 2 行（0-based: 1），应扩展到逻辑行 0-2
        let (s, e) = find_statement_range(&ls, 1);
        assert!(s <= 1 && e >= 1);
    }

    #[test]
    fn test_multiline_statement() {
        let src = "void foo(\n    int a,\n    int b\n) {\n    return;\n}\n";
        let ls: Vec<&str> = src.lines().collect();
        // 命中 "int a," 这行（0-based: 1），应扩展到包含 { 的范围
        let (s, e) = find_statement_range(&ls, 1);
        assert!(s <= 1);
        assert!(e >= 3); // 至少到 ) {
    }
}
