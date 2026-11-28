//! stdio 传输：按行读、按行写。
//!
//! 读：`BufRead::read_line`，容忍 `\r\n`、跳过空行。
//! 写：序列化成单行 JSON，加 `\n`，立刻 flush（否则客户端会卡在等包）。

use serde_json::Value;
use std::io::{self, BufRead, Write};

pub struct StdioTransport<R: BufRead, W: Write> {
    reader: R,
    writer: W,
}

impl<R: BufRead, W: Write> StdioTransport<R, W> {
    pub fn new(reader: R, writer: W) -> Self {
        Self { reader, writer }
    }

    /// 读下一行原始报文；返回 `None` 表示输入流结束（客户端关闭了管道）。
    /// 空行返回 `Some("")`，由上层决定忽略。
    pub fn read_line(&mut self) -> io::Result<Option<String>> {
        let mut buf = String::new();
        let read = self.reader.read_line(&mut buf)?;
        if read == 0 {
            return Ok(None);
        }
        Ok(Some(buf.trim_end_matches(['\r', '\n']).to_owned()))
    }

    /// 写一条报文并 flush。
    pub fn write_message(&mut self, message: &Value) -> io::Result<()> {
        let mut line = serde_json::to_string(message).map_err(|e| {
            io::Error::new(io::ErrorKind::InvalidData, format!("serialize failed: {e}"))
        })?;
        // 防御：序列化结果理论上不含换行，出现就说明报文里混进了裸换行。
        debug_assert!(!line.contains('\n'));
        line.push('\n');
        self.writer.write_all(line.as_bytes())?;
        self.writer.flush()
    }

    #[allow(dead_code)] // 预留给需要绕过报文直接写的场景
    pub fn writer_mut(&mut self) -> &mut W {
        &mut self.writer
    }
}
