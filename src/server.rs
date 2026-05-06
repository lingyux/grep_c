use std::path::PathBuf;
use std::sync::Arc;

use rmcp::{handler::server::wrapper::Parameters, tool, tool_router};

use crate::grep::run_grep;
use crate::model::{GrepRequest, PrecompileRequest};
use crate::precompile::run_precompile;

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

    #[tool(
        description = "获取指定 Interface 在给定源文件中每次出现所处的 #ifdef/#if 预编译条件栈"
    )]
    fn get_precompile_conditions(
        &self,
        Parameters(req): Parameters<PrecompileRequest>,
    ) -> Result<String, String> {
        // 解析文件路径：支持绝对路径与相对 root 的路径
        let file_path = {
            let p = PathBuf::from(&req.file);
            if p.is_absolute() {
                p
            } else {
                self.root.as_ref().join(&req.file)
            }
        };
        if !file_path.is_file() {
            return Err(format!(
                "文件不存在或不是普通文件: {}",
                file_path.display()
            ));
        }

        let max_results = req.max_results.unwrap_or(200);

        let resp = run_precompile(
            &req.interface,
            &file_path,
            self.root.as_ref(),
            max_results,
        )
        .map_err(|e| e.to_string())?;

        serde_json::to_string_pretty(&resp).map_err(|e| e.to_string())
    }
}
