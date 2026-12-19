# Changelog

All notable changes to **SpotInk** (**SpotInk · 划重点**) are documented in this file. Format follows [Keep a Changelog](https://keepachangelog.com/en/1.0.0/).  
所有对 **SpotInk · 划重点** 的重要变更均记录在本文件中，格式遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.0.0/) 规范。

## [v0.3.9] - 2026-12-19

### Fixed / 修复
- **Local Magnifier Edge Blind-Spot & Smooth Edge Panning / 局部放大镜四边盲区修复与无缝贴边平移**: Switched `LocalLens` source sampling to cursor-anchored mapping so left, right, top, and bottom monitor edges are completely reachable with zero cursor drift (`desktop_to_visual(cx, cy) == (cx, cy)`), added locked-mode over-drag panning and edge-preserving resize without snapping focus inward, aligned pixel-inclusive cursor edge normalization across Windows and macOS, and guarded `wgpu`/software compositor edge UV sampling against rounding seams. / 将局部放大镜采样切换为光标锚定无缝贴边映射，彻底消除屏幕左/右/上/下四边盲区并保持光标与画面像素零漂移；锁定态支持贴边过拖平移且缩放边框不丢失边缘聚焦；统一 Windows 与 macOS 边缘光标归一化并加固跨平台合成器边界 UV 采样防透明缝。

## [v0.3.8] - 2026-12-14

### Added / 新增
- **Settings Window Pin Toggle / 设置窗口置顶开关**: The settings window is no longer forced always-on-top by default; a new pin button in its header toggles always-on-top and the choice is persisted (settings_always_on_top, reset by *Reset all config*). / 设置窗口默认不再强制置顶，头部新增置顶/取消置顶按钮，状态持久化保存（settings_always_on_top），重置配置时恢复为不置顶。

## [v0.3.7] - 2026-12-10

### Changed / 变更
- **Windows & macOS Focus / 聚焦 Windows 与 macOS 双端**: Removed Linux (`X11` / `Wayland`) backend, build dependencies, and packaging jobs to focus exclusively on Windows 10/11 and macOS 12.3+. / 移除 Linux（X11 / Wayland）后端实现、构建依赖与发版任务，专注打磨 Windows 10/11 与 macOS 12.3+ 原生体验。

### Fixed / 修复
- **macOS Global Hotkeys / macOS 全局快捷键可靠性修复**: Added Carbon `RegisterEventHotKey` global hotkey registration alongside an auto-retrying `CGEventTap` loop that automatically starts and syncs permissions once Accessibility (`AXIsProcessTrusted()`) is granted, without requiring an app restart. / 为全局快捷键接入 Carbon `RegisterEventHotKey` 与授权后自动重连的 `CGEventTap` 监听循环，开启辅助功能后无需重启即可立即生效并自动刷新权限状态。
- **macOS Toolbar Hover Cursor & Tooltips / macOS 工具条悬停指针与提示修复**: Enabled `acceptsMouseMovedEvents` + `NSTrackingActiveAlways` tracking on the non-activating toolbar window, synchronized native hover cursors (`pointingHand` / `openHand`), and added a non-activating, anti-capture floating `SpotInkTooltipPanel` so tooltips are never clipped by the toolbar height. / 为非激活工具条窗口启用悬停事件追踪与指针状态同步，并新增不被窗口高度裁剪的防入镜原生浮动提示面板 `SpotInkTooltipPanel`。
- **Default Medium Stroke Width Highlight / 开始标注默认中等笔粗细高亮**: Enhanced the active preset indicator for stroke width (`4px` medium) in both light and dark toolbar themes and guarded `AppConfig::normalize()` against invalid values. / 增强暗黑与白天模式下工具条笔粗细激活态的边框与圆点高亮，并在 `AppConfig::normalize()` 中补充无效线宽回退保护。

## [v0.3.6] - 2026-12-10

### Fixed / 修复
- **Linux Wayland Thread-Safety & Clippy Lints / Linux Wayland 线程安全与 Clippy 编译修复**: Wrapped `wl_shm` / `zwlr_screencopy` `mmap` buffers in a `Send`-safe [`ShmMmap`] owner with shared `munmap` cleanup, fixed `poll_fd()` temporary borrow lifetimes across `prepare_read()` loops, removed an unnecessary `mut` binding, and adopted `c"spotink-wl-shm"`, `?`, and `std::mem::take` to pass `cargo clippy --all-targets -- -D warnings`. / 新增带 `Send` 语义与统一 `munmap` 释放的 `ShmMmap` 封装以安全跨越引擎线程传递 `wl_shm` 与 `zwlr_screencopy` 映射缓冲区，修复 `poll_fd()` 临时借用生命周期与冗余 `mut`，并按 `clippy -D warnings` 规范改为 `c""` 字面量、`?` 运算符和 `std::mem::take`。
- **macOS `dead_code` Build Errors / macOS `dead_code` 编译修复**: Scoped `allow(dead_code)` on `GpuCompositor::new_for_surface` and `SoftwareCompositor` to `not(target_os = "linux")` so macOS builds pass `-D warnings`. / 将 `GpuCompositor::new_for_surface` 与 `SoftwareCompositor` 的 `allow(dead_code)` 条件扩展为 `not(target_os = "linux")`，修复 macOS `-D warnings` 构建报错。

## [v0.3.5] - 2026-12-09

### Added / 新增
- **Native Linux Wayland Overlay Engine / 原生 Linux Wayland 叠加层引擎**: Added a pure-Rust Wayland overlay engine (`wayland-client` / `wayland-protocols` / `wayland-protocols-wlr`) supporting `zwlr-layer-shell-v1` + `zwlr-screencopy-v1` on KDE Plasma, Hyprland, and Sway, fullscreen transparent `xdg_toplevel` + XDG Desktop Portal (`gdbus`) screenshot fallback on GNOME Wayland, and real `wl_output` monitor discovery. / 新增纯 Rust 原生 Wayland 叠加层引擎：KDE/Hyprland/Sway 支持 `zwlr-layer-shell-v1` 穿透叠加与 `zwlr-screencopy-v1` 零弹窗抓屏，GNOME Wayland 支持全屏透明 `xdg_toplevel` 画布与 XDG Desktop Portal 截屏，并补全基于 `wl_output` 的显示器识别。
- **Shared 4-Layer CPU Software Compositor / 共享 4 层 CPU 软合成器**: Added `SoftwareCompositor` matching `composite.wgsl` (base/freeze/window, LocalLens magnifier, spotlight, and `tiny-skia` vector annotations) for Wayland `wl_shm` and X11 software fallback. / 新增与 `composite.wgsl` 对齐的 4 层软合成器 `SoftwareCompositor`，服务 Wayland `wl_shm` 与 X11 无硬件加速环境。

### Fixed / 修复
- **macOS Launch Crash & Metal Surface Safety / macOS 启动闪退与 Metal 表面线程安全修复**: Fixed `SpotInkOverlayView` and `SpotInkLiveMetalView` using AppKit `makeBackingLayer` / `wantsUpdateLayer` instead of UIKit `+layerClass`, switched `wgpu` surface creation to `SurfaceTargetUnsafe::CoreAnimationLayer` so background threads never touch `NSView`, guarded startup `SCShareableContent` calls with `CGPreflightScreenCaptureAccess()`, and enabled `macOSPrivateApi` for the transparent toolbar. / 修复 `NSView` 误用 UIKit `+layerClass` 导致的 `SIGABRT` 启动闪退，改为 AppKit `makeBackingLayer` 与线程安全的 `CoreAnimationLayer` 创建表面，为启动窗口枚举增加屏幕录制权限预检，并启用 `macOSPrivateApi` 支持透明工具条。
- **Linux X11 & VMware Rendering Reliability / Linux X11 与 VMware 兼容性加固**: Fixed `GpuCompositor` adapter/transparent alpha checks (`new_for_surface`), added automatic `XPutImage` ARGB software fallback for VMware SVGA3D and non-Vulkan GPUs, added X11 compositor presence diagnostics, preserved floating toolbar Z-order & input cutouts while drawing, and prevented magnifier capture self-recursion. / 修复 `GpuCompositor` 适配器与透明表面检测问题，为 VMware SVGA3D 等无 Vulkan 环境增加 `XPutImage` ARGB 软渲染兜底，加入 X11 合成器缺失诊断、绘制态工具条挖空置顶及放大镜防自采掩码。

## [v0.3.4] - 2026-12-09

### Fixed / 修复
- **Linux / Unix Clippy Compatibility / Linux 与 Unix 平台 CI 编译修复**: Removed the unused `ZoomMode` import in `src-tauri/src/engine/cross_platform.rs` (which broke Linux `cargo clippy --all-targets -- -D warnings`) and simplified the Unix single-instance listener loop in `src-tauri/src/single_instance.rs`. / 移除 `src-tauri/src/engine/cross_platform.rs` 中未使用的 `ZoomMode` 导入（修复 Linux 平台严格 `clippy -D warnings` 编译失败），并精简 `src-tauri/src/single_instance.rs` 的 Unix 单实例监听循环。

## [v0.3.3] - 2026-12-09

### Added / 新增
- **Laser Pointer & Number Badge Tools / 激光笔与序号气泡工具**:
  - Added **Laser Pointer** (`8`) with a 1.4s auto-fading 3-layer glow trail across Windows D2D and cross-platform `tiny-skia` compositors without polluting the undo stack. / 新增**激光笔**工具（快捷键 `8`），支持 Windows D2D 与跨平台 `tiny-skia` 合成器的 1.4 秒自动消散三层辉光轨迹，且不占用撤销历史。
  - Added **Number Badge** (`9`) for sequential ①②③ markers with automatic counter sync across undo/redo/clear. / 新增**序号气泡**工具（快捷键 `9`），支持连续编号标注（①②③）并在撤销/重做/清空时自动同步计数。

### Improved / 优化
- **Zero-Copy Single-Window Capture / 零拷贝单窗口采集**: Upgraded Windows `LiveShareMode::Window` to borderless 60fps `WgcWindowCapturer` (`Windows.Graphics.Capture`) with automatic fallback to background `AsyncWindowCapturer` (`PrintWindow`), and unified macOS / Linux X11 live-output size adaptation and minimize-to-bottom recovery. / 将 Windows 单窗口直播采集升级为 60fps 无黄框零拷贝 `WgcWindowCapturer`，保留 `AsyncWindowCapturer` 自动回退；同步完善 macOS 与 Linux X11 直播窗口的源尺寸自适应与最小化防断流机制。
- **GPU & Config Performance / 渲染与配置性能**: Reused persistent D2D solid brushes, added `FreehandGeometryCache` for Bezier stroke geometry & highlighter bounding boxes, and introduced debounced async background `ConfigSaver` (`400ms`) with shutdown flush. / 复用持久 D2D 纯色画刷并引入 `FreehandGeometryCache` 缓存手绘贝塞尔几何体与荧光笔包围盒；配置保存改为 400ms 防抖异步后台写入并在退出时同步刷盘。
- **Toolbar & Dark Mode UI / 工具条高度与黑夜模式对比度**: Unified collapsed and horizontal expanded toolbar heights (`42px` capsule / `62px` window) and fixed invalid Tailwind `/12` opacity classes so dark-mode magnifier controls display clearly. / 统一工具条收起与展开状态高度（`42px` 胶囊 / `62px` 窗口），并修复无效的 Tailwind `/12` 透明类名以提升黑夜模式下放大镜区域对比度。
- **CI & Docs / 工程规范与文档**: Added `cargo clippy --all-targets -- -D warnings` to CI and synchronized `README.md` / `README.zh-CN.md`. / 在 CI 中加入严格 `cargo clippy` 检查并同步更新中英文 README。

### Fixed / 修复
- **Windows Native Icons / Windows 任务管理器与托盘图标**: Bypassed `tao`/`tray-icon` 1bpp `and_mask` icon corruption via native `LoadImageW`/`CreateIconFromResourceEx` icons for `SpotInk Toolbar`, Settings, `LiveOutputWindow`, `OverlayWindow`, and the system tray. / 绕过 `tao`/`tray-icon` 的 1bpp 掩码损坏问题，修复任务管理器子进程与系统托盘图标撕裂。

## [v0.3.2] - 2026-12-09

### Added / 新增
- **EN**: Enforced strict single-instance execution on Windows (`CreateMutexW` + `WM_APP_SHOW_EXISTING`) and macOS/Linux (Unix socket lock), automatically revealing the existing toolbar on relaunch.
- **中文**：新增全平台严格单实例运行守卫（Windows 采用 `CreateMutexW` + `WM_APP_SHOW_EXISTING` 唤醒，macOS/Linux 采用 Unix Socket 锁），重复双击图标时不再多开进程，直接唤醒已有工具条。
- **EN**: Added a quick capture-mode toggle (`动态` / `录屏`) inside the toolbar magnifier drawer and a clearer 2-card scenario comparison in Settings (`实时动态（推荐）` vs `录屏兼容（静态快照）`).
- **中文**：在工具条放大镜抽屉内新增采集模式快捷切换（`动态` / `录屏`），并在设置中心改版为「实时动态（推荐）」与「录屏兼容（静态快照）」双卡片场景说明，一目了然区分直接录屏与窗口合成采集场景。

### Changed / 变更
- **EN**: Changed magnifier (`LocalLens`) default behavior to follow the mouse cursor (`zoom_locked = false`), while keeping automatic lock-on-drawing-entry and manual pin toggle.
- **中文**：将局部放大镜默认行为调整为**跟随鼠标**（`zoom_locked = false`），进入标注时仍自动固定以便精准落笔，也可随时切换固定。

### Fixed / 修复
- **EN**: Auto-adapted `LiveOutputWindow` client size and aspect ratio when the bound application window or shared region resizes, and converted minimize requests (`SC_MINIMIZE`) into `HWND_BOTTOM` placement with external-minimize recovery so OBS / Douyin Window Capture never freezes.
- **中文**：修复绑定软件或共享区域改尺寸后直播共享窗口不自适应的问题，并将最小化请求转为无抢焦置底（`HWND_BOTTOM`）与外部最小化自动恢复，防止 OBS / 抖音窗口采集断流停帧。
- **EN**: Eliminated `AppHangXProcB1` cross-process hangs during live window sharing by offloading `PrintWindow` onto a dedicated background worker thread (`AsyncWindowCapturer`), skipping hung windows (`IsHungAppWindow`), making cross-thread `SetWindowPos` asynchronous (`SWP_ASYNCWINDOWPOS`), and bounding Z-order loops / throttling rapid resizes.
- **中文**：彻底解决直播共享窗口时的跨进程无响应退出（`AppHangXProcB1`）：将 `PrintWindow` 抓帧拆离至独立后台线程 `AsyncWindowCapturer`，自动跳过无响应窗口，跨线程 Z-Order 调整改为 `SWP_ASYNCWINDOWPOS`，并加固 `LiveOutputWindow` 遍历上限与高频节流。
- **EN**: Upgraded Windows GPU real-time magnifier capture to zero-copy `Windows.Graphics.Capture` (`SetIsCursorCaptureEnabled(false)` + `SetIsBorderRequired(false)`) with DXGI + D2D crosshair fallback, eliminating overlapping double cursors in follow, fixed, and drawing modes.
- **中文**：升级 Windows GPU 实时放大采集引擎为无光标、无边框的 `Windows.Graphics.Capture`（`SetIsCursorCaptureEnabled(false)` + `SetIsBorderRequired(false)`，旧版系统自动回退至 DXGI + Direct2D 矢量准星），根除跟随、固定与标注模式下的双鼠标重叠问题。

## [v0.3.1] - 2026-12-09

### Changed / 变更
- **EN**: Redesigned the magnifier into a unified **floating magnifier viewport** (`RoundedRect` free-aspect default with `Circle` toggle): opens fixed at the cursor with smooth `1.0x ↔ target` scale/fade animation, supports solid-glass drag/8-edge resize/direct-wheel zoom in browse mode, optional cursor-follow mode, state-tinted border, and transient DirectWrite magnification badge.
- **中文**：重构放大镜为统一的**局部浮动放大视窗**（默认自由宽高圆角矩形、支持切换圆形）：开启时在光标处以 `1.0x ↔ 目标倍率` 平滑弹出并默认固定，浏览态支持实体玻璃拖拽移位、四边四角缩放与直接滚轮调倍率，支持按需切换跟随光标，配备状态色细边框与瞬态角标倍率提示。
- **EN**: Improved **Magnifier + Annotation** synergy and unified anti-misclick exit policy: entering drawing auto-locks follow mode, strokes inside the lens scale cleanly by zoom factor into 1x desktop coordinates, dragging lens borders/top grip adjusts the viewport mid-drawing, and right-click / `Esc` no longer exit drawing or close the magnifier (toggle exclusively via hotkeys or toolbar buttons).
- **中文**：打通**放大镜 × 标注**双向协同并统一防误触退出策略：进入标注自动固定跟随视窗，镜内笔触按倍率细化并映射回 1x 坐标，标注态拖拽镜框边角/顶部微把手可随时调整视窗；全局统一右键与 `Esc` 不退出标注也不关闭放大视窗，仅通过对应组合键或工具条按钮开关。
- **EN**: Rebuilt the floating toolbar into a **single-row left-anchored capsule** with zero-flicker rightward expand / leftward retract animations, automatic monitor-edge clamping, and dynamic custom hotkey tooltips across the toolbar and Settings.
- **中文**：重做悬浮工具条为**单行左端锚定胶囊**，展开前先原子扩容（靠屏边自动避让防溢出）并配合零闪烁阻尼向右展开/向左收回动效；工具条与设置页提示文案同步动态展示自定义快捷键。

### Improved / 优化
- **EN**: Added self-induced dirty-rect suppression for `LiveOutputWindow` under DXGI desktop duplication, capped `PrintWindow` capture at 30fps, and trimmed idle GPU memory (`IDXGIDevice3::Trim`).
- **中文**：新增 DXGI 桌面采集对直播输出窗自身脏区的过滤防回环，将单窗 `PrintWindow` 采集稳定限制在 30fps，并在闲置时自动调用 `IDXGIDevice3::Trim` 释放 GPU 显存。

### CI / 发版流水线
- **EN**: Updated `.github/workflows/release.yml` to extract the matching version section from `CHANGELOG.md` and prepend it to the GitHub Release body.
- **中文**：修复 `.github/workflows/release.yml` 发版流程，自动从 `CHANGELOG.md` 提取对应版本更新日志并展示在 GitHub Release 正文中。

## [v0.3.0] - 2026-12-08

### Added / 新增
- **EN**: Added full **macOS 12.3+** (Apple Silicon `aarch64` & Intel `x86_64` `.dmg`) and **Linux x86_64** (`.AppImage`, `.deb`, `.rpm`) native support and multi-OS release packaging.
- **中文**：正式新增 **macOS 12.3+**（Apple Silicon `aarch64` 与 Intel `x86_64` 独立 `.dmg`）与 **Linux x86_64**（`.AppImage` / `.deb` / `.rpm`）完整原生引擎支持及三端自动化发版构建。
- **EN**: Added shared cross-platform 4-layer GPU compositor (`src-tauri/src/engine/gpu_compositor/`, `wgpu` Metal/Vulkan + `tiny-skia` vector layer cache + `png` + `arboard` clipboard) alongside `icon.icns` and macOS `Info.plist` (`LSUIElement` menu-bar-only mode).
- **中文**：新增跨平台共享 `wgpu` 4 层 GPU 合成器（Metal / Vulkan + `tiny-skia` 矢量缓存层 + 跨平台 PNG 与系统剪贴板写入），补全苹果 `icon.icns` 图标集与纯菜单栏常驻模式配置 `Info.plist`。
- **EN**: Added macOS native backend (`AppKit` non-activating `NSPanel`, 60fps `ScreenCaptureKit` excluding self PID, `CGEventTap` global hotkeys/`Cmd` binding/wheel hook, hollow `RegionFrame`, `LiveOutput`, and TCC permission status checks + Settings onboarding banner).
- **中文**：实现 macOS 原生后端（非激活 `NSPanel` 全屏悬浮、排除自身防套娃的 60fps `ScreenCaptureKit` 采集与单窗绑定、`CGEventTap` 全局热键与 `Cmd` 自定义、镂空画框、直播输出窗及「屏幕录制 / 辅助功能」权限引导横幅）。
- **EN**: Added Linux native backend with 100% X11 parity (`XShape` click-through & hollow region frame, `XShm` display capture, `XComposite` single-window capture, `XGrabKey` conflict detection, `XInput2` wheel hook) and compositor-aware Wayland adaptation (`GNOME`, `KDE`, `Hyprland`, `Sway`).
- **中文**：实现 Linux 原生后端：X11 会话下 100% 功能对等（`XShape` 穿透与镂空框、`XShm` 采集、`XComposite` 单窗绑定、`XGrabKey` 冲突检测、`XInput2` 全局滚轮），并对 Wayland 会话提供合成器探测、能力边界提示与兼容截屏支持。

## [v0.2.0] - 2026-12-08

### Changed / 变更
- **EN**: Renamed the project from `BMVP Marker` to **SpotInk** (`SpotInk · 划重点`, `spotink.exe`, identifier `com.bytemvp.spotink`, config/screenshot dirs under `SpotInk`) and updated the repository links to `bytemvp/spot-ink`.
- **中文**：正式更名为 **SpotInk · 划重点**（可执行文件更新为 `spotink.exe`，应用标识为 `com.bytemvp.spotink`，配置与截图目录迁移至 `SpotInk`），同步将仓库链接切换为 `bytemvp/spot-ink`。
- **EN**: Removed all third-party trademark references across UI copy, code comments, CI workflows, and docs.
- **中文**：全仓清理界面、注释、构建脚本及文档中的第三方品牌名称表述，改为中性的「自定义区域画框」。

### Fixed / 修复
- **EN**: Allowed the Live Share output window to minimize normally to the taskbar (skipping swapchain presents while iconic) while retaining manual send-to-bottom.
- **中文**：允许「SpotInk 直播共享输出」窗口正常最小化到任务栏（最小化期间自动跳过画面呈现），并保留手动置底按钮。
- **EN**: Aligned both Local Lens and Fullscreen Zoom annotation interactions with Spotlight behavior (default click-through, manual drawing toggle, steady viewport while dragging without permanent auto-lock, and single right-click / `Esc` exit back to click-through without closing zoom).
- **中文**：将「局部放大镜」与「全屏缩放」下的标注交互统一对齐聚光灯逻辑（开启默认穿透、手动切入绘制态、拖拽画笔不自动锁死视口、右键/`Esc` 一步退回穿透且保留放大效果）。
- **EN**: Widened default Settings window to `860×680` (`minWidth: 780`) with non-wrapping header controls and removed `M1–M4` development milestone notices.
- **中文**：加宽设置中心默认尺寸至 `860×680`（最小 `780×560`）并防止顶部按钮折行，清理界面中残留的 `M1–M4` 阶段提示文案。
- **EN**: Fixed blank white desktop shortcut icons after installation caused by relative `+4` jumps crossing the multi-instruction `SetLnkAppUserModelId` macro in `src-tauri/windows/hooks.nsi`; switched to `LogicLib` `${If} ${FileExists}`, deployed a versioned standalone `app-icon-${VERSION}.ico` for shortcuts and registry `DisplayIcon`, and triggered `SHChangeNotify` on install/uninstall to flush Windows Shell icon caches.
- **中文**：修复 `src-tauri/windows/hooks.nsi` 中 `IfFileExists ... 0 +4` 相对跳转越过 `SetLnkAppUserModelId` 多指令宏导致的安装后桌面快捷方式白图标问题；改用 `LogicLib` 的 `${If} ${FileExists}` 条件判断，释放独立版本化图标 `app-icon-${VERSION}.ico` 并更新桌面/开始菜单快捷方式及注册表 `DisplayIcon`，安装与卸载后调用 `SHChangeNotify` 刷新 Windows Shell 图标缓存。

### Docs / 文档
- **EN**: Added bilingual release changelog [CHANGELOG.md](./CHANGELOG.md), made English [README.md](./README.md) the default repository landing page, and moved the Chinese documentation to [README.zh-CN.md](./README.zh-CN.md).
- **中文**：新增中英双语更新日志 [CHANGELOG.md](./CHANGELOG.md)，将默认首页 [README.md](./README.md) 设为英文版并将中文说明迁移至 [README.zh-CN.md](./README.zh-CN.md)。

## [v0.1.5] - 2026-12-01

### Changed / 变更
- **EN**: Redesigned a minimalist app icon featuring a 45° crisp white marker and coral-orange highlight stroke on a deep charcoal-navy tile (removing noisy decorative layers), updating `src-tauri/icons/icon.svg`, `public/favicon.svg`, PNG assets, and the 7-layer hybrid `icon.ico`.
- **中文**：重新设计极简「45° 纯白马克笔 + 珊瑚橙红高亮笔迹」应用图标（移除繁杂装饰元素），同步更新 `src-tauri/icons/icon.svg`、`public/favicon.svg` 与 7 层混合编码 `icon.ico`。

## [v0.1.4] - 2026-12-01

### Fixed / 修复
- **EN**: Removed `DWMNCRP_DISABLED` from the transparent toolbar window to eliminate the black rectangular artifact when opening Settings; increased toolbar outer (`rounded-xl`) and inner button (`rounded-lg`) corner radii.
- **中文**：移除悬浮工具条透明窗口的 `DWMNCRP_DISABLED` 设置，解决打开设置中心时工具条外圈出现矩形黑框的问题；增大工具条外框圆角（`rounded-xl`）与按钮圆角（`rounded-lg`）。
- **EN**: Upgraded `icon.ico` to Microsoft's standard hybrid format (uncompressed 32-bit BGRA DIB for `16–128px`, PNG for `256px`), configured NSIS `installerIcon` / `uninstallerIcon` / `installerHooks`, and added icon dependency tracking in `src-tauri/build.rs`.
- **中文**：将 `icon.ico` 升级为微软标准混合编码（`16–128px` 未压缩 32-bit BGRA DIB + `256px` PNG），补齐 NSIS `installerIcon` / `uninstallerIcon` / `installerHooks` 与 `build.rs` 图标依赖监听。

## [v0.1.3] - 2026-12-01

### Added / 新增
- **EN**: Added a global Light / Dark theme toggle in Settings header, syncing the floating toolbar, Settings UI, native Win32 titlebar (`DWMWA_USE_IMMERSIVE_DARK_MODE`), and persistent config.
- **中文**：设置中心右上角新增「白天 / 黑夜」全局主题一键切换按钮（同步悬浮工具条、设置页全组件及 Windows 原生标题栏深浅色，并持久化到本地配置）。

### Improved / 优化
- **EN**: Removed toolbar outer shadow halo and backdrop blur, tightened transparent HWND margins, and adopted 100% opaque high-contrast surfaces with sharp 1px borders.
- **中文**：移除悬浮工具条外圈扩散阴影与模糊，收紧透明窗口边距并改用 100% 不透明实底 + 高对比 1px 实线描边。

## [v0.1.2] - 2026-12-01

### Changed / 变更
- **EN**: Redesigned crisp multi-resolution high-DPI app icons (`16–256px` ICO, PNG, and SVG) wired into windows, system tray, and frontend favicon.
- **中文**：重绘多分辨率高 DPI 应用图标（16–256px ICO、PNG 与 SVG），并同步接入窗口、托盘与前端 favicon。

## [v0.1.1] - 2026-12-01

### Changed / 变更
- **EN**: Unified all package, config, and documentation identifiers from `bmvp-maker` to `bmvp-marker`; added `README.md`, `LICENSE` (MIT), and `AGENTS.md`.
- **中文**：统一项目内所有包名、配置与文档标识从 `bmvp-maker` 规范为 `bmvp-marker`；新增 `README.md`、`LICENSE`（MIT）与 `AGENTS.md`。

## [v0.1.0] - 2026-12-01

### Added / 新增
- **EN**: Initial complete M1–M4 release of BMVP Marker:
  - **M1**: Direct2D/D3D11 fullscreen transparent annotation overlay (pen, highlighter, line, arrow, rect, ellipse, object eraser, `Shift` constraints, undo/redo, and genuine click-through).
  - **M2**: Single-window 60fps DXGI GPU sub-pixel zoom (local lens / fullscreen smooth zoom / freeze / cursor & box-selected spotlight).
  - **M3**: Custom region capture frame, single-window binding, opaque live composite output window (`DXGI_SWAP_EFFECT_FLIP_DISCARD`), and one-click annotated screenshot (`CF_DIB` + WIC PNG).
  - **M4**: Persistent JSON configuration, Windows startup toggle, 14 customizable global hotkeys with conflict detection, and GitHub Actions CI/Release workflows.
- **中文**：BMVP Marker M1–M4 首个完整发行版：
  - **M1**：Direct2D/D3D11 全屏透明标注叠加层（画笔、荧光笔、直线、箭头、矩形、椭圆、橡皮擦、Shift 约束、撤销/重做与真鼠标穿透）。
  - **M2**：DXGI Desktop Duplication 60fps 单窗丝滑缩放（局部放大镜 / 全屏平滑缩放 / 画面定格 / 聚光灯聚焦与框选）。
  - **M3**：自定义区域画框与单应用窗口绑定直播共享输出窗、一键带标注截图（同步剪贴板与图片目录）。
  - **M4**：JSON 本地配置持久化、Windows 开机自启、14 项全局快捷键自定义及冲突检测、GitHub Actions CI/Release 自动构建工作流。
