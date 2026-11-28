//! 协议层：JSON-RPC 2.0 信封 + MCP 报文类型 + 版本协商。
//!
//! 这一层只关心"报文长什么样、怎么校验"，不关心任何一个工具做什么。
//! 后续新增工具时，协议层基本不需要再改。

pub mod error;
pub mod jsonrpc;
pub mod mcp;
pub mod version;

/// serverInfo 里对外暴露的名字。
pub const SERVER_NAME: &str = "TexMCP";
/// serverInfo 里对外暴露的版本，跟随 Cargo 版本号。
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

pub use error::McpError;
