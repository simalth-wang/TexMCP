#!/usr/bin/env sh
# TexMCP 本地部署脚本
#
# 做四件事：
#   1. 构建 release 二进制（已构建则跳过）
#   2. 安装到 $PREFIX（默认 ~/.local/bin）
#   3. 首次运行时生成配置（默认 ~/.config/texmcp/texmcp.toml，权限 600）
#   4. 打印可直接粘进 MCP 客户端的配置片段
#
# 用法：
#   ./scripts/install.sh
#   ./scripts/install.sh --prefix /usr/local/bin --api-base https://api.openai.com/v1 --model gpt-image-1
#   ./scripts/install.sh --key-env MY_IMAGE_KEY --no-config
#
# 注意：密钥不写进配置文件。脚本只写 api_key_env 的名字，真实密钥放在客户端 env 里。

set -eu

REPO_ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
PREFIX="${PREFIX:-$HOME/.local/bin}"
CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/texmcp"
CONFIG_PATH="$CONFIG_DIR/texmcp.toml"
API_BASE="https://api.openai.com/v1"
MODEL="gpt-image-1"
KEY_ENV="TEXMCP_API_KEY"
WRITE_CONFIG=1
BUILD=1

usage() {
    sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'
}

while [ $# -gt 0 ]; do
    case "$1" in
        --prefix)      PREFIX="$2"; shift 2 ;;
        --config)      CONFIG_PATH="$2"; shift 2 ;;
        --api-base)    API_BASE="$2"; shift 2 ;;
        --model)       MODEL="$2"; shift 2 ;;
        --key-env)     KEY_ENV="$2"; shift 2 ;;
        --no-config)   WRITE_CONFIG=0; shift ;;
        --no-build)    BUILD=0; shift ;;
        -h|--help)     usage; exit 0 ;;
        *) echo "未知参数：$1" >&2; exit 2 ;;
    esac
done

log() { printf '  %s\n' "$*"; }
fail() { printf '错误：%s\n' "$*" >&2; exit 1; }

printf 'TexMCP 安装\n'

# ---- 1. 构建 ----
BIN="$REPO_ROOT/target/release/texmcp"
if [ "$BUILD" -eq 1 ]; then
    if command -v cargo >/dev/null 2>&1; then
        log "cargo build --release"
        ( cd "$REPO_ROOT" && cargo build --release )
    elif [ -x "$BIN" ]; then
        log "未找到 cargo，复用已有 release 二进制"
    else
        fail "需要 Rust 工具链（https://rustup.rs），或先在有 cargo 的机器上构建"
    fi
fi
[ -x "$BIN" ] || fail "二进制不存在：$BIN"

# ---- 2. 安装 ----
mkdir -p "$PREFIX"
install -m 0755 "$BIN" "$PREFIX/texmcp"
log "已安装：$PREFIX/texmcp"

# ---- 3. 配置 ----
if [ "$WRITE_CONFIG" -eq 1 ]; then
    mkdir -p "$CONFIG_DIR"
    if [ -f "$CONFIG_PATH" ]; then
        log "配置已存在，未覆盖：$CONFIG_PATH"
    else
        umask 077
        cat > "$CONFIG_PATH" <<EOF
# TexMCP 配置（由 install.sh 生成）
# 密钥不放这里：只在客户端 env 里设置 $KEY_ENV

[provider]
kind = "openai_compatible"
base_url = "$API_BASE"
api_key_env = "$KEY_ENV"
default_model = "$MODEL"

[[models]]
alias = "default"
model = "$MODEL"

[defaults]
resolution = 1024
maps = ["base_color", "normal", "roughness"]
format = "png"

[project]
root = "./projects"
EOF
        chmod 600 "$CONFIG_PATH"
        log "已写入配置：$CONFIG_PATH"
    fi
fi

# ---- 4. 打印客户端配置 ----
cat <<EOF

下一步：把下面这段放进 MCP 客户端（把路径换成你的实际路径）

{
  "mcpServers": {
    "texmcp": {
      "command": "$PREFIX/texmcp",
      "args": ["stdio"],
      "env": { "$KEY_ENV": "sk-..." }
    }
  }
}

验证：

  "$PREFIX/texmcp" --print-config     # 密钥会打码
  "$PREFIX/texmcp" stdio              # 接客户端时由客户端拉起

常用参数：--config <路径>、--print-config。
文档：$REPO_ROOT/docs/agents.md（各客户端接入）、$REPO_ROOT/docs/workflow.md（材质流程）。
EOF
