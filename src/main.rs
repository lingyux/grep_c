mod grep;
mod model;
mod precompile;
mod server;
mod stitcher;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use rmcp::{ServiceExt, transport::stdio};
use server::GrepServer;
use tracing_subscriber::{self, EnvFilter};

/// grep_mcp — 用于搜索本地 C/C++ 源文件的 MCP 服务器
///
/// 用法: grep_mcp [--root <目录>]
///   --root  指定默认搜索根目录（默认为当前工作目录）
#[tokio::main]
async fn main() -> Result<()> {
    // 日志输出到 stderr，避免干扰 stdio MCP 通信
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::from_default_env().add_directive(tracing::Level::INFO.into()),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();

    // 解析命令行参数
    let args: Vec<String> = std::env::args().collect();
    let root = parse_root_arg(&args);

    tracing::info!("grep_mcp 启动，根目录: {}", root.display());

    let service = GrepServer {
        root: Arc::new(root),
    }
    .serve(stdio())
    .await
    .inspect_err(|e| tracing::error!("服务错误: {e:?}"))?;

    service.waiting().await?;
    Ok(())
}

fn parse_root_arg(args: &[String]) -> PathBuf {
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--root" {
            if let Some(val) = iter.next() {
                let p = PathBuf::from(val);
                if p.is_dir() {
                    return p;
                } else {
                    eprintln!("警告: --root 指定的路径不是目录或不存在: {val}，使用当前目录");
                }
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}
