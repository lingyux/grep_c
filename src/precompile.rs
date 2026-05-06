use std::path::Path;

use regex::Regex;

use crate::grep::decode_to_utf8;
use crate::model::{PrecompileHit, PrecompileResponse};

/// #if / #elif / #else 嵌套的一层状态
struct CondFrame {
    /// 已见过的分支条件（按 #if/#elif 出现顺序），#else 时追加空串哨兵占位
    seen: Vec<String>,
    /// 当前激活分支的条件表达式
    current: String,
}

/// 执行预编译条件检索
pub fn run_precompile(
    interface: &str,
    file: &Path,
    root: &Path,
    max_results: usize,
) -> anyhow::Result<PrecompileResponse> {
    let rel_path = file
        .strip_prefix(root)
        .unwrap_or(file)
        .to_string_lossy()
        .replace('\\', "/");

    let raw_bytes = std::fs::read(file)
        .map_err(|e| anyhow::anyhow!("读取文件失败 {}: {e}", file.display()))?;
    let content = decode_to_utf8(&raw_bytes)
        .ok_or_else(|| anyhow::anyhow!("无法解码文件: {}", file.display()))?;

    let name_re = Regex::new(&format!(r"\b{}\b", regex::escape(interface)))
        .map_err(|e| anyhow::anyhow!("构建正则失败: {e}"))?;

    let directive_re =
        Regex::new(r"^\s*#\s*(ifdef|ifndef|if|elif|else|endif)\b(.*)$").unwrap();

    let lines: Vec<&str> = content.lines().collect();

    let mut stack: Vec<CondFrame> = Vec::new();
    let mut in_block_comment = false;
    let mut hits: Vec<PrecompileHit> = Vec::new();
    let mut truncated = false;

    let mut i = 0usize;
    while i < lines.len() {
        let line_idx = i;
        let raw_line = lines[line_idx];

        // --- 块注释状态快照：用于决定本行是否可解析指令 / 搜索 Interface ---
        let line_begins_in_block_comment = in_block_comment;

        // 先扫描本行更新 in_block_comment 状态（用于下一行）
        //   若本行起始就是块注释，先尝试找 */ 关闭；否则从 Normal 态扫描
        let (normal_spans, ends_in_block_comment) =
            scan_line_normal_spans(raw_line, line_begins_in_block_comment);
        in_block_comment = ends_in_block_comment;

        // --- 如果本行从块注释内部开始，跳过指令解析和搜索 ---
        if line_begins_in_block_comment {
            i += 1;
            continue;
        }

        // --- 尝试识别预编译指令（含续行合并） ---
        if let Some(caps) = directive_re.captures(raw_line) {
            let keyword = caps.get(1).unwrap().as_str();
            let mut rest = caps.get(2).map(|m| m.as_str()).unwrap_or("").to_string();

            // 续行合并
            let mut j = line_idx;
            while rest.trim_end().ends_with('\\') && j + 1 < lines.len() {
                let trimmed = rest.trim_end().trim_end_matches('\\').to_string();
                rest = format!("{} {}", trimmed, lines[j + 1].trim_start());
                j += 1;
            }
            let expr = strip_trailing_comment(&rest).trim().to_string();

            match keyword {
                "ifdef" => {
                    let c = format!("defined({})", expr);
                    stack.push(CondFrame {
                        seen: vec![c.clone()],
                        current: c,
                    });
                }
                "ifndef" => {
                    let c = format!("!defined({})", expr);
                    stack.push(CondFrame {
                        seen: vec![c.clone()],
                        current: c,
                    });
                }
                "if" => {
                    stack.push(CondFrame {
                        seen: vec![expr.clone()],
                        current: expr,
                    });
                }
                "elif" => {
                    if let Some(top) = stack.last_mut() {
                        let negated: Vec<String> = top
                            .seen
                            .iter()
                            .filter(|s| !s.is_empty())
                            .map(|s| format!("!({})", s))
                            .collect();
                        let combined = if negated.is_empty() {
                            format!("({})", expr)
                        } else {
                            format!("{} && ({})", negated.join(" && "), expr)
                        };
                        top.seen.push(expr);
                        top.current = combined;
                    }
                }
                "else" => {
                    if let Some(top) = stack.last_mut() {
                        let negated: Vec<String> = top
                            .seen
                            .iter()
                            .filter(|s| !s.is_empty())
                            .map(|s| format!("!({})", s))
                            .collect();
                        top.current = if negated.is_empty() {
                            "1".to_string()
                        } else {
                            negated.join(" && ")
                        };
                        top.seen.push(String::new()); // 哨兵：占位，避免 #else 后再出现 #elif 影响
                    }
                }
                "endif" => {
                    stack.pop();
                }
                _ => {}
            }

            // 指令行本身也可能包含 Interface 名（例如 `#if SOC_USE_X`），
            // 但指令行不应作为"调用"记录——跳过搜索。
            i = j + 1;
            continue;
        }

        // --- 在本行搜索 Interface，且匹配位置必须落在 Normal 区间内 ---
        for m in name_re.find_iter(raw_line) {
            if !in_any_span(m.start(), &normal_spans) {
                continue;
            }
            let conditions: Vec<String> =
                stack.iter().map(|f| f.current.clone()).collect();
            let combined = if conditions.is_empty() {
                "1".to_string()
            } else {
                conditions
                    .iter()
                    .map(|c| format!("({})", c))
                    .collect::<Vec<_>>()
                    .join(" && ")
            };
            hits.push(PrecompileHit {
                line: line_idx + 1,
                column: m.start() + 1,
                raw_line: raw_line.to_string(),
                conditions,
                combined,
            });
            if hits.len() >= max_results {
                truncated = true;
                break;
            }
        }

        if truncated {
            break;
        }
        i += 1;
    }

    Ok(PrecompileResponse {
        file: rel_path,
        interface: interface.to_string(),
        hits,
        truncated,
    })
}

/// 剥离 `#if …` 表达式尾部的 `//` 行注释和 `/* … */` 整段注释。
fn strip_trailing_comment(s: &str) -> String {
    // 先剥离 // 之后的内容（注意不能出现在字符串里——预处理器表达式里出现字符串的情况极罕见，忽略）
    let no_line_cmt = match s.find("//") {
        Some(p) => &s[..p],
        None => s,
    };
    // 剥离 /* ... */（只处理简单的单行块注释）
    let mut out = String::new();
    let bytes = no_line_cmt.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            // 寻找匹配的 */
            if let Some(rel) = no_line_cmt[i + 2..].find("*/") {
                i = i + 2 + rel + 2;
                continue;
            } else {
                break; // 未闭合，丢弃剩余
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

/// 判断位置 pos 是否落在任意一个 [start, end) 区间内。
fn in_any_span(pos: usize, spans: &[(usize, usize)]) -> bool {
    spans.iter().any(|&(s, e)| pos >= s && pos < e)
}

/// 扫描一行的词法状态，返回处于"代码"状态的字节区间列表
/// （相对行首，[start, end)），以及这行结束时是否仍处于块注释内。
///
/// 会跳过：`//` 行注释、`/* */` 块注释（含跨行的后半段）、字符串字面量 `"..."`、
/// 字符字面量 `'.'`。
fn scan_line_normal_spans(
    line: &str,
    starts_in_block_comment: bool,
) -> (Vec<(usize, usize)>, bool) {
    let bytes = line.as_bytes();
    let n = bytes.len();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    let mut span_start: Option<usize> = None;
    let mut in_block = starts_in_block_comment;

    // 内部状态（非 block comment 时的细粒度状态）
    #[derive(Clone, Copy, PartialEq)]
    enum S {
        Code,
        LineComment,
        Str,
        StrEsc,
        Ch,
        ChEsc,
    }
    let mut st = S::Code;

    let open_span = |span_start: &mut Option<usize>, i: usize| {
        if span_start.is_none() {
            *span_start = Some(i);
        }
    };
    let close_span = |span_start: &mut Option<usize>,
                      spans: &mut Vec<(usize, usize)>,
                      i: usize| {
        if let Some(s) = span_start.take()
            && s < i
        {
            spans.push((s, i));
        }
    };

    while i < n {
        if in_block {
            // 寻找 */
            if i + 1 < n && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                in_block = false;
                i += 2;
                st = S::Code;
                // 块注释结束后下一个字符开启新 span
                open_span(&mut span_start, i);
                continue;
            }
            i += 1;
            continue;
        }

        let ch = bytes[i];
        match st {
            S::Code => {
                if ch == b'/' && i + 1 < n {
                    if bytes[i + 1] == b'/' {
                        close_span(&mut span_start, &mut spans, i);
                        st = S::LineComment;
                        i += 2;
                        continue;
                    } else if bytes[i + 1] == b'*' {
                        close_span(&mut span_start, &mut spans, i);
                        in_block = true;
                        i += 2;
                        continue;
                    }
                }
                if ch == b'"' {
                    // 字符串本身（含引号）算非 Normal，关闭前一个 span
                    close_span(&mut span_start, &mut spans, i);
                    st = S::Str;
                    i += 1;
                    continue;
                }
                if ch == b'\'' {
                    close_span(&mut span_start, &mut spans, i);
                    st = S::Ch;
                    i += 1;
                    continue;
                }
                open_span(&mut span_start, i);
                i += 1;
            }
            S::LineComment => {
                // 一旦进入行注释，直到行尾都非 Normal
                i += 1;
            }
            S::Str => {
                if ch == b'\\' {
                    st = S::StrEsc;
                } else if ch == b'"' {
                    st = S::Code;
                    i += 1;
                    open_span(&mut span_start, i);
                    continue;
                }
                i += 1;
            }
            S::StrEsc => {
                st = S::Str;
                i += 1;
            }
            S::Ch => {
                if ch == b'\\' {
                    st = S::ChEsc;
                } else if ch == b'\'' {
                    st = S::Code;
                    i += 1;
                    open_span(&mut span_start, i);
                    continue;
                }
                i += 1;
            }
            S::ChEsc => {
                st = S::Ch;
                i += 1;
            }
        }
    }

    // 行尾收尾
    if !in_block && st == S::Code {
        close_span(&mut span_start, &mut spans, n);
    } else {
        span_start = None;
    }
    let _ = span_start;

    (spans, in_block)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;

    fn write_tmp(name: &str, content: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("grep_mcp_test_{}", name));
        let mut f = fs::File::create(&p).unwrap();
        f.write_all(content.as_bytes()).unwrap();
        p
    }

    fn run(name: &str, content: &str, interface: &str) -> PrecompileResponse {
        let p = write_tmp(name, content);
        let root = p.parent().unwrap().to_path_buf();
        run_precompile(interface, &p, &root, 200).unwrap()
    }

    #[test]
    fn test_no_conditions() {
        let src = "int main(){ Call(); return 0; }\n";
        let r = run("no_cond.c", src, "Call");
        assert_eq!(r.hits.len(), 1);
        assert!(r.hits[0].conditions.is_empty());
        assert_eq!(r.hits[0].combined, "1");
    }

    #[test]
    fn test_simple_ifdef() {
        let src = "#ifdef FOO\n  Call();\n#endif\n";
        let r = run("ifdef.c", src, "Call");
        assert_eq!(r.hits.len(), 1);
        assert_eq!(r.hits[0].conditions, vec!["defined(FOO)"]);
        assert_eq!(r.hits[0].combined, "(defined(FOO))");
    }

    #[test]
    fn test_nested_ifdef() {
        let src = "#ifdef A\n  #ifndef B\n    Call();\n  #endif\n#endif\n";
        let r = run("nested.c", src, "Call");
        assert_eq!(r.hits.len(), 1);
        assert_eq!(
            r.hits[0].conditions,
            vec!["defined(A)".to_string(), "!defined(B)".to_string()]
        );
        assert_eq!(r.hits[0].combined, "(defined(A)) && (!defined(B))");
    }

    #[test]
    fn test_else_branch() {
        let src = "#ifdef X\n  Call();\n#else\n  Call();\n#endif\n";
        let r = run("else.c", src, "Call");
        assert_eq!(r.hits.len(), 2);
        assert_eq!(r.hits[0].conditions, vec!["defined(X)"]);
        assert_eq!(r.hits[1].conditions, vec!["!(defined(X))"]);
    }

    #[test]
    fn test_elif_chain() {
        let src = "#if A\n  Call();\n#elif B\n  Call();\n#elif C\n  Call();\n#endif\n";
        let r = run("elif.c", src, "Call");
        assert_eq!(r.hits.len(), 3);
        assert_eq!(r.hits[0].combined, "(A)");
        assert_eq!(r.hits[1].combined, "(!(A) && (B))");
        assert_eq!(r.hits[2].combined, "(!(A) && !(B) && (C))");
    }

    #[test]
    fn test_in_comment_ignored() {
        let src = "int x = 0;\n// Call()\n/* Call() */\nint y = 0;\n";
        let r = run("cmt.c", src, "Call");
        assert_eq!(r.hits.len(), 0);
    }

    #[test]
    fn test_in_block_comment_multiline_ignored() {
        let src = "/*\n  Call();\n*/\nCall();\n";
        let r = run("blkcmt.c", src, "Call");
        assert_eq!(r.hits.len(), 1);
        assert_eq!(r.hits[0].line, 4);
    }

    #[test]
    fn test_in_string_ignored() {
        let src = "printf(\"Call\");\nCall();\n";
        let r = run("str.c", src, "Call");
        assert_eq!(r.hits.len(), 1);
        assert_eq!(r.hits[0].line, 2);
    }

    #[test]
    fn test_line_continuation() {
        let src = "#if defined(A) && \\\n    defined(B)\n  Call();\n#endif\n";
        let r = run("cont.c", src, "Call");
        assert_eq!(r.hits.len(), 1);
        assert!(r.hits[0].conditions[0].contains("defined(A)"));
        assert!(r.hits[0].conditions[0].contains("defined(B)"));
    }

    #[test]
    fn test_word_boundary() {
        let src = "Call();\nCallMore();\nMyCall();\n";
        let r = run("wb.c", src, "Call");
        assert_eq!(r.hits.len(), 1);
        assert_eq!(r.hits[0].line, 1);
    }

    #[test]
    fn test_directive_line_itself_not_hit() {
        // Interface 名出现在 #if 表达式里不应被记录为命中
        let src = "#if defined(Call)\n  Call();\n#endif\n";
        let r = run("dir.c", src, "Call");
        assert_eq!(r.hits.len(), 1);
        assert_eq!(r.hits[0].line, 2);
    }
}
