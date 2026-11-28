//! 资源能力：把随附文档以 `texture://docs/<id>` 暴露为只读 Markdown 资源。
//!
//! 工具（list_texture_docs / read_texture_doc）给 Agent 用，资源给客户端 UI 用 ——
//! 两条通道读的是同一份语料，不会出现"工具说 A、界面显示 B"。

use crate::docs;
use crate::protocol::McpError;
use crate::server::McpServer;
use serde_json::{json, Value};
use std::io::{BufRead, Write};

impl<R: BufRead, W: Write> McpServer<R, W> {
    pub(crate) fn handle_resources_list(&mut self, _params: Option<Value>) -> Result<Value, McpError> {
        let resources: Vec<Value> = docs::all().iter().map(docs::resource_json).collect();
        Ok(json!({ "resources": resources, "nextCursor": Value::Null }))
    }

    pub(crate) fn handle_resource_templates_list(
        &mut self,
        _params: Option<Value>,
    ) -> Result<Value, McpError> {
        // 文档 id 是有限集合，直接逐个列资源，不需要模板。
        Ok(json!({ "resourceTemplates": [], "nextCursor": Value::Null }))
    }

    pub(crate) fn handle_resource_read(&mut self, params: Option<Value>) -> Result<Value, McpError> {
        let uri = params
            .as_ref()
            .and_then(|p| p.get("uri"))
            .and_then(Value::as_str)
            .ok_or_else(|| McpError::invalid_params("`resources/read` requires a string `uri`"))?
            .to_owned();

        if let Some(id) = uri.strip_prefix("texture://docs/") {
            return match docs::get(id) {
                Some(doc) => Ok(json!({
                    "contents": [{
                        "uri": format!("texture://docs/{}", doc.id),
                        "mimeType": "text/markdown",
                        "text": doc.body,
                    }]
                })),
                None => Err(McpError::resource_not_found(&uri)),
            };
        }

        // 项目清单也作为资源可读，方便客户端直接展示当前状态。
        if let Some(project_id) = uri.strip_prefix("texture://projects/") {
            let store = crate::project::ProjectStore::new(&self.runtime.config.project.root);
            return match store.open(project_id) {
                Ok(manifest) => {
                    let text = serde_json::to_string_pretty(&manifest).unwrap_or_default();
                    Ok(json!({
                        "contents": [{
                            "uri": format!("texture://projects/{}", manifest.id),
                            "mimeType": "application/json",
                            "text": text,
                        }]
                    }))
                }
                Err(_) => Err(McpError::resource_not_found(&uri)),
            };
        }

        Err(McpError::resource_not_found(&uri))
    }
}
