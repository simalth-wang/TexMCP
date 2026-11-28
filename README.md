# TexMCP

**本地 MCP 材质工作台**：把「贴图」做成「材质」。
接你自己的 OpenAI 兼容生图 API，用项目组织生成、验收、局部重绘、抠图、叠加、织纹、调光、Alpha，最后导出 Blender / Unity / UE 可用的贴图与材质球预览。

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.75%2B-orange.svg)](https://www.rust-lang.org)
[![MCP](https://img.shields.io/badge/MCP-stdio-6f42c1.svg)](https://modelcontextprotocol.io)
[![Platform](https://img.shields.io/badge/platform-Linux%20%7C%20macOS%20%7C%20Windows-lightgrey.svg)](#跨平台)

---

## 为什么不是"一次调用出一张贴图"

真实材质流程是：定规格 → 出多张候选 → 看图验收 → 小步迭代 → 局部修补 → 修缝 → 派生通道 → 导出。
中间断一次，没有状态就得从头来。

TexMCP 把状态落在项目里，`project.json` 是唯一真相源：

```
projects/<id>/
├── project.json      # 规格、血缘、当前 active、历史
├── candidates/       # 每次生成只增不改
├── active/           # 验收通过的当前版本
├── layers/           # 抠图、叠加层、笔刷层
├── derived/          # normal / roughness / height 等派生通道
├── preview/          # 缩略图、材质球
└── export/           # Blender / Unity / UE 交付物
```

三条设计原则：

- **候选不可变**：生成只追加，`accept` 才复制到 `active`，任何时候能回退。
- **模型能看见**：`preview_texture` / `inspect_texture` 返回 image 内容块，多模态模型自己判断"是不是太糊""接缝有没有裂"。
- **模型能自己画**：不依赖生图 API 也能用 SVG 和程序化算子画底图、加细节、补划痕，省额度也更可控。

## 30 秒安装

### Linux / macOS

```bash
git clone https://github.com/simalth-wang/TexMCP.git && cd TexMCP
bash scripts/install.sh
```

脚本会构建 release、装到 `~/.local/bin/texmcp`、生成 `~/.config/texmcp/texmcp.toml`（权限 600），并打印客户端配置。

常用参数：

```bash
bash scripts/install.sh --prefix /usr/local/bin
bash scripts/install.sh --api-base https://你的网关/v1 --model 你的模型名
bash scripts/install.sh --key-env MY_IMAGE_KEY --no-config
```

### Windows

```powershell
git clone https://github.com/simalth-wang/TexMCP.git; cd TexMCP
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1
```

装到 `%LOCALAPPDATA%\TexMCP\bin\texmcp.exe`，配置写到 `%APPDATA%\texmcp\texmcp.toml`（UTF-8 无 BOM）。
参数同名：`-Prefix`、`-ApiBase`、`-Model`、`-KeyEnv`、`-NoConfig`、`-NoBuild`。

### 手动构建

```bash
cargo build --release      # target/release/texmcp(.exe)
cargo test                 # 64 项
cargo clippy --all-targets # 零告警
```

## 接入客户端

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

Windows 把 `command` 换成 `C:\Users\you\AppData\Local\TexMCP\bin\texmcp.exe`。

Claude Code 一条命令：

```bash
claude mcp add texmcp -e TEXMCP_API_KEY=sk-... -- ~/.local/bin/texmcp stdio
```

Claude Code、Cursor、Codex CLI、Gemini CLI、Antigravity、Kiro、OpenCode、T3 Code、CCS、PI、Windsurf 的具体路径与写法，以及 Devin 这类云端 Agent 为什么必须自托管，见 **[docs/agents.md](docs/agents.md)**。

## 能力清单（27 个工具）

**项目与验收（10）**

| 工具 | 作用 |
|---|---|
| `project_create` | 建项目，定 target（blender / unity / ue）、分辨率、通道 |
| `project_list` / `project_status` | 列项目 / 看血缘与当前 active |
| `project_accept_candidate` | 候选转正，保留历史 |
| `inspect_texture` | 亮度、alpha、接缝报告（good / acceptable / seam） |
| `preview_texture` | 返回 image 块，模型自己看 |
| `list_texture_docs` / `read_texture_doc` | 10 篇内置语料（提示词、PBR 通道、平铺、引擎打包等） |
| `list_models` / `provider_check` | 看配置的模型；测后端连通与鉴权 |

**绘制与细节（4）**

`draw_texture`（SVG 栅格化，`tile_safe` 九宫格保证可平铺）、`detail_texture`（程序化颗粒 / 划痕 / 斑点，同 seed 可复现）、`material_ball`（球面 UV + Blinn-Phong，出材质球预览）、`fabric_weave`（plain / twill / satin / herringbone，整数周期无缝）。

**合成与修补（4）**

`matte_extract`（背景估计 + 颜色距离软边 + 腐蚀 + despill，内置抠图）、`place_overlays`（坐标按周期取模，5 种混合模式）、`repair_texture_seam`（骨架）、`derive_texture_maps`（骨架）。

**精细编辑（6）**

| 工具 | 作用 |
|---|---|
| `sample_texture` | 区域均值 / 亮度 / 标准差 / 极值 + 16 桶直方图，先量再改 |
| `adjust_regions` | rect / ellipse 蒙版 + 羽化，亮度 / 对比 / 饱和 / 色温 / gamma / 高光 / 暗部 |
| `brush_paint` | 归一化折线柔边笔，5 种混合模式，距离按环绕算 |
| `edit_alpha` | luma / color / existing 三种蒙版来源 + 反转 / gamma / 阈值 |
| `tune_response` | 全局光感，线性空间计算，不破平铺 |

**生成与交付（3，骨架）**

`generate_texture`、`inpaint_regions`、`export_texture_set` 目前返回 `-32004 NOT_IMPLEMENTED`——不假装成功。协议、参数、项目接线都已定好，接上 provider HTTP 与引擎打包即可启用。

> 状态：**21 个真实可用 / 6 个骨架**。骨架工具会明确报错，不会产出空文件。

## 一个完整例子：老床单

模型接到"做一张发霉的老床单"后，自己跑完这条链：

1. `project_create`（1024，blender）
2. `draw_texture` 出米白底布 → `preview_texture` 自己看一眼
3. `detail_texture` 加霉斑与泛黄块（同 seed 可复现）
4. `matte_extract` 抠出霉斑层（实测覆盖 11.5%，软边 0.2%）
5. `place_overlays` 三处 `multiply` 叠加（覆盖 3.1%）
6. `fabric_weave` 织纹 → `adjust_regions` 压暗四角 → `brush_paint` 补 4 笔纤维与高光
7. `tune_response` 曝光 −0.12 把亮度 0.81 拉到 0.76
8. `inspect_texture`（alpha=false，接缝 acceptable）+ `material_ball`（覆盖 78.5%）

全程没有"重生成整张图"，每一步都能单独回退。

## 配置

查找顺序：`--config` → `$TEXMCP_CONFIG` → `./texmcp.toml` → 用户级配置。
用户级位置：Linux/macOS `~/.config/texmcp/texmcp.toml`，Windows `%APPDATA%\texmcp\texmcp.toml`。

```toml
[provider]
kind = "openai_compatible"
base_url = "https://api.openai.com/v1"
api_key_env = "TEXMCP_API_KEY"    # 密钥只认环境变量，不写文件
default_model = "gpt-image-1"

[[models]]
alias = "default"
model = "gpt-image-1"

[defaults]
resolution = 1024
maps = ["base_color", "normal", "roughness"]

[project]
root = "./projects"
```

环境变量覆盖：`TEXMCP_BASE_URL`、`TEXMCP_MODEL`。检查生效配置用 `texmcp --print-config`（密钥打码）。

## 协议行为

- 传输：stdio，一行一条 JSON-RPC 2.0；stdout 只有报文，日志全部 stderr。
- 版本：`2025-06-18`，兼容 `2025-03-26`、`2024-11-05`，未命中回落最新。
- 错误码：`-32700` 解析、`-32600` 非法请求（握手前除 `initialize`/`ping` 一律拒）、`-32601` 未知方法、`-32602` 非法参数、`-32002` 资源不存在、`-32004` 未实现。
- 资源：`texture://docs/<id>`、`texture://projects/<id>`。

## 跨平台

| | Linux | macOS | Windows |
|---|---|---|---|
| 二进制 | `texmcp` | `texmcp` | `texmcp.exe` |
| 安装脚本 | `scripts/install.sh` | 同左 | `scripts/install.ps1` |
| 配置 | `~/.config/texmcp/texmcp.toml` | 同左 | `%APPDATA%\texmcp\texmcp.toml` |
| 换行 | `\n` | `\n` | 读取容忍 `\r\n`，输出固定 `\n` |

路径全部走 `PathBuf`，不拼字符串；Windows 下配置文件按 UTF-8 无 BOM 写入。

## 目录结构

```
src/
├── protocol/    # JSON-RPC、MCP 方法、错误码、版本协商
├── transport/   # stdio
├── server/      # 会话循环、分发
├── handlers/    # initialize / tools / resources / logging
├── registry/    # 工具注册表与 Runtime
├── runtime/     # 共享状态：配置、项目根、provider
├── config/      # TOML + env + 平台路径
├── provider/    # OpenAI 兼容后端（HTTP 接线中）
├── pipeline/    # 生成 / 迭代契约
├── project/     # project.json、候选、血缘
├── imaging/     # 缩略图、亮度、接缝报告
├── render/      # svg / 程序化 / 抠图 / 合成 / 织纹 / 材质球 / 调色 / 笔刷 / alpha
├── tools/       # 27 个工具的入口
└── docs/        # 内置语料（include_str!）
```

## License

MIT，见 [LICENSE](LICENSE)。

---

**English.** TexMCP is a local stdio MCP server that turns texture generation into a material workflow: project-scoped candidates, visual self-review via image content blocks, AI matting and overlay compositing, weave, region retouch, brush, alpha, tone, and material-ball preview — on top of any OpenAI-compatible image API. Ships as a single Rust binary for Linux, macOS and Windows. 21 tools are implemented; 6 (generation / inpaint / seam repair / map derivation / export) are contract-complete stubs that return `-32004` rather than fake output.
