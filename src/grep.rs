use std::path::{Path, PathBuf};

use encoding_rs::{Encoding, GB18030, SHIFT_JIS, EUC_JP};
use regex::{Regex, RegexBuilder};
use walkdir::WalkDir;

use crate::model::{GrepHit, GrepResponse};
use crate::stitcher::find_statement_range;

static C_EXTENSIONS: &[&str] = &["c", "h", "cc", "cpp", "hpp", "cxx"];

fn is_c_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| C_EXTENSIONS.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false)
}

/// 收集指定路径下所有 C 文件（目录则递归，文件则直接）
fn collect_files(path: &Path) -> Vec<PathBuf> {
    if path.is_file() {
        if is_c_file(path) {
            return vec![path.to_path_buf()];
        }
        return vec![];
    }
    WalkDir::new(path)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter(|e| is_c_file(e.path()))
        .map(|e| e.path().to_path_buf())
        .collect()
}

/// 执行搜索，返回 GrepResponse
pub fn run_grep(
    pattern: &str,
    is_regex: bool,
    case_insensitive: bool,
    search_path: &Path,
    root: &Path,
    max_results: usize,
) -> anyhow::Result<GrepResponse> {
    // 构建匹配器
    let re: Regex = if is_regex {
        RegexBuilder::new(pattern)
            .case_insensitive(case_insensitive)
            .build()
            .map_err(|e| anyhow::anyhow!("Invalid regex: {e}"))?
    } else {
        // 将普通字符串转义为 regex 字面量
        let escaped = regex::escape(pattern);
        RegexBuilder::new(&escaped)
            .case_insensitive(case_insensitive)
            .build()?
    };

    let files = collect_files(search_path);
    let files_searched = files.len();
    let mut hits: Vec<GrepHit> = Vec::new();
    let mut truncated = false;

    'outer: for file_path in &files {
        let raw_bytes = match std::fs::read(file_path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let content = match decode_to_utf8(&raw_bytes) {
            Some(s) => s,
            None => continue, // 无法解码则跳过
        };

        let raw_lines: Vec<&str> = content.lines().collect();

        for (line_idx, &raw_line) in raw_lines.iter().enumerate() {
            // 找到第一个匹配位置（用于 column）
            let mat = match re.find(raw_line) {
                Some(m) => m,
                None => continue,
            };

            // 拼接完整语句
            let (stmt_start, stmt_end) = find_statement_range(&raw_lines, line_idx);
            let stitched_lines = &raw_lines[stmt_start..=stmt_end];
            let stitched = stitched_lines.join("\n");

            // 相对路径
            let rel_path = file_path
                .strip_prefix(root)
                .unwrap_or(file_path)
                .to_string_lossy()
                .replace('\\', "/");

            hits.push(GrepHit {
                file: rel_path,
                line: line_idx + 1,
                column: mat.start() + 1,
                raw_line: raw_line.to_string(),
                stitched,
                span: [stmt_start + 1, stmt_end + 1],
            });

            if hits.len() >= max_results {
                truncated = true;
                break 'outer;
            }
        }
    }

    Ok(GrepResponse {
        hits,
        files_searched,
        truncated,
    })
}

/// 将文件原始字节解码为 UTF-8 字符串。
///
/// 检测顺序：
/// 1. UTF-8 BOM（EF BB BF）→ 直接按 UTF-8 解码
/// 2. 严格 UTF-8 校验通过 → 直接使用
/// 3. GB18030（兼容 GBK / GB2312，中文 Windows 默认编码）
/// 4. Shift_JIS（日文 Windows 默认编码）
/// 5. EUC-JP（日文 Unix 常用编码）
/// 6. 兜底：UTF-8 lossy（至少保留 ASCII 内容）
///
/// GB18030 / Shift_JIS / EUC_JP 均能无损解码几乎所有字节序列，
/// 因此用"替换字符数量"作为评分，取分数最低（最少乱码）的结果。
pub fn decode_to_utf8(bytes: &[u8]) -> Option<String> {
    // 1. UTF-8 BOM
    if bytes.starts_with(b"\xef\xbb\xbf") {
        // BOM 后内容若合法 UTF-8，直接解码
        if let Ok(s) = std::str::from_utf8(&bytes[3..]) {
            return Some(s.to_owned());
        }
    }

    // 2. 严格 UTF-8
    if let Ok(s) = std::str::from_utf8(bytes) {
        return Some(s.to_owned());
    }

    // 3-5. 多字节编码：选替换字符最少的
    let candidates: &[&'static Encoding] = &[GB18030, SHIFT_JIS, EUC_JP];
    let mut best: Option<(usize, String)> = None; // (replacement_count, decoded)

    for &enc in candidates {
        let (cow, _enc_used, had_errors) = enc.decode(bytes);
        if !had_errors {
            // 零替换字符，直接采用
            return Some(cow.into_owned());
        }
        // 统计替换字符数量作为评分
        let count = cow.chars().filter(|&c| c == '\u{fffd}').count();
        match &best {
            None => best = Some((count, cow.into_owned())),
            Some((best_count, _)) if count < *best_count => {
                best = Some((count, cow.into_owned()));
            }
            _ => {}
        }
    }

    if let Some((_, s)) = best {
        return Some(s);
    }

    // 6. 兜底
    Some(String::from_utf8_lossy(bytes).into_owned())
}
