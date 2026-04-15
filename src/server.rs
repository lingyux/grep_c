use std::path::PathBuf;
use std::sync::Arc;

use rmcp::{handler::server::wrapper::Parameters, tool, tool_router};

use crate::grep::run_grep;
use crate::model::GrepRequest;

#[derive(Clone)]
pub struct GrepServer {
    /// 服务器启动时指定的默认根目录
    pub root: Arc<PathBuf>,
}

#[tool_router(server_handler)]
impl GrepServer {
    #[tool(description = "在本地 C/C++ 源文件中搜索指定内容，返回匹配位置及其完整的 C 语句")]
    fn grep_c(
        &self,
        Parameters(req): Parameters<GrepRequest>,
    ) -> Result<String, String> {
        // 确定搜索路径
        let search_path = match &req.path {
            Some(p) => {
                let pb = PathBuf::from(p);
                if !pb.exists() {
                    return Err(format!("路径不存在: {p}"));
                }
                pb
            }
            None => self.root.as_ref().clone(),
        };

        let max_results = req.max_results.unwrap_or(200);

        let resp = run_grep(
            &req.pattern,
            req.is_regex,
            req.case_insensitive,
            &search_path,
            &self.root,
            max_results,
        )
        .map_err(|e| e.to_string())?;

        serde_json::to_string_pretty(&resp).map_err(|e| e.to_string())
    }
}
