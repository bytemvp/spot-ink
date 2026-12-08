<p align="center">
  <img src="./src-tauri/icons/icon.svg" alt="SpotInk Logo" width="84" height="84" />
</p>

# SpotInk · 划重点

[![CI](https://github.com/bytemvp/spot-ink/actions/workflows/ci.yml/badge.svg)](https://github.com/bytemvp/spot-ink/actions/workflows/ci.yml)
[![Release](https://github.com/bytemvp/spot-ink/actions/workflows/release.yml/badge.svg)](https://github.com/bytemvp/spot-ink/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](./LICENSE)

[English](./README.md) | **简体中文**

面向 Windows 10/11 直播讲师、技术主播与软件演示者的**轻量级实时屏幕标注、单窗口 GPU 亚像素放大、聚光灯聚焦与直播共享工具**。提供直观的区域画框与标注交互，深度兼容 **OBS Studio** 与 **抖音直播伴侣**。

## 核心特性

- **高性能屏幕标注**：
  - 支持自由画笔（二次贝塞尔平滑）、半透明荧光笔（不叠加变暗）、直线、箭头、矩形框、圆形/椭圆框，按住 `Shift` 自动锁定正方形/正圆/45° 方向。
  - 对象级橡皮擦、100 步撤销/重做、一键清屏。
  - **穿透 / 绘制双态切换**：切回指针穿透模式即可正常操作底层 PPT / IDE / 浏览器，屏幕标注默认保留（支持在设置中开启“切回穿透自动清屏”）。
  - **防入镜不抢焦点工具条**：`WS_EX_NOACTIVATE` + `WDA_EXCLUDEFROMCAPTURE`，点击工具条不退出底层软件全屏、不进入直播画面，支持横排/竖排、折叠胶囊与白天/黑夜双主题切换。
- **单窗口丝滑 GPU 放大与定格**：
  - 统一 Direct3D11 + Direct2D + DirectComposition 浮点亚像素管线与 `DwmFlush()` 垂直同步驱动，放大过程中支持直接标注并自动对齐缩放坐标。
  - 支持 **局部跟随放大镜**（圆形/圆角矩形、尺寸 `160–900px` 可调）与 **全屏平滑缩放**（`1.25x–6.0x`），右键即可解锁视口位置继续平移。
  - 双采集源切换：**60fps GPU 实时动态（DXGI Desktop Duplication）** 与 **OBS 显示器采集兼容快照模式**；支持一键 **画面定格（Freeze）**。
- **聚光灯聚焦（Spotlight）**：
  - 支持跟随鼠标与框选固定区域两种模式，圆形/矩形切换、压暗透明度与羽化半径可调，亮区上方可直接叠加标注。
- **直播共享输出（OBS / 抖音窗口采集）**：
  - **自定义区域画框**：透明镂空可拖拽/边缘缩放虚线框，支持 **16:9 横屏 / 9:16 抖音竖屏 / 自由比例** 及常用分辨率预设。
  - **单应用窗口绑定**：自动过滤并绑定指定桌面应用窗口，遮挡不串画面，彻底隔离桌面隐私。
  - **不透明合成输出窗**：独立 `DXGI_SWAP_EFFECT_FLIP_DISCARD` 窗口，拦截最小化防止 OBS/抖音采集停帧，支持一键置底防遮挡。
- **一键带标注截图**：
  - GPU 离屏合成底层画面 + 放大/聚光灯 + 矢量标注，同步写入系统剪贴板并保存 PNG 至 `%USERPROFILE%\Pictures\SpotInk\`。
- **配置持久化与自定义**：
  - 自动保存全部外观（含白天/黑夜主题）、6 组自定义色板、显示器偏好、画框位置与 14 项全局快捷键至 `%APPDATA%\SpotInk\config.json`，支持热键冲突检测与 Windows 开机自启。

## 默认快捷键速查

| 功能 | 默认快捷键 | 说明 |
| :--- | :--- | :--- |
| 切换 绘制 / 鼠标穿透 | `Ctrl + Shift + D` | 支持在设置中心自定义 |
| 一键清屏 | `Ctrl + Shift + C` | 清空当前全部标注 |
| 显示 / 隐藏悬浮工具条 | `Ctrl + Shift + H` | 紧急隐藏或呼出工具条 |
| 局部跟随放大镜开关 | `Ctrl + Shift + Z` | 开启/关闭局部放大镜 |
| 全屏平滑缩放开关 | `Ctrl + Alt + Z` | 开启/关闭整屏缩放 |
| 增大 / 减小放大倍率 | `Ctrl + Shift + =` / `-` | 调节范围 `1.25x–6.0x` |
| 锁定 / 解锁放大视口 | `Ctrl + Alt + P` | 左键落笔自动锁定，右键解锁 |
| 刷新背景（OBS 兼容模式） | `Ctrl + Shift + R` | 手动刷新静态背景帧 |
| 一键定格 / 恢复画面 | `Ctrl + Shift + F` | 冻结当前桌面用于精细标注 |
| 聚光灯开关 / 框选区域 | `Ctrl + Shift + L` / `Ctrl + Alt + L` | 支持滚轮调节半径 |
| 开启 / 关闭直播共享输出窗 | `Ctrl + Shift + O` | 呼出合成输出窗与区域画框 |
| 一键带标注截图 | `Ctrl + Shift + S` | 复制剪贴板并保存 PNG |
| 绘制态内工具直达 | `1` ~ `7` | 1画笔 2荧光笔 3直线 4箭头 5矩形 6圆形 7橡皮 |
| 撤销 / 重做 / 滚轮调参 | `Ctrl + Z` / `Ctrl + Y` / `Ctrl+滚轮` | `Alt + 滚轮` 可调节放大镜范围 |

## 本地开发与构建

### 环境要求
- Windows 10 / 11 (x64) + Edge WebView2 Runtime
- Node.js 22+ & pnpm 12 (`corepack enable`)
- Rust `stable-x86_64-pc-windows-msvc` & MSVC Build Tools

### 常用命令

```bash
# 安装前端依赖
pnpm install

# 启动开发环境（Vite 127.0.0.1:14210 + Tauri 原生宿主）
pnpm tauri dev

# 前端类型检查与构建
pnpm run build

# 运行 Rust 单元测试
cargo test --manifest-path src-tauri/Cargo.toml

# 一键构建 Release 并生成绿色便携包 (dist-portable/SpotInk-v*-win64/)
pnpm run package:portable
```

### 发布 GitHub Release

项目内置 `.github/workflows/ci.yml` 与 `.github/workflows/release.yml`：
- 推送代码至 `main` 或提交 PR 时自动执行前端检查、Rust 单元测试与构建验证。
- 推送 `v*` 版本标签时自动在 `windows-latest` 上构建 NSIS 安装包、绿色便携压缩包及 `SHA256SUMS.txt` 并发布 Release：

```bash
git tag v0.1.0
git push origin v0.1.0
```

## 技术架构与目录

详细架构设计与开发路线图请参阅 [docs/architecture-and-roadmap.md](./docs/architecture-and-roadmap.md)。

```text
spotink/
├── .github/workflows/       # CI 测试与 Windows Release 自动构建流程
├── docs/                    # 架构设计文档与里程碑路线图
├── scripts/                 # 绿色单文件便携版打包与图标生成脚本
├── src/                     # Tauri v2 前端控制面 (React + TypeScript + Tailwind + Zustand)
└── src-tauri/src/           # Rust 原生 Windows 渲染与采集核心 (D3D11 / Direct2D / DXGI / Win32)
    ├── config/              # JSON 配置持久化与 Windows 开机自启注册表
    └── engine/              # 叠加层、DXGI 采集、单窗采集、区域画框、合成输出窗、热键与截图
```

## 更新日志

各版本的详细变更记录请参阅 [CHANGELOG.md](./CHANGELOG.md)。

## License

基于 [MIT License](./LICENSE) 开源。
