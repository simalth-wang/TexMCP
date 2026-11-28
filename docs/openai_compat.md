# 配置 OpenAI 兼容生图 API

TexMCP 不内置任何模型，只发起 **OpenAI 协议兼容** 的 `POST /images/generations` 请求。任何实现了这套接口的服务都能接：官方 OpenAI、Azure OpenAI（需改写 base_url）、自建 one-api / new-api 网关、各家兼容层。

## 最小配置

```toml
# texmcp.toml
[provider]
kind = "openai_compatible"
base_url = "https://api.openai.com/v1"
api_key_env = "TEXMCP_API_KEY"   # 推荐：密钥留在环境变量里
default_model = "gpt-image-1"
timeout_secs = 120
```

```bash
export TEXMCP_API_KEY="sk-..."
```

也可以直接写 `api_key = "sk-..."`（方便本地调试），但配置文件一旦进版本库就会泄漏密钥。`--print-config` 只输出打码后的值。

## 模型别名

生图服务的模型名又长又难记，且在网关里常被改写。用别名映射：

```toml
[[models]]
alias = "fast"
model = "dall-e-3"
note = "便宜、快，只支持 1024x1024 / 1792x1024 这类固定尺寸"

[[models]]
alias = "hq"
model = "gpt-image-1"
note = "支持透明通道与多图，材质细节更好"
```

调用时 `model = "hq"`，MCP 负责翻译成真实模型名。别名表由 `list_models` 工具暴露，AI 可以先查再选。

## 各家的差异（会咬人的部分）

| 项目 | OpenAI 官方 | 常见兼容网关 |
| --- | --- | --- |
| 返回格式 | `b64_json` 或 `url` 二选一 | 多数只给 `url`，且有效期很短 |
| `n` 多图 | dalle 支持，gpt-image 支持 | 部分网关把 `n` 忽略，只回一张 |
| 尺寸 | 固定枚举 | 可能接受任意宽高 |
| 透明底 | gpt-image-1 支持 `background: transparent` | 支持度参差 |
| 速率限制 | 严格，按分钟计 | 取决于上游 |

因此 MCP 侧的处理约定是：**先下载落盘，再返回本地路径**。不把 URL 传给后续工具，避免链接过期导致派生失败。多图请求若网关只回一张，返回结果里如实写 `requested_n` 与实际 `returned`，不假装成功。

## 参数透传

各家都有私有字段（`quality`、`style`、`moderation`、`seed`…）。`generate_texture` 留了 `provider_params` 对象，原样合并进请求体，不校验、不猜测。这样换服务不用改 MCP。

## 排障顺序

1. `provider_check` 看配置是否完整（base_url、密钥来源、别名表）。
2. 直接 curl 一次 `/images/generations`，确认网关本身可用。
3. 401：密钥没读到，检查 `api_key_env` 指向的变量名是否拼错。
4. 400 且提示 size 非法：换成服务端支持的固定尺寸。
5. 200 但 `data` 为空：网关吞了参数或触发了内容审核，看返回体的 `error`。
