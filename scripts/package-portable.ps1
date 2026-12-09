$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$Version = "0.3.5"
$ReleaseExe = Join-Path $Root "src-tauri\target\release\spotink.exe"
$OutDir = Join-Path $Root "dist-portable\SpotInk-v$Version-win64"

Write-Host "==> Building frontend production bundle..."
Push-Location $Root
try {
    pnpm run build
    if ($LASTEXITCODE -ne 0) { throw "pnpm run build failed" }

    Write-Host "==> Building Rust Release binary (with embedded frontend)..."
    cargo build --release --manifest-path (Join-Path $Root "src-tauri\Cargo.toml")
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
}
finally {
    Pop-Location
}

if (-not (Test-Path $ReleaseExe)) {
    throw "Release binary not found at $ReleaseExe"
}

if (Test-Path $OutDir) {
    Remove-Item -Recurse -Force $OutDir
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

Copy-Item $ReleaseExe (Join-Path $OutDir "SpotInk.exe")

$Readme = @"
SpotInk · 划重点 v$Version 绿色单文件便携版 (Windows 10/11 x64)
============================================================

双击 SpotInk.exe 即可直接运行（需系统内置 Edge WebView2 Runtime，Windows 11 已自带）。

核心快捷键：
- Ctrl + Shift + D : 切换「标注绘制 / 鼠标穿透」
- Ctrl + Shift + Z : 开启 / 关闭「局部跟随放大镜」
- Ctrl + Alt + Z   : 开启 / 关闭「全屏平滑缩放」
- Ctrl + Shift + F : 一键定格画面
- Ctrl + Shift + L : 开启 / 关闭聚光灯
- Ctrl + Shift + O : 开启 / 关闭「自定义区域画框 + 直播合成输出窗」
- Ctrl + Shift + S : 一键带标注截图（同步写入剪贴板与「图片\SpotInk」目录）
- Ctrl + Shift + H : 显示 / 隐藏悬浮工具条

配置文件路径：
%APPDATA%\SpotInk\config.json
"@
Set-Content -Path (Join-Path $OutDir "README.txt") -Value $Readme -Encoding UTF8

$SizeMb = [Math]::Round((Get-Item (Join-Path $OutDir "SpotInk.exe")).Length / 1MB, 2)
Write-Host "==> Portable package ready: $OutDir (SpotInk.exe: $SizeMb MB)"
