# TexMCP Windows 部署脚本（PowerShell 5.1 / 7+）
#
# 做四件事：
#   1. cargo build --release（没有 cargo 时复用已有 exe）
#   2. 安装 texmcp.exe 到 $Prefix
#   3. 首次运行生成配置（默认 %APPDATA%\texmcp\texmcp.toml）
#   4. 打印 MCP 客户端配置片段
#
# 用法：
#   powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1
#   .\scripts\install.ps1 -Prefix "C:\Tools\TexMCP" -ApiBase "https://api.openai.com/v1" -Model "gpt-image-1"
#
# 密钥不写进配置文件，只写环境变量名；真实密钥放在客户端 env 里。

param(
    [string]$Prefix = "$env:LOCALAPPDATA\TexMCP\bin",
    [string]$ConfigPath = "$env:APPDATA\texmcp\texmcp.toml",
    [string]$ApiBase = "https://api.openai.com/v1",
    [string]$Model = "gpt-image-1",
    [string]$KeyEnv = "TEXMCP_API_KEY",
    [switch]$NoConfig,
    [switch]$NoBuild
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$Exe = Join-Path $RepoRoot "target\release\texmcp.exe"

Write-Host "TexMCP 安装"

# ---- 1. 构建 ----
if (-not $NoBuild) {
    $cargo = Get-Command cargo -ErrorAction SilentlyContinue
    if ($cargo) {
        Write-Host "  cargo build --release"
        Push-Location $RepoRoot
        try { cargo build --release } finally { Pop-Location }
    } elseif (Test-Path $Exe) {
        Write-Host "  未找到 cargo，复用已有 release 二进制"
    } else {
        throw "需要 Rust 工具链（https://rustup.rs），或先在有 cargo 的机器上构建"
    }
}

if (-not (Test-Path $Exe)) { throw "二进制不存在：$Exe" }

# ---- 2. 安装 ----
New-Item -ItemType Directory -Force -Path $Prefix | Out-Null
Copy-Item $Exe (Join-Path $Prefix "texmcp.exe") -Force
Write-Host "  已安装：$Prefix\texmcp.exe"

# ---- 3. 配置 ----
if (-not $NoConfig) {
    $ConfigDir = Split-Path -Parent $ConfigPath
    New-Item -ItemType Directory -Force -Path $ConfigDir | Out-Null
    if (Test-Path $ConfigPath) {
        Write-Host "  配置已存在，未覆盖：$ConfigPath"
    } else {
        $content = @"
# TexMCP 配置（由 install.ps1 生成）
# 密钥不放这里：只在客户端 env 里设置 $KeyEnv

[provider]
kind = "openai_compatible"
base_url = "$ApiBase"
api_key_env = "$KeyEnv"
default_model = "$Model"

[[models]]
alias = "default"
model = "$Model"

[defaults]
resolution = 1024
maps = ["base_color", "normal", "roughness"]
format = "png"

[project]
root = "./projects"
"@
        # UTF-8 无 BOM，避免 Rust 侧读入 BOM 后 TOML 解析失败
        $utf8 = New-Object System.Text.UTF8Encoding($false)
        [System.IO.File]::WriteAllText($ConfigPath, $content, $utf8)
        Write-Host "  已写入配置：$ConfigPath"
    }
}

# ---- 4. 打印客户端配置 ----
$exePath = (Join-Path $Prefix "texmcp.exe").Replace('\', '\\')
$json = @"
{
  "mcpServers": {
    "texmcp": {
      "command": "$exePath",
      "args": ["stdio"],
      "env": { "$KeyEnv": "sk-..." }
    }
  }
}
"@

Write-Host ""
Write-Host "下一步：把下面这段放进 MCP 客户端（路径按实际调整）"
Write-Host $json
Write-Host "验证："
Write-Host "  & `"$Prefix\texmcp.exe`" --print-config"
Write-Host "  & `"$Prefix\texmcp.exe`" --version"
Write-Host "文档：$RepoRoot\docs\agents.md"
