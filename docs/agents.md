# 接入主流 Agent / IDE

TexMCP 是标准 stdio MCP：一条命令、两个参数、一个环境变量。所有客户端都是同一个形状，
差别只在"配置文件放哪"。

统一配置块（后面各节只改路径）：

```json
{
  "mcpServers": {
    "texmcp": {
      "command": "/home/you/.local/bin/texmcp",
      "args": ["stdio"],
      "env": { "TEXMCP_API_KEY": "sk-..." }
    }
  }
}
```

先确认二进制可用：

```bash
texmcp --print-config    # 密钥打码，检查 base_url / 模型 / 项目根
texmcp stdio             # 一般不用手动跑，由客户端拉起
```

## 一张表

| 客户端 | 配置文件 / 入口 | 备注 |
|---|---|---|
| Claude Code | `claude mcp add`；项目级 `.mcp.json` | 支持 `-e` 传 env，推荐 CLI 添加 |
| Cursor | `~/.cursor/mcp.json`（全局）/ `.cursor/mcp.json`（项目） | 与统一块同构 |
| Codex CLI | `~/.codex/config.toml` 的 `[mcp_servers.texmcp]` | TOML，不是 JSON |
| Gemini CLI | `~/.gemini/settings.json` 的 `mcpServers` | 与统一块同构 |
| Antigravity（反重力） | `~/.gemini/config/mcp_config.json`（全局）/ `.agents/mcp_config.json`（工作区） | 也可在 MCP Store 里加自定义 |
| Kiro | `.kiro/settings/mcp.json`（工作区）/ `~/.kiro/settings/mcp.json`（用户） | 支持 `disabledTools`、`autoApprove` |
| OpenCode | `opencode.json` 的 `mcp` 段 | `type: "local"`，command 是数组 |
| T3 Code | 复用 Claude Code / Codex 的配置 | 在 Settings → Providers 指定配置目录 |
| CCS（Claude Code Switch） | 沿用 Claude Code 的 MCP 配置 | 它切的是模型供应商，不是 MCP |
| PI | 通用 stdio 配置 | 入口见其文档；命令/参数/密钥与统一块一致 |
| Devin | 云端环境，需自建/自托管 MCP 入口 | 见下方"云端 Agent" |
| Windsurf | `~/.codeium/windsurf/mcp_config.json` | 与统一块同构 |

Windows 上的差异只有一个：路径和扩展名。

- 命令写 `C:\Users\you\AppData\Local\TexMCP\bin\texmcp.exe`，参数仍是 `["stdio"]`（JSON 里反斜杠要写成 `\\`）；
- 配置由 `scripts\install.ps1` 生成到 `%APPDATA%\texmcp\texmcp.toml`；
- 各客户端配置文件位置一般在 `%USERPROFILE%` 下，把示例里的 `~` 换成 `%USERPROFILE%` 即可。


## Claude Code

```bash
claude mcp add texmcp \
  -e TEXMCP_API_KEY=sk-... \
  -- /home/you/.local/bin/texmcp stdio
```

项目级（团队共享，不写密钥）：

```json
{
  "mcpServers": {
    "texmcp": {
      "command": "/home/you/.local/bin/texmcp",
      "args": ["stdio"],
      "env": { "TEXMCP_API_KEY": "${TEXMCP_API_KEY}" }
    }
  }
}
```

放进仓库根的 `.mcp.json`，密钥留在 shell 环境里。

## Cursor

全局 `~/.cursor/mcp.json`，或项目 `.cursor/mcp.json`：

```json
{
  "mcpServers": {
    "texmcp": {
      "command": "/home/you/.local/bin/texmcp",
      "args": ["stdio"],
      "env": { "TEXMCP_API_KEY": "sk-..." }
    }
  }
}
```

写完在 Settings → MCP 里刷新，能看到 27 个工具、10 篇文档资源。

## Codex CLI

`~/.codex/config.toml`：

```toml
[mcp_servers.texmcp]
command = "/home/you/.local/bin/texmcp"
args = ["stdio"]
env = { TEXMCP_API_KEY = "sk-..." }
```

`env` 也可以省略，改由 shell 导出 `TEXMCP_API_KEY`。

## Gemini CLI

`~/.gemini/settings.json`：

```json
{
  "mcpServers": {
    "texmcp": {
      "command": "/home/you/.local/bin/texmcp",
      "args": ["stdio"],
      "env": { "TEXMCP_API_KEY": "sk-..." }
    }
  }
}
```

## Antigravity（反重力）

全局 `~/.gemini/config/mcp_config.json`，或工作区 `.agents/mcp_config.json`：

```json
{
  "mcpServers": {
    "texmcp": {
      "command": "/home/you/.local/bin/texmcp",
      "args": ["stdio"],
      "env": { "TEXMCP_API_KEY": "sk-..." },
      "tools": { "generate_texture": { "eager": true } }
    }
  }
}
```

`eager` 可选：写生图类工具，省一轮工具发现；不写就懒加载。

## Kiro

工作区 `.kiro/settings/mcp.json`（或用户级 `~/.kiro/settings/mcp.json`）：

```json
{
  "mcpServers": {
    "texmcp": {
      "command": "/home/you/.local/bin/texmcp",
      "args": ["stdio"],
      "env": { "TEXMCP_API_KEY": "sk-..." },
      "disabled": false,
      "autoApprove": ["project_list", "project_status", "sample_texture"]
    }
  }
}
```

只读工具放 `autoApprove`，写盘和生图保持人工确认。

## OpenCode

`opencode.json`：

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "texmcp": {
      "type": "local",
      "command": ["/home/you/.local/bin/texmcp", "stdio"],
      "enabled": true,
      "environment": { "TEXMCP_API_KEY": "sk-..." }
    }
  }
}
```

注意 `command` 是数组，环境变量字段是 `environment`，不是 `env`。

## T3 Code

T3 Code 自己不存 MCP：它跑 Claude Code / Codex，读的是这些 provider 的配置。
做法：

1. 在 T3 Code → Settings → Providers 里确认 Claude 实例用的配置目录；
2. 在该目录用 `claude mcp add` 加上 texmcp，或把 `.mcp.json` 放进该配置目录；
3. 重启对应 provider 会话。

## CCS（Claude Code Switch）

CCS 切换的是模型供应商，MCP 配置仍归 Claude Code。加一次即可：

```bash
claude mcp add texmcp -- /home/you/.local/bin/texmcp stdio
```

切供应商后如果工具消失，检查 CCS 是否用了独立的 `CLAUDE_CONFIG_DIR`。

## PI

按通用 stdio 配置接入，字段与统一块一致：

```json
{
  "mcpServers": {
    "texmcp": {
      "command": "/home/you/.local/bin/texmcp",
      "args": ["stdio"],
      "env": { "TEXMCP_API_KEY": "sk-..." }
    }
  }
}
```

PI 的具体入口（设置页或 `mcp.json`）以它当前文档为准；TexMCP 侧不需要额外适配。

## Devin / 云端 Agent

云端 Agent 的限制不是配置格式，是**运行位置**：

- 二进制要装进它的执行环境（或把 `texmcp` 放进镜像）；
- `TEXMCP_API_KEY` 要在云端环境变量里；
- 它要能访问你的生图 API 的 base_url（自建网关要放行出网）；
- 项目目录 `./projects` 是容器内的，产物不会自动回到你本地 —— 需要对象存储或仓库同步。

本地 MCP 无法被云端直连。要么在云端装同一个二进制，要么后续给 TexMCP 加 HTTP transport。

## 验证清单

接入后让 Agent 跑一遍最小闭环：

1. `project_create`（target=blender，resolution=256）
2. `draw_texture` 画一张纯色
3. `preview_texture` 看是否返回 image 块
4. `tune_response` 曝光 +0.3
5. `inspect_texture` 看亮度变化

五步都通，说明 stdio、密钥、项目根、图像返回都正常。
