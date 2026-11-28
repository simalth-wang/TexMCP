//! 传输层。骨架期只实现 stdio（MCP 本地服务器的主流形态）。
//!
//! 关键约束：stdout 只能出现协议报文，一行一条；任何日志都走 stderr。

pub mod stdio;

pub use stdio::StdioTransport;
