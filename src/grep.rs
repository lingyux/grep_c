use std::path::{Path, PathBuf};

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
        let content = match std::fs::read_to_string(file_path) {
            Ok(c) => c,
            Err(_) => continue, // 跳过无法读取的文件（二进制等）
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
