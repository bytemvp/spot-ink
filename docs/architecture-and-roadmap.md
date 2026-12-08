# 屏幕标注与直播共享工具 — 技术架构与开发路线图

## 1. 项目定位与需求对齐总览

### 1.1 产品愿景

打造一款面向 Windows 10/11 直播讲师、技术主播与软件演示者的**轻量级实时屏幕标注、放大、聚焦与直播共享工具**。产品提供直观的屏幕区域画框与涂鸦交互体验，深度适配 **OBS Studio** 与 **抖音直播伴侣**，在极低 CPU/GPU 占用下实现“主播可见控制面板、观众只看纯净演示画面”的专业级直播效果。

### 1.2 核心需求决策矩阵

| 维度 | 最终选型与设计决策 |
| :--- | :--- |
| **运行平台** | Windows 10 / 11 专属（启用 Per-Monitor DPI V2，原生对接 Win32 / D3D11 / WGC） |
| **直播共享集成** | **双模式输出**：<br>① **桌面透明叠加层模式**：适配 OBS / 抖音直播伴侣「显示器采集」，悬浮工具栏默认开启 `WDA_EXCLUDEFROMCAPTURE` 防入镜；<br>② **专属「直播共享画框 / 合成输出窗口」模式**：支持可拖拽缩放的区域画框（内置 16:9 横屏 / 9:16 抖音竖屏 / 自由比例）或单应用窗口绑定，输出干净合成窗口供 OBS / 抖音直播伴侣「窗口采集」，彻底隔离桌面隐私。 |
| **产品边界** | 专注标注、放大、聚焦、直播共享合成 + **一键带标注截图**（不内置视频编码录屏，避免抢占直播编码资源）。 |
| **技术栈** | **Rust 原生底层引擎**（`windows-rs` + Win32 + Direct3D 11 + Direct2D + DirectComposition + Windows.Graphics.Capture） + **Tauri v2 Web 前端**（React + TypeScript + Tailwind CSS 深色磨砂 UI）。 |
| **放大功能** | **实时动态 60fps 放大**（支持「局部跟随放大镜」与「全屏平滑缩放」两种形态） + **一键定格（Freeze）开关**。 |
| **聚焦功能** | **聚光灯（Spotlight）双模式**：跟随鼠标 + 固定框选；支持圆形/矩形切换、压暗遮罩透明度与边缘羽化可调、滚轮调大小、亮区内可直接叠加标注。 |
| **标注工具箱** | 自由画笔、荧光笔（半透明高亮）、直线、箭头、矩形框、圆形/椭圆框 + 颜色/线宽选择、橡皮擦、撤销/重做、一键清屏。 |
| **绘制/穿透切换** | **双态切换且默认保留标注**：切回鼠标指针即可穿透操作底层软件，已绘制标注保留在屏，按独立清屏键或橡皮擦清除（设置中可选「切回穿透时自动清屏」）。 |
| **多显示器与高 DPI** | 多屏高 DPI 混合缩放适配（100%/150%/200% 不偏移）+ 单目标屏独立绑定一键切换；悬浮工具栏与直播输出窗口可自由拖放至副屏。 |

---

## 2. 总体系统架构

本软件采用**“控制面 Web 化、渲染面原生化”**的分离架构：高频鼠标采集（125Hz–1000Hz）、60fps GPU 纹理采集与矢量合成完全驻留在 Rust 原生线程中完成，绝不经过 Tauri WebView IPC，从而保证零拖影、零输入延迟与极低功耗。

### 2.1 系统架构图

```mermaid
flowchart TD
    subgraph UI["Tauri v2 前端交互层 (React + TS + Tailwind)"]
        Toolbar["悬浮工具条 (防入镜 / 不抢焦点)"]
        ControlCenter["控制中心与设置面板 (快捷键 / 外观 / 直播模式)"]
        RegionBar["区域画框控制条 (16:9 / 9:16 / 绑定窗口)"]
        Tray["系统托盘菜单"]
    end

    subgraph Bridge["Rust Core & 状态桥接层"]
        AppState["全局同步状态机 (AppState / Atomic + RwLock)"]
        IPC["Tauri Commands & Events (低频状态同步)"]
    end

    subgraph Engine["Rust 原生 Windows 引擎 (独立高优线程)"]
        MonitorMgr["MonitorManager (HMONITOR / DPI V2)"]
        HotkeyMgr["HotkeyManager (全局快捷键 / 鼠标滚轮钩子)"]
        CaptureEng["CaptureEngine (WGC ID3D11Texture2D / 区域与单窗)"]
        AnnoEng["AnnotationEngine (归一化矢量图元 / 撤销栈)"]
        EffectPipe["EffectPipeline (D3D11 + Direct2D + DirectComposition)"]
        Screenshot["ScreenshotService (WIC / PNG 剪贴板与保存)"]
        WinOrch["WindowOrchestrator (Win32 窗口编排)"]
    end

    subgraph WindowsRoles["四大原生窗口角色"]
        W_Overlay["OverlayWindow (目标屏全屏透明叠加层)"]
        W_Toolbar["ToolbarWindow (Tauri 悬浮条 + WDA_EXCLUDEFROMCAPTURE)"]
        W_Frame["RegionFrameWindow (区域虚线画框 + WDA_EXCLUDEFROMCAPTURE)"]
        W_Output["LiveOutputWindow (无边框 D3D11 合成输出窗)"]
    end

    subgraph LiveApps["外部直播软件"]
        OBS_Mon["OBS / 抖音直播伴侣: 显示器采集"]
        OBS_Win["OBS / 抖音直播伴侣: 窗口采集"]
    end

    Toolbar <--> IPC
    ControlCenter <--> IPC
    RegionBar <--> IPC
    Tray <--> IPC
    IPC <--> AppState

    AppState --> WinOrch
    AppState --> AnnoEng
    AppState --> EffectPipe
    HotkeyMgr --> AppState
    MonitorMgr --> WinOrch
    MonitorMgr --> CaptureEng

    CaptureEng --> EffectPipe
    AnnoEng --> EffectPipe
    EffectPipe --> Screenshot
    EffectPipe --> W_Overlay
    EffectPipe --> W_Output

    WinOrch --> W_Overlay
    WinOrch --> W_Toolbar
    WinOrch --> W_Frame
    WinOrch --> W_Output

    W_Overlay -.->|"模式 1: 叠加画面"| OBS_Mon
    W_Output -->|"模式 2: 纯净合成流"| OBS_Win
```

### 2.2 核心模块职责说明

| 模块 | 核心职责 |
| :--- | :--- |
| **`MonitorManager`** | 枚举物理显示器 `HMONITOR`、实时监听 `WM_DISPLAYCHANGE` 与 `WM_DPICHANGED`，维护物理像素矩形与当前 DPI 缩放因子，支持一键切换目标演示屏幕。 |
| **`WindowOrchestrator`** | 统一管理四大窗口的生命周期、Z-Order（`HWND_TOPMOST`）、鼠标穿透标记（`WS_EX_TRANSPARENT`）、无焦点激活（`WS_EX_NOACTIVATE`）与防截屏标记（`SetWindowDisplayAffinity`）。 |
| **`CaptureEngine`** | 基于 `Windows.Graphics.Capture`（WGC）以零拷贝方式将桌面显示器或指定 `HWND` 窗口捕获为 `ID3D11Texture2D`；维护“定格帧（Freeze Snapshot）”缓存纹理。 |
| **`AnnotationEngine`** | 管理所有矢量图元（自由画笔、荧光笔、直线、箭头、矩形、椭圆）、撤销/重做命令栈、点位平滑（Catmull-Rom / 贝塞尔拟合）以及基于几何距离的橡皮擦命中检测。 |
| **`EffectPipeline`** | 共享同一个 `ID3D11Device` 与 `ID2D1DeviceContext`，执行统一 4 层 GPU 合成管线，并分别向 `OverlayWindow`（DirectComposition 透明交换链）或 `LiveOutputWindow`（Flip-Model 不透明交换链）输出。 |
| **`HotkeyManager`** | 注册全局热键（`RegisterHotKey`）并在绘制/放大/聚焦激活期间挂载轻量级低级钩子或窗口消息捕获，支持滚轮动态调参（倍率、线宽、聚光灯半径）与 `Shift` 正几何约束。 |
| **`ScreenshotService`** | 直接从 GPU 合成管线提取包含底层画面 + 放大/聚焦特效 + 矢量标注的 `ID3D11Texture2D`，通过 WIC 异步编码为 PNG 写入本地目录或系统剪贴板。 |

---

## 3. 渲染管线与核心功能设计

### 3.1 统一 4 层 GPU 合成管线

无论是桌面透明叠加还是合成窗口输出，渲染管线在概念上统一划分为以下 4 层，自底向上合成：

1. **Layer 0 — 底层画面纹理层（仅在“放大模式”或“模式 2 合成输出”启用）**
   - 实时采集源：WGC 最新到达的 `ID3D11Texture2D`（经由区域裁切或窗口客户区映射）。
   - 定格状态：开启“一键定格（Freeze）”时停止更新 Layer 0 纹理，冻结当前帧用于精细讲解与标注，解除定格立即恢复 60fps 实时更新。
2. **Layer 1 — 放大特效层（D3D11 Pixel Shader）**
   - **全屏平滑缩放**：以当前焦点（鼠标位置或锁定中心）计算 UV 仿射变换矩阵，实现 1.2x ~ 8.0x 平滑阻尼缩放；提供双线性/Lanczos 锐化采样，确保文字代码放大后依然锐利。
   - **局部跟随放大镜**：在鼠标坐标周围渲染圆形或圆角矩形放大镜视口，带细微高光边框与投影，视口内部采样放大倍率可独立滚动调节，视口外部保持 1:1 原画面。
3. **Layer 2 — 聚光灯（Spotlight）遮罩层（D3D11 SDF Shader）**
   - 使用有向距离场（SDF）在单次全屏 Pass 中绘制圆形或矩形高亮窗口。
   - 亮区外围覆盖可调透明度（默认 65%）的深色压暗遮罩，亮区边缘支持可调羽化半径（Softness）。
   - **双模式坐标**：跟随模式实时绑定物理鼠标坐标；锁定模式固定在用户框选的矩形/圆形边界内，并允许在其上方叠加标注（Layer 3 在 Layer 2 之上）。
4. **Layer 3 — 矢量标注层（Direct2D 硬件加速抗锯齿）**
   - **自由画笔**：采集鼠标点序列后进行最小距离抽稀 + 二次贝塞尔平滑插值，消除锯齿感。
   - **荧光笔**：使用较低透明度（如 Alpha 0.35–0.45）与圆头/方头宽笔刷渲染，支持连续重叠不额外变暗（通过独立离屏 `ID2D1Bitmap` 图层叠加后按统一透明度合成）。
   - **直线 / 箭头**：端点支持箭头三角形几何体自动对齐方向；按住 `Shift` 自动吸附 0°/45°/90°。
   - **矩形框 / 圆形（椭圆）框**：支持拖拽即时预览；按住 `Shift` 锁定为正方形或正圆。
   - **橡皮擦**：支持“对象擦除”（点击或划过某条图元整体删除，触发一次撤销记录）与一键清屏。

### 3.2 归一化坐标与双模式映射

为保证同一套标注在**不同 DPI 主屏叠加层**、**16:9 / 9:16 合成输出窗**以及**高分截图**中完全对齐，所有图元的控制点均存储相对于当前逻辑画布的**归一化坐标** `NormPoint { x: f32, y: f32 }`（范围 `0.0 ~ 1.0`）：

- **模式 1（显示器叠加）**：归一化坐标映射到目标 `HMONITOR` 的物理像素边界 `(monitor_width, monitor_height)`。
- **模式 2（区域画框 / 单窗合成输出）**：
  - 区域画框模式下，标注直接对齐取景框内部坐标 `(frame_x, frame_y, frame_w, frame_h)`；
  - 单窗口绑定模式下，标注归一化对齐目标窗口客户区矩形，当目标窗口移动时，标注可跟随窗口保持相对位置不漂移。

### 3.3 交互状态机（穿透 vs 绘制 vs 框选）

| 当前状态 | `OverlayWindow` 样式 | 鼠标行为 | 触发转换 |
| :--- | :--- | :--- | :--- |
| **`ClickThrough`（穿透态）** | `WS_EX_TRANSPARENT` + `WS_EX_LAYERED` | 鼠标与滚轮完全穿透至 PPT / IDE / 浏览器；屏幕上已有标注默认保留可见 | 按绘制开关热键 / 点击工具栏画笔按钮 -> 进入 `Drawing` |
| **`Drawing`（绘制态）** | 移除 `WS_EX_TRANSPARENT` | 拦截左键拖拽绘制当前选中图元；右键单击快速切换回穿透或取消当前笔划；`Ctrl+Z` 撤销 | 切回“鼠标指针”按钮 / 按穿透切换热键 -> 返回 `ClickThrough`（若开启“切回自动清屏”则同时清空） |
| **`SpotlightSelect`（聚焦框选态）** | 移除 `WS_EX_TRANSPARENT` | 拖拽拉出固定圆形/矩形聚光灯区域；松手后进入锁定聚焦并自动切回可用状态 | 完成框选或按 `Esc` 取消 |

### 3.4 直播共享双模式工作流

- **模式 1：桌面透明叠加层模式（极简零开销）**
  - 主播在 OBS / 抖音直播伴侣中添加「显示器采集」。
  - `OverlayWindow` 覆盖目标显示器呈现标注与聚焦，**不设置**防截屏排除（让观众看到）。
  - `ToolbarWindow` 默认启用 `WDA_EXCLUDEFROMCAPTURE`，主播自己可以随时切换工具、调色，但直播间画面干干净净，毫无遮挡。
- **模式 2：专属直播共享画框 / 合成输出模式（防隐私泄露 + 竖屏直出）**
  - 主播在控制中心选择「区域画框」（拖拽虚线框，支持一键切换 **16:9 横屏** / **9:16 抖音竖屏** / **自由比例**）或「单应用窗口绑定」。
  - `RegionFrameWindow`、`ToolbarWindow`、`OverlayWindow` 全部开启 `WDA_EXCLUDEFROMCAPTURE`（若需在原屏幕同时看到虚线框和标注，仅由 `LiveOutputWindow` 作为纯净接收端）。
  - `CaptureEngine` 抓取源画面，经由 `EffectPipeline` 叠加标注、放大、聚光灯后，以标准分辨率（如 `1920x1080` 或 `1080x1920`）实时渲染至 `LiveOutputWindow`。
  - 主播在 OBS / 抖音直播伴侣中添加「窗口采集」选中 `LiveOutputWindow` 即可开播，桌面弹幕软件、微信弹窗、桌面图标全部不会进入直播间。

---

## 4. Windows 与直播软件核心技术防坑方案

### 4.1 防无限递归自捕获（Hall-of-Mirrors）

屏幕放大功能需要“捕获屏幕 -> 放大 -> 渲染回屏幕”，如果放大窗口自己又被捕获，就会产生无限套娃镜像闪烁。针对两种模式采取不同隔离策略：

1. **模式 2（合成输出窗口）**：
   - `CaptureEngine` 采集源为桌面或目标窗口；`RegionFrameWindow`、`ToolbarWindow` 与 `OverlayWindow` 均设置 `SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)`，WGC 底层自动将其从采集帧中剔除。
   - `LiveOutputWindow` **不设**防捕获（以便 OBS/抖音窗口采集），且只建议放在副屏或取景框之外；即便意外重叠，也可在 WGC 仅采集目标应用窗口时从根本上杜绝递归。
2. **模式 1（显示器叠加 + 实时放大）**：
   - 若直接用 `WDA_EXCLUDEFROMCAPTURE` 隐藏放大图层，会导致 OBS 的「显示器采集」也看不到放大效果。
   - **解决方案**：在模式 1 开启实时动态放大时，优先采用 Windows 原生 **`Magnification API`（`MagSetWindowFilterList` 仅排除本软件自身的工具栏与叠加窗口，同时对外部桌面采集可见）**，或提供“一键定格后放大”路径，彻底避免 WGC 读回自身导致的递归镜像。

### 4.2 悬浮工具栏与画布不抢占焦点

直播讲解 PPT 全屏播放、游戏或软件菜单时，一旦点击工具栏导致原窗口失焦，PPT 下拉菜单或全屏模式可能自动退出：

- `ToolbarWindow` 创建时附加 `WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW`。
- 在 Win32 子类化窗口过程中拦截 `WM_MOUSEACTIVATE` 并直接返回 `MA_NOACTIVATE`（3），确保点击换色、换工具时焦点始终停留在底层演示软件上。
- `ControlCenter`（快捷键设置等需键盘输入的面板）作为独立按需打开的常规窗口，允许正常获取焦点输入。

### 4.3 OBS / 抖音直播伴侣「窗口采集」防黑屏与防停帧

- **SwapChain 格式兼容**：`LiveOutputWindow` 使用不透明 D3D11 SwapChain（`DXGI_FORMAT_B8G8R8A8_UNORM` + `DXGI_SWAP_EFFECT_FLIP_DISCARD`），兼顾 OBS 的 WGC 采集模式与老版本抖音直播伴侣的兼容采集模式，避免透明窗口在部分采集器中变黑或绿屏。
- **严禁最小化停帧**：Windows 窗口在 `SW_MINIMIZE` 后会停止合成提交，导致直播间画面卡死。若主播为单屏用户，提供**“置于底层 / 缩微角落预览（保持 1x1 或非最小化活动状态）”**以及系统托盘快捷切换，绝不调用最小化隐藏 `LiveOutputWindow`。

### 4.4 多显示器 Per-Monitor DPI V2 适配

- 在应用程序 Manifest 中强制声明 `<dpiAwareness>PerMonitorV2</dpiAwareness>`。
- 避免创建一个跨越所有显示器的巨型透明窗口（不仅导致混合 DPI 缩放坐标错位，还会让显存按虚拟包围盒暴增）。始终按选中的单一 `HMONITOR` 物理像素边界精确创建与调整 `OverlayWindow`。

---

## 5. 推荐代码目录结构（Tauri v2 + Rust Workspace）

```text
spotink/
├── docs/
│   └── architecture-and-roadmap.md      # 本架构与路线图文档
├── package.json
├── tsconfig.json
├── tailwind.config.ts
├── vite.config.ts
├── src/                                 # React + TypeScript + Tailwind 前端
│   ├── main.tsx
│   ├── windows/
│   │   ├── toolbar/                     # 悬浮工具条窗口 (无边框深色磨砂 / 可折叠)
│   │   ├── control-center/              # 设置中心 / 直播共享源选择 / 快捷键配置
│   │   └── region-bar/                  # 区域画框顶部/底部控制条 (比例切换/分辨率显示)
│   ├── components/                      # 颜色选择器、线宽滑块、图标按钮、显示器切换器
│   ├── stores/                          # Zustand 前端镜像状态
│   └── ipc/                             # 强类型 Tauri invoke / listen 封装
└── src-tauri/                           # Rust 原生核心与 Tauri 宿主
    ├── Cargo.toml
    ├── tauri.conf.json                  # 多窗口声明、透明配置、Windows Manifest
    ├── capabilities/
    └── src/
        ├── main.rs
        ├── lib.rs                       # Tauri Builder、IPC Commands 注册与生命周期
        ├── state.rs                     # AppState（工具状态、颜色、线宽、放大/聚焦参数）
        ├── engine/
        │   ├── mod.rs                   # 原生引擎主循环调度（独立高优线程）
        │   ├── monitor.rs               # HMONITOR 枚举、DPI V2 计算、跨屏切换
        │   ├── windows.rs               # Overlay / Frame / Output Win32 窗口创建与属性控制
        │   ├── capture.rs               # WGC 桌面/单窗口采集与 Freeze 定格纹理缓存
        │   ├── render.rs                # D3D11 + Direct2D + DirectComposition 4 层渲染管线
        │   ├── shaders/                 # HLSL 着色器 (magnifier.hlsl / spotlight.hlsl)
        │   ├── annotation.rs            # 6 种矢量图元、贝塞尔平滑、橡皮擦、撤销重做栈
        │   ├── hotkey.rs                # 全局热键、穿透/绘制热切换、滚轮参数调节
        │   └── screenshot.rs            # 带标注画面 GPU 回读与 PNG 保存/剪贴板写入
        └── config/
            └── settings.rs              # 本地 JSON 配置持久化（快捷键、默认色板、直播预设）
```

---

## 6. 悬浮工具栏与默认全局快捷键规划

### 6.1 悬浮工具栏交互布局

- **形态**：紧凑型深色磨砂胶囊条（支持横排/竖排切换、边缘磁吸与折叠为小悬浮球）。
- **分组设计**：
  1. **状态区**：鼠标穿透（指针）/ 绘制模式切换开关；
  2. **标注区**：画笔、荧光笔、直线、箭头、矩形、圆形、橡皮擦；
  3. **样式区**：常用色快捷点选（红/黄/蓝/绿/白）+ 线宽 3 档快速切换；
  4. **操作区**：撤销、重做、一键清屏、一键带标注截图；
  5. **演示特效区**：局部放大镜、全屏放大、画面定格、聚光灯；
  6. **直播区**：防入镜开关（默认开启）、直播输出模式（全屏叠加 / 区域画框 / 窗口绑定）、设置入口。

### 6.2 默认全局快捷键与鼠标增强操作

| 功能 | 默认快捷键 | 说明 |
| :--- | :--- | :--- |
| **切换 绘制 / 鼠标穿透** | `Ctrl + Shift + D` | 绘制与穿透双态切换（默认保留屏幕标注） |
| **工具快速切换（1–7）** | `1`~`6` 标注工具 / `7` 橡皮擦 | 处于绘制态时单键直达：1画笔、2荧光笔、3直线、4箭头、5矩形、6圆形 |
| **撤销 / 重做** | `Ctrl + Z` / `Ctrl + Y` | 绘制态内快速撤回与恢复 |
| **一键清屏** | `Ctrl + Shift + C`（绘制态可按 `Delete`） | 清空当前所有矢量标注 |
| **局部放大镜开关** | `Ctrl + Shift + Z` | 开启/关闭跟随鼠标的局部放大镜 |
| **全屏平滑缩放开关** | `Ctrl + Alt + Z` | 开启/关闭整屏动态放大 |
| **一键定格（Freeze）** | `Ctrl + Shift + F` | 冻结/解冻当前底层屏幕画面 |
| **聚光灯开关 / 锁定框选** | `Ctrl + Shift + L` / `Alt + 拖拽` | 开启鼠标跟随聚光灯；`Alt+拖拽` 固定聚焦区域 |
| **切换直播输出窗口** | `Ctrl + Shift + O` | 开启/关闭「直播共享合成输出窗」 |
| **一键带标注截图** | `Ctrl + Shift + S` | 自动保存并复制到剪贴板 |
| **隐藏 / 显示悬浮工具栏** | `Ctrl + Shift + H` | 紧急隐藏或呼出工具栏 |
| **滚轮调参** | `鼠标滚轮`（特效激活或按住 `Ctrl`） | 放大模式下调倍率；聚光灯下调半径；绘制态下 `Ctrl+滚轮` 调线宽 |
| **正几何锁定** | 绘制时按住 `Shift` | 矩形变正方形、椭圆变正圆、直线/箭头吸附 45° 倍数角度 |

---

## 7. 分阶段开发路线图与验收标准（M1–M4）

### M1：核心 MVP（透明叠加层 + 6 大标注 + 穿透 + 防入镜工具条）
- **开发交付项**：
  1. 初始化 Tauri v2（React + TS + Tailwind）+ Rust `windows-rs` 工程骨架，启用 `PerMonitorV2`。
  2. 实现 `OverlayWindow`（Direct2D + DirectComposition 透明置顶通道）与 `ToolbarWindow`（深色磨砂 UI、`WM_MOUSEACTIVATE` 不抢焦点、`WDA_EXCLUDEFROMCAPTURE` 防入镜）。
  3. 实现 `AnnotationEngine`：自由画笔（贝塞尔平滑）、荧光笔（半透明不叠加变暗）、直线、箭头、矩形框、圆形/椭圆框、`Shift` 正几何约束、橡皮擦、撤销/重做、一键清屏。
  4. 实现全局快捷键与 `ClickThrough` / `Drawing` 双态切换（默认保留标注 + 可选切回自动清屏）。
- **验收标准**：
  - 在 OBS 与抖音直播伴侣开启「显示器采集」时，观众可清晰看到 60fps 抗锯齿标注，**完全看不到悬浮工具栏**；
  - 点击工具栏切换颜色或画笔时，全屏演示中的 PPT / IDE 不退出全屏、不失焦；
  - 多块不同缩放比（100% / 150%）显示器一键切换后画布坐标零偏移。

### M2：演示增强（聚光灯 Spotlight + 实时动态放大 + 一键定格）
- **开发交付项**：
  1. 接入 WGC `CaptureEngine` 与 D3D11 共享设备，构建 Layer 0 ~ Layer 3 统一 GPU 渲染管线。
  2. 实现跟随鼠标 + 固定框选双模式聚光灯（圆形/矩形切换、遮罩透明度与羽化调节、滚轮调尺寸、亮区内支持继续叠加标注）。
  3. 实现 60fps 全屏平滑缩放与局部跟随放大镜（HLSL 着色器锐化），以及「一键定格（Freeze）」开关与防自捕获递归隔离。
- **验收标准**：
  - 拖动视频或滚动代码页面时，局部放大镜与全屏缩放保持 60fps 流畅动态刷新且无递归镜像闪烁；
  - 开启定格后可稳定在静止画面上圈点，解除定格后画面瞬时恢复实时同步。

### M3：直播共享双模式核心（自定义区域画框 + 单窗绑定 + 合成输出 + 一键截图）
- **开发交付项**：
  1. 实现 `RegionFrameWindow`（可拖拽、边缘手柄缩放的半透明虚线框 + 顶部迷你控制条，支持 16:9 / 9:16 抖音竖屏 / 自由比例锁定与常用分辨率预设）。
  2. 实现应用窗口枚举器与单窗口 WGC 绑定采集（标注坐标自动相对绑定窗口对齐）。
  3. 实现 `LiveOutputWindow`（Flip-Model 不透明 D3D11 输出窗口，防最小化停帧），将区域/窗口画面 + 放大 + 聚光灯 + 标注实时合成为 1080p 横屏或竖屏流。
  4. 实现 `ScreenshotService`：一键截取包含特效与标注的纯净画面并同时写入剪贴板与本地 PNG。
- **验收标准**：
  - 在 OBS 与抖音直播伴侣使用「窗口采集」选中 `LiveOutputWindow`，可正常稳定采集 16:9 横屏与 9:16 竖屏画面，无黑屏、无工具栏泄露、桌面其余区域隐私完全隔离；
  - 截图输出画质清晰、无额外 UI 杂物。

### M4：打磨与分发（配置持久化、自定义热键、系统托盘与打包）
- **开发交付项**：
  1. 完整设置面板：自定义全部全局快捷键（冲突检测）、色板预设、线条粗细/聚光灯默认参数、自动清屏行为设置。
  2. 系统托盘图标与右键快捷菜单、开机自启（可选）、窗口位置与上次直播画框记忆。
  3. 性能剖析（确保待机 < 1% CPU，直播合成下低 GPU 占用）与 NSIS 安装包 / 绿色单目录便携版打包验证。
- **验收标准**：
  - 重启软件后所有快捷键、上次显示器绑定与外观配置自动恢复；
  - 在一台标准直播 PC 上同时运行 OBS/抖音直播伴侣与本软件，直播推流 30 分钟无内存泄漏、无掉帧报错。
