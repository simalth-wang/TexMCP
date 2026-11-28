//! TexMCP —— 本地 stdio MCP 服务器（骨架版）。
//!
//! 职责边界：
//! - `protocol/`  报文类型、JSON-RPC 校验、错误码、版本协商、image content block
//! - `transport/` stdio 分帧与读写
//! - `server/`    状态机与路由
//! - `handlers/`  各 MCP 方法的处理逻辑
//! - `config/`    用户 TOML + 环境变量 → 已校验配置
//! - `provider/`  OpenAI 兼容生图后端抽象（实现待接）
//! - `pipeline/`  通道类型、派生参数、打包模式（算子待接）
//! - `project/`   材质项目工作台（清单、候选血缘、定稿）
//! - `imaging/`   本地图像分析与缩略图（视觉能力）
//! - `docs/`      随附领域文档语料
//! - `registry/`  工具注册表（业务与协议的接缝）
//! - `tools/`     各工具契约（部分真实可用）
//!
//! stdout 只允许协议报文；所有诊断信息走 stderr。

mod config;
mod docs;
mod handlers;
mod imaging;
#[allow(dead_code)] // 骨架期先定契约，算子在后续接入
mod pipeline;
mod project;
mod protocol;
#[allow(dead_code)] // 后端接口已就绪，HTTP 调用在后续接入
mod provider;
mod registry;
mod render;
mod runtime;
mod server;
mod tools;
mod transport;

use config::ResolvedConfig;
use server::McpServer;
use std::io::{self, BufReader};
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let mut explicit_config: Option<PathBuf> = None;
    let mut print_config = false;

    // stdio 模式下 stdout 只能出协议报文，因此所有一次性 CLI 模式都提前退出。
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--version" | "-V" => {
                eprintln!("TexMCP {} (stdio)", protocol::SERVER_VERSION);
                return ExitCode::SUCCESS;
            }
            "--help" | "-h" => {
                print_help();
                return ExitCode::SUCCESS;
            }
            "--print-config" => print_config = true,
            "--config" | "-c" => match iter.next() {
                Some(path) => explicit_config = Some(PathBuf::from(path)),
                None => {
                    eprintln!("[texmcp] `--config` requires a path");
                    return ExitCode::from(2);
                }
            },
            "stdio" => {}
            other => {
                eprintln!(
                    "[texmcp] unsupported argument `{other}`; only `stdio` / `--config <path>` / `--print-config` are accepted"
                );
                return ExitCode::from(2);
            }
        }
    }

    let config = match ResolvedConfig::load(explicit_config.as_deref()) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("[texmcp] config error: {err}");
            return ExitCode::from(2);
        }
    };

    if print_config {
        // 脱敏视图：密钥永远不出现，只报来源与是否存在。
        match serde_json::to_string_pretty(&config.to_redacted_json()) {
            Ok(text) => println!("{text}"),
            Err(err) => {
                eprintln!("[texmcp] cannot render config: {err}");
                return ExitCode::FAILURE;
            }
        }
        return ExitCode::SUCCESS;
    }

    let stdin = io::stdin();
    let stdout = io::stdout();
    let reader = BufReader::new(stdin.lock());
    let writer = io::BufWriter::new(stdout.lock());

    match McpServer::new(reader, writer, config).run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[texmcp] fatal: {err}");
            ExitCode::FAILURE
        }
    }
}

fn print_help() {
    eprintln!(
        "\
TexMCP {} — local MCP server over stdio

USAGE:
    texmcp [stdio]              # 默认即为 stdio
    texmcp --config <path>      # 指定配置文件
    texmcp --print-config       # 输出脱敏后的生效配置
    texmcp --version
    texmcp --help

CONFIG:
    查找顺序：--config → $TEXMCP_CONFIG → ./texmcp.toml → ~/.config/texmcp/texmcp.toml
              （Windows：%APPDATA%\texmcp\texmcp.toml）
    密钥：优先读 provider.api_key_env 指向的环境变量（默认 TEXMCP_API_KEY）。

NOTES:
    协议报文走 stdout（一行一条 JSON-RPC 2.0），日志走 stderr。
    项目工作台、文档、视觉验收（inspect/preview）真实可用；
    生成/派生/导出等需要生图后端或像素算子的工具当前返回 -32004 NOT_IMPLEMENTED。
",
        protocol::SERVER_VERSION
    );
}
