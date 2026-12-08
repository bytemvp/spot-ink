<p align="center">
  <img src="./src-tauri/icons/icon.svg" alt="SpotInk Logo" width="84" height="84" />
</p>

# SpotInk · 划重点

[![CI](https://github.com/bytemvp/spot-ink/actions/workflows/ci.yml/badge.svg)](https://github.com/bytemvp/spot-ink/actions/workflows/ci.yml)
[![Release](https://github.com/bytemvp/spot-ink/actions/workflows/release.yml/badge.svg)](https://github.com/bytemvp/spot-ink/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](./LICENSE)

[English](./README.md) | **简体中文**

面向 **Windows 10/11**、**macOS 12.3+** 与 **Linux (X11 / Wayland)** 直播讲师、技术主播与软件演示者的**轻量级实时屏幕标注、单窗口 GPU 亚像素放大、聚光灯聚焦与直播共享工具**。分别基于 Direct3D11/DXGI（Windows）、Metal/ScreenCaptureKit（macOS）与 Vulkan/X11（`wgpu`，Linux）实现原生硬件加速合成，兼容 **OBS Studio** 与各类直播工具。

## 跨平台安装包与支持矩阵

| 平台 | 发行安装包 | 原生底层后端 | 说明 |
| :--- | :--- | :--- | :--- |
| **Windows 10/11 (x64)** | NSIS 安装包 (`.exe`)、便携版 `.zip` | Direct3D11 + Direct2D + DirectComposition + DXGI + Win32 | 全特性原生支持 |
| **macOS 12.3+ (arm64 / x64)** | Apple Silicon (`_aarch64.dmg`) & Intel (`_x64.dmg`) | Metal (`wgpu`) + ScreenCaptureKit + AppKit `NSPanel` + `CGEventTap` | 纯菜单栏常驻（`LSUIElement`），全屏 PPT 上方悬浮不切屏；详见下方首次启动说明 |
| **Linux (x86_64)** | `.AppImage`、`.deb`、`.rpm` | Vulkan/GLES (`wgpu`) + `XShape`/`XShm`/`XComposite`/`XGrabKey` (X11) + Wayland 适配 | X11 会话 100% 完整对等；Wayland 会话在设置中心提示合成器能力边界 |

### macOS 首次打开与权限指引
- 当前发布的 `.dmg` 为 **ad-hoc 未签名构建**（未接入 Apple Developer ID 公证）。将 `SpotInk.app` 拖入「应用程序」后，如提示“无法打开”或“已损坏”，请在终端执行一次：
  ```bash
  xattr -cr /Applications/SpotInk.app
  ```
- 打开 **SpotInk 设置中心** 按页面顶部权限引导开启 **屏幕录制**（用于 60fps 缩放、定格、单窗采集与截图）和 **辅助功能**（用于穿透态全局快捷键与 `Ctrl + 滚轮`）。

## 核心特性

- **高性能屏幕标注**：
  - 支持自由画笔（二次贝塞尔平滑）、半透明荧光笔（不叠加变暗）、直线、箭头、矩形框、圆形/椭圆框，按住 `Shift` 自动锁定正方形/正圆/45° 方向。
  - 对象级橡皮擦、100 步撤销/重做、一键清屏。
  - **穿透 / 绘制双态切换**：切回指针穿透模式即可正常操作底层 PPT / IDE / 浏览器（Windows `WS_EX_TRANSPARENT`、macOS `ignoresMouseEvents`、Linux X11 `XShape`），屏幕标注默认保留。
  - **防入镜不抢焦点工具条**：点击工具条不退出底层全屏且在 Windows / macOS 支持防捕获隐藏；支持横排/竖排、折叠胶囊与白天/黑夜双主题切换。
- **单窗口丝滑 GPU 放大与定格**：
  - 统一 GPU 亚像素浮点管线（Windows Direct3D11/Direct2D；macOS & Linux 共享 `wgpu` Metal/Vulkan 4 层合成器 + `tiny-skia` 矢量缓存），放大过程中支持直接标注并自动对齐缩放坐标。
  - 支持 **局部跟随放大镜**（圆形/圆角矩形、`160–900px` 可调）与 **全屏平滑缩放**（`1.25x–6.0x`），单次右键或 `Esc` 一步退回穿透且保留放大效果。
  - 60fps GPU 实时动态抓屏（`DXGI Desktop Duplication` / `ScreenCaptureKit` / `XShm`）与兼容快照模式，支持一键 **画面定格（Freeze）**。
- **聚光灯聚焦（Spotlight）**：
  - 支持跟随鼠标与框选固定区域两种模式，圆形/矩形切换、压暗透明度与羽化半径可调，亮区上方可直接叠加标注。
- **直播共享输出（OBS / 抖音窗口采集）**：
  - **自定义区域画框**：透明镂空可拖拽/边缘缩放虚线框，支持 **16:9 横屏 / 9:16 抖音竖屏 / 自由比例** 及常用分辨率预设。
  - **单应用窗口绑定**：自动过滤并绑定指定桌面应用窗口，遮挡不串画面，彻底隔离桌面隐私。
  - **不透明合成输出窗**：独立 `DXGI_SWAP_EFFECT_FLIP_DISCARD` 窗口，拦截最小化防止 OBS/抖音采集停帧，支持一键置底防遮挡。
- **一键带标注截图**：
  - GPU 离屏合成底层画面 + 放大/聚光灯 + 矢量标注，同步写入系统剪贴板并保存 PNG 至 `Pictures/SpotInk/`。
- **配置持久化与自定义**：
  - 自动保存全部外观（含白天/黑夜主题）、6 组自定义色板、显示器偏好、画框位置与 14 项全局快捷键（macOS 支持 `Cmd` 自定义绑定与系统冲突检测），并支持三端原生开机自启（Windows 注册表 / macOS LaunchAgents / Linux XDG autostart）。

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
| 撤销 / 重做 / 滚轮调参 | `Ctrl + Z` / `Ctrl + Y` / `Ctrl+滚轮` | macOS 绘制态原生支持 `Cmd + Z` / `Cmd + Shift + Z`；`Alt/Option + 滚轮` 调放大镜尺寸 |

## 更新日志

各版本的详细变更记录请参阅 [CHANGELOG.md](./CHANGELOG.md)。

## License

基于 [MIT License](./LICENSE) 开源。
