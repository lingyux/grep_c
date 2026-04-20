use rmcp::schemars;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// grep_c 工具的输入参数
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GrepRequest {
    /// 搜索的关键字或正则表达式
    pub pattern: String,

    /// 是否将 pattern 解释为正则表达式（默认 false，即普通字符串搜索）
    #[serde(default)]
    pub is_regex: bool,

    /// 大小写不敏感（默认 false）
    #[serde(default)]
    pub case_insensitive: bool,

    /// 搜索的目录或文件路径，留空则使用服务器启动时指定的 --root
    pub path: Option<String>,

    /// 最多返回的命中条数（默认 200）
    pub max_results: Option<usize>,
}

/// 单条命中结果
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct GrepHit {
    /// 相对于根目录的文件路径
    pub file: String,
    /// 1-based 命中行号
    pub line: usize,
    /// 1-based 命中起始列号
    pub column: usize,
    /// 命中行的原始文本
    pub raw_line: String,
    /// 拼接后的完整 C 语句（多行时以 \n 连接）
    pub stitched: String,
    /// stitched 覆盖的起止行号 [start, end]（1-based，含）
    pub span: [usize; 2],
}

/// grep_c 工具的返回结果
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct GrepResponse {
    pub hits: Vec<GrepHit>,
    /// 实际搜索的文件数
    pub files_searched: usize,
    /// 是否因达到 max_results 而截断
    pub truncated: bool,
}

/// get_precompile_conditions 工具的输入参数
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PrecompileRequest {
    /// Interface 名称（函数名 / 宏名），按单词边界 \b 严格字面量匹配
    pub interface: String,

    /// 源文件路径（绝对路径，或相对于服务器 --root 的路径）
    pub file: String,

    /// 最多返回命中数（默认 200）
    pub max_results: Option<usize>,
}

/// 单条预编译条件命中
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct PrecompileHit {
    /// 1-based 命中行号
    pub line: usize,
    /// 1-based 命中起始列号
    pub column: usize,
    /// 命中行的原始文本
    pub raw_line: String,
    /// 从外到内的预编译条件栈（每项已规范化为 C 布尔表达式）
    pub conditions: Vec<String>,
    /// 合并后的单一布尔表达式：`(c1) && (c2) && ...`；空栈时为 "1"
    pub combined: String,
}

/// get_precompile_conditions 工具的返回结果
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct PrecompileResponse {
    /// 相对 root 的文件路径
    pub file: String,
    /// 被查询的 Interface 名称
    pub interface: String,
    pub hits: Vec<PrecompileHit>,
    /// 是否因达到 max_results 而截断
    pub truncated: bool,
}
