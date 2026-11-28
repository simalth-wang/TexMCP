//! 协议版本协商。
//!
//! MCP 的规则是：客户端在 `initialize` 里带上它支持的 `protocolVersion`，
//! 服务端如果支持就原样回，不支持就回自己能支持的最高版本，由客户端决定是否继续。
//! 因此这里只有"接受列表"和"回落"两件事。

/// 服务端默认对外声明的最新版本。
pub const LATEST: &str = "2025-06-18";

/// 服务端可接受的版本集合（新 -> 旧）。
pub const SUPPORTED: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// 按客户端请求的版本协商出实际使用的版本。
///
/// - 命中 `SUPPORTED` → 用客户端要的；
/// - 未命中 → 回落到 [`LATEST`]。
pub fn negotiate(requested: &str) -> &'static str {
    match SUPPORTED.iter().find(|v| **v == requested) {
        Some(v) => v,
        None => LATEST,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_version_is_echoed() {
        assert_eq!(negotiate("2025-03-26"), "2025-03-26");
    }

    #[test]
    fn unknown_version_falls_back_to_latest() {
        assert_eq!(negotiate("2021-01-01"), LATEST);
    }
}
