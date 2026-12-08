import React, { useEffect, useLayoutEffect, useRef, useState } from "react";
import { LogicalSize, getCurrentWindow } from "@tauri-apps/api/window";
import {
  ArrowDownToLine,
  ArrowUpRight,
  Camera,
  Cast,
  Check,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  Circle,
  Eraser,
  Eye,
  EyeOff,
  GripVertical,
  Highlighter,
  Minus,
  MousePointer2,
  Pen,
  Pin,
  PinOff,
  Plus,
  Redo2,
  RefreshCw,
  Scan,
  Search,
  Settings,
  Snowflake,
  Square,
  Sun,
  Trash2,
  Undo2,
  ZoomIn,
} from "lucide-react";
import { RegionAspectPreset, ToolKind } from "../../ipc/bridge";
import { useMarkerStore } from "../../stores/useMarkerStore";

const QUICK_WIDTHS = [
  { value: 2, dot: "w-1.5 h-1.5", label: "细 (2px)" },
  { value: 4, dot: "w-2.5 h-2.5", label: "中 (4px)" },
  { value: 8, dot: "w-3.5 h-3.5", label: "粗 (8px)" },
];

const DRAWING_TOOLS: {
  id: ToolKind;
  label: string;
  shortcut: string;
  icon: React.ComponentType<{ className?: string }>;
}[] = [
  { id: "pen", label: "画笔", shortcut: "1", icon: Pen },
  { id: "highlighter", label: "荧光笔", shortcut: "2", icon: Highlighter },
  { id: "line", label: "直线", shortcut: "3", icon: Minus },
  { id: "arrow", label: "箭头", shortcut: "4", icon: ArrowUpRight },
  { id: "rect", label: "矩形框", shortcut: "5", icon: Square },
  { id: "ellipse", label: "圆形框", shortcut: "6", icon: Circle },
  { id: "eraser", label: "橡皮擦", shortcut: "7", icon: Eraser },
];

export const ToolbarApp: React.FC = () => {
  const store = useMarkerStore();
  const isVertical = store.orientation === "vertical";
  const zoomActive = store.zoom_mode !== "off";
  const isLocalLens = store.zoom_mode === "local_lens";
  const zoomEffectivelyLocked = store.zoom_locked;
  const liveActive = store.live_share_mode !== "off";
  const [screenshotFlash, setScreenshotFlash] = useState(false);
  const pillRef = useRef<HTMLDivElement>(null);
  const lastSizeRef = useRef<{ w: number; h: number }>({ w: 0, h: 0 });

  const cycleRegionAspect = () => {
    const order: RegionAspectPreset[] = ["landscape16x9", "portrait9x16", "free"];
    const idx = order.indexOf(store.region_aspect);
    store.setRegionAspect(order[(idx + 1) % order.length]);
  };

  const cycleZoomPreset = () => {
    const presets = [1.5, 2.0, 2.5, 3.0, 4.0];
    const next = presets.find((p) => p > store.zoom_factor + 0.05) ?? presets[0];
    store.setZoomFactor(next);
  };

  const cycleLensPreset = () => {
    const presets = [280, 380, 500, 640, 780];
    const next = presets.find((s) => s > store.lens_size + 15) ?? presets[0];
    store.setLensSize(next);
  };

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    store.init().then((fn) => {
      unlisten = fn;
    });
    return () => {
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    if (store.last_screenshot_at > 0) {
      setScreenshotFlash(true);
      const timer = setTimeout(() => setScreenshotFlash(false), 1800);
      return () => clearTimeout(timer);
    }
  }, [store.last_screenshot_at]);

  useEffect(() => {
    document.documentElement.classList.toggle("dark", store.theme !== "light");
  }, [store.theme]);

  useLayoutEffect(() => {
    const el = pillRef.current;
    if (!el) return;

    const syncWindowSize = () => {
      const rect = el.getBoundingClientRect();
      const w = Math.max(48, Math.ceil(rect.width) + 2);
      const h = Math.max(36, Math.ceil(rect.height) + 2);
      if (lastSizeRef.current.w === w && lastSizeRef.current.h === h) {
        return;
      }
      lastSizeRef.current = { w, h };
      getCurrentWindow().setSize(new LogicalSize(w, h)).catch(() => {});
    };

    syncWindowSize();
    const ro = new ResizeObserver(syncWindowSize);
    ro.observe(el);
    return () => ro.disconnect();
  }, [
    store.toolbar_collapsed,
    isVertical,
    zoomActive,
    isLocalLens,
    store.freeze_enabled,
    store.zoom_capture_mode,
    liveActive,
    store.live_share_mode,
    store.region_aspect,
  ]);

  const divider = isVertical ? (
    <div className="w-7 h-px bg-zinc-300 dark:bg-zinc-700 my-0.5 shrink-0" />
  ) : (
    <div className="h-6 w-px bg-zinc-300 dark:bg-zinc-700 mx-0.5 shrink-0" />
  );

  if (store.toolbar_collapsed) {
    return (
      <div className="w-full h-full flex items-center justify-center overflow-hidden bg-transparent">
        <div
          ref={pillRef}
          className="w-max h-10 px-2.5 rounded-xl bg-white dark:bg-[#14161B] border border-zinc-400 dark:border-zinc-500 shadow-none flex items-center gap-2 text-zinc-800 dark:text-zinc-100 select-none whitespace-nowrap shrink-0"
        >
          <div
            data-tauri-drag-region
            className="cursor-grab active:cursor-grabbing text-zinc-400 hover:text-zinc-700 dark:hover:text-zinc-200 p-0.5"
            title="拖拽工具条"
          >
            <GripVertical className="w-4 h-4 pointer-events-none" />
          </div>
          <button
            onClick={() => store.setDrawingMode(!store.drawing_mode)}
            className={`px-2 py-1 rounded-lg text-xs font-medium transition-colors ${
              store.drawing_mode
                ? "bg-blue-600 text-white"
                : "bg-zinc-200 text-zinc-700 hover:bg-zinc-300 dark:bg-zinc-800 dark:text-zinc-300 dark:hover:bg-zinc-700"
            }`}
            title="切换 标注 / 穿透 (Ctrl+Shift+D)"
          >
            {store.drawing_mode ? "标注中" : "穿透"}
          </button>
          {store.zoom_mode !== "off" && (
            <span className="text-[11px] font-mono text-sky-700 dark:text-sky-300">
              {store.zoom_factor.toFixed(1)}x
            </span>
          )}
          <button
            onClick={() => store.setCollapsed(false)}
            className="p-1 rounded-lg hover:bg-zinc-200/80 dark:hover:bg-white/10 text-zinc-600 dark:text-zinc-300"
            title="展开工具条"
          >
            <ChevronRight className="w-4 h-4" />
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="w-full h-full flex items-center justify-center overflow-hidden bg-transparent">
      <div
        ref={pillRef}
        className={`w-max h-max rounded-xl bg-white dark:bg-[#14161B] border border-zinc-400 dark:border-zinc-500 shadow-none text-zinc-800 dark:text-zinc-100 select-none flex items-center gap-1 whitespace-nowrap shrink-0 ${
          isVertical ? "flex-col py-2 px-1.5" : "flex-row px-2 py-1.5"
        }`}
      >
        {/* Drag handle */}
        <div
          data-tauri-drag-region
          className="cursor-grab active:cursor-grabbing text-zinc-400 hover:text-zinc-700 dark:text-zinc-500 dark:hover:text-zinc-200 p-1 shrink-0"
          title="拖拽移动工具条"
        >
          <GripVertical className="w-4 h-4 pointer-events-none" />
        </div>

        {/* Click-through pointer mode */}
        <button
          onClick={() => store.setTool("pointer")}
          className={`flex items-center gap-1 px-2 py-1.5 rounded-lg text-xs font-medium transition-colors shrink-0 ${
            !store.drawing_mode
              ? "bg-emerald-100 text-emerald-700 ring-1 ring-emerald-500/60 dark:bg-emerald-500/20 dark:text-emerald-300 dark:ring-emerald-400/50"
              : "text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
          }`}
          title="鼠标穿透模式 — 可正常操作桌面软件 (Ctrl+Shift+D)"
        >
          <MousePointer2 className="w-4 h-4" />
          {!isVertical && <span>穿透</span>}
        </button>

        {divider}

        {/* 6 annotation tools + eraser */}
        <div className={`flex items-center gap-0.5 shrink-0 ${isVertical ? "flex-col" : "flex-row"}`}>
          {DRAWING_TOOLS.map((tool) => {
            const Icon = tool.icon;
            const active = store.drawing_mode && store.active_tool === tool.id;
            return (
              <button
                key={tool.id}
                onClick={() => store.setTool(tool.id)}
                className={`p-1.5 rounded-lg transition-colors ${
                  active
                    ? "bg-blue-600 text-white ring-1 ring-blue-500 dark:ring-blue-400"
                    : "text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
                }`}
                title={`${tool.label} (绘制态按 ${tool.shortcut})`}
              >
                <Icon className="w-4 h-4" />
              </button>
            );
          })}
        </div>

        {divider}

        {/* Quick color dots */}
        <div
          className={`flex items-center gap-1.5 px-1 shrink-0 ${
            isVertical ? "flex-col py-0.5" : "flex-row"
          }`}
        >
          {store.palette.map((hex, idx) => {
            const selected = store.color_hex.toUpperCase() === hex.toUpperCase();
            return (
              <button
                key={`${idx}-${hex}`}
                onClick={() => store.setColor(hex)}
                style={{ backgroundColor: hex }}
                className={`w-4 h-4 rounded-full transition-transform ${
                  selected
                    ? "ring-2 ring-zinc-900 ring-offset-2 ring-offset-white dark:ring-white dark:ring-offset-[#14161B] scale-110"
                    : "ring-1 ring-black/25 dark:ring-white/20 opacity-90 hover:opacity-100 hover:scale-110"
                }`}
                title={`颜色 ${idx + 1}: ${hex}（可在设置中自定义）`}
              />
            );
          })}
        </div>

        {divider}

        {/* Stroke widths */}
        <div className={`flex items-center gap-1 shrink-0 ${isVertical ? "flex-col" : "flex-row"}`}>
          {QUICK_WIDTHS.map((w) => {
            const active = Math.abs(store.stroke_width - w.value) < 0.8;
            return (
              <button
                key={w.value}
                onClick={() => store.setStrokeWidth(w.value)}
                className={`w-6 h-6 rounded-lg flex items-center justify-center transition-colors ${
                  active
                    ? "bg-zinc-200 ring-1 ring-zinc-400 dark:bg-white/20 dark:ring-0"
                    : "hover:bg-zinc-200/80 dark:hover:bg-white/10"
                }`}
                title={w.label}
              >
                <span className={`${w.dot} rounded-full bg-zinc-800 dark:bg-zinc-100 block`} />
              </button>
            );
          })}
        </div>

        {divider}

        {/* Undo / Redo / Clear */}
        <div className={`flex items-center gap-0.5 shrink-0 ${isVertical ? "flex-col" : "flex-row"}`}>
          <button
            onClick={() => store.undo()}
            disabled={!store.can_undo}
            className="p-1.5 rounded-lg text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white disabled:opacity-30 disabled:pointer-events-none"
            title="撤销 (Ctrl+Z)"
          >
            <Undo2 className="w-4 h-4" />
          </button>
          <button
            onClick={() => store.redo()}
            disabled={!store.can_redo}
            className="p-1.5 rounded-lg text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white disabled:opacity-30 disabled:pointer-events-none"
            title="重做 (Ctrl+Y)"
          >
            <Redo2 className="w-4 h-4" />
          </button>
          <button
            onClick={() => store.clear()}
            disabled={store.annotation_count === 0}
            className="p-1.5 rounded-lg text-rose-600 hover:bg-rose-500/15 dark:text-rose-300 dark:hover:bg-rose-500/20 disabled:opacity-30 disabled:pointer-events-none"
            title="一键清屏 (Ctrl+Shift+C)"
          >
            <Trash2 className="w-4 h-4" />
          </button>
          <button
            onClick={() => store.takeScreenshot()}
            className={`p-1.5 rounded-lg transition-colors ${
              screenshotFlash
                ? "bg-emerald-100 text-emerald-700 ring-1 ring-emerald-500/60 dark:bg-emerald-500/25 dark:text-emerald-300 dark:ring-emerald-400/60"
                : "text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
            }`}
            title={
              store.last_screenshot_path
                ? `一键带标注截图并复制到剪贴板 (Ctrl+Shift+S)\n最近保存：${store.last_screenshot_path}`
                : "一键带标注截图并复制到剪贴板 (Ctrl+Shift+S)"
            }
          >
            {screenshotFlash ? <Check className="w-4 h-4" /> : <Camera className="w-4 h-4" />}
          </button>
        </div>

        {divider}

        {/* M2 Demo Effects: Local Lens / Fullscreen Zoom / Freeze / Spotlight / Box Select */}
        <div className={`flex items-center gap-0.5 shrink-0 ${isVertical ? "flex-col" : "flex-row"}`}>
          <button
            onClick={() =>
              store.setZoomMode(store.zoom_mode === "local_lens" ? "off" : "local_lens")
            }
            className={`p-1.5 rounded-lg transition-colors ${
              store.zoom_mode === "local_lens"
                ? "bg-sky-100 text-sky-700 ring-1 ring-sky-500/60 dark:bg-sky-500/25 dark:text-sky-300 dark:ring-sky-400/60"
                : "text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
            }`}
            title="局部跟随放大镜 (Ctrl+Shift+Z，Ctrl+滚轮调倍率，Alt+滚轮调大小；切换标注工具可直接圈画)"
          >
            <Search className="w-4 h-4" />
          </button>
          <button
            onClick={() =>
              store.setZoomMode(store.zoom_mode === "fullscreen" ? "off" : "fullscreen")
            }
            className={`p-1.5 rounded-lg transition-colors ${
              store.zoom_mode === "fullscreen"
                ? "bg-sky-100 text-sky-700 ring-1 ring-sky-500/60 dark:bg-sky-500/25 dark:text-sky-300 dark:ring-sky-400/60"
                : "text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
            }`}
            title="全屏平滑缩放 (Ctrl+Alt+Z，Ctrl+滚轮调倍率；切换标注工具可直接标注，右键/Esc 退出绘制并保留放大)"
          >
            <ZoomIn className="w-4 h-4" />
          </button>
          {zoomActive && (
            <div
              className={`flex items-center gap-0.5 rounded-lg bg-sky-50 dark:bg-sky-500/10 border border-sky-300 dark:border-sky-400/30 px-1 py-0.5 ${
                isVertical ? "flex-col" : "flex-row"
              }`}
            >
              <button
                onClick={() => store.stepZoomFactor(-0.25)}
                className="p-1 rounded-md text-sky-700 hover:bg-sky-200/70 dark:text-sky-200 dark:hover:bg-sky-500/25"
                title="减小放大倍率 (Ctrl+Shift+-)"
              >
                <Minus className="w-3 h-3" />
              </button>
              <button
                onClick={cycleZoomPreset}
                className="px-1 text-[11px] font-mono text-sky-800 hover:text-sky-950 dark:text-sky-200 dark:hover:text-white"
                title="点击切换常用倍率 (1.5x–4.0x)，也可用 Ctrl+滚轮微调"
              >
                {store.zoom_factor.toFixed(1)}x
              </button>
              <button
                onClick={() => store.stepZoomFactor(0.25)}
                className="p-1 rounded-md text-sky-700 hover:bg-sky-200/70 dark:text-sky-200 dark:hover:bg-sky-500/25"
                title="增大放大倍率 (Ctrl+Shift+=)"
              >
                <Plus className="w-3 h-3" />
              </button>
              {isLocalLens && (
                <button
                  onClick={cycleLensPreset}
                  className="px-1 text-[10px] font-mono text-sky-700 hover:text-sky-950 dark:text-sky-300 dark:hover:text-white border-l border-sky-300 dark:border-sky-400/25 ml-0.5 pl-1.5"
                  title="点击切换放大镜范围 (280–780px)，也可按住 Alt+滚轮无级调节大小"
                >
                  {Math.round(store.lens_size)}px
                </button>
              )}
              {!store.freeze_enabled && (
                <>
                  <button
                    onClick={() =>
                      store.setZoomCaptureMode(
                        store.zoom_capture_mode === "live_dxgi" ? "obs_snapshot" : "live_dxgi"
                      )
                    }
                    className={`px-1.5 py-0.5 rounded-md text-[10px] font-medium border-l border-sky-300 dark:border-sky-400/25 ml-0.5 transition-colors ${
                      store.zoom_capture_mode === "live_dxgi"
                        ? "bg-emerald-100 text-emerald-700 hover:bg-emerald-200/80 dark:bg-emerald-500/20 dark:text-emerald-300 dark:hover:bg-emerald-500/30"
                        : "bg-violet-100 text-violet-700 hover:bg-violet-200/80 dark:bg-violet-500/20 dark:text-violet-200 dark:hover:bg-violet-500/30"
                    }`}
                    title={
                      store.zoom_capture_mode === "live_dxgi"
                        ? "当前：60fps GPU 实时动态放大（本地演示极致丝滑，点击切换为 OBS 显示器采集兼容模式）"
                        : "当前：OBS 显示器采集兼容模式（OBS/抖音直播伴侣观众可见放大内容，点击切回 60fps GPU 实时动态）"
                    }
                  >
                    {store.zoom_capture_mode === "live_dxgi" ? "实时" : "OBS"}
                  </button>
                  {store.zoom_capture_mode === "obs_snapshot" && (
                    <button
                      onClick={() => store.refreshZoomSnapshot()}
                      className="p-1 rounded-md text-violet-700 hover:bg-violet-200/70 dark:text-violet-200 dark:hover:bg-violet-500/25"
                      title="刷新背景画面 (Ctrl+Shift+R)"
                    >
                      <RefreshCw className="w-3 h-3" />
                    </button>
                  )}
                </>
              )}
              <button
                onClick={() => store.setZoomLocked(!store.zoom_locked)}
                className={`p-1 rounded-md transition-colors ${
                  zoomEffectivelyLocked
                    ? "bg-amber-100 text-amber-700 dark:bg-amber-500/25 dark:text-amber-300"
                    : "text-zinc-500 hover:text-zinc-900 hover:bg-zinc-200/70 dark:text-zinc-400 dark:hover:text-white dark:hover:bg-white/10"
                }`}
                title={
                  store.zoom_locked
                    ? "放大位置已锁定（点击此处或按 Ctrl+Alt+P 恢复跟随鼠标）"
                    : "跟随鼠标移动（划笔拖拽期间保持稳定，点击此处或按 Ctrl+Alt+P 固定位置）"
                }
              >
                {zoomEffectivelyLocked ? (
                  <Pin className="w-3 h-3" />
                ) : (
                  <PinOff className="w-3 h-3" />
                )}
              </button>
            </div>
          )}
          <button
            onClick={() => store.setFreeze(!store.freeze_enabled)}
            className={`p-1.5 rounded-lg transition-colors ${
              store.freeze_enabled
                ? "bg-amber-100 text-amber-700 ring-1 ring-amber-500/60 dark:bg-amber-500/25 dark:text-amber-300 dark:ring-amber-400/60"
                : "text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
            }`}
            title="一键定格画面 (Ctrl+Shift+F)"
          >
            <Snowflake className="w-4 h-4" />
          </button>
          <button
            onClick={() => store.setSpotlightEnabled(!store.spotlight_enabled)}
            className={`p-1.5 rounded-lg transition-colors ${
              store.spotlight_enabled
                ? "bg-violet-100 text-violet-700 ring-1 ring-violet-500/60 dark:bg-violet-500/25 dark:text-violet-300 dark:ring-violet-400/60"
                : "text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
            }`}
            title="聚光灯聚焦 (Ctrl+Shift+L，Ctrl+滚轮调大小)"
          >
            <Sun className="w-4 h-4" />
          </button>
          <button
            onClick={() =>
              store.spotlight_locked ? store.unlockSpotlight() : store.startSpotlightBoxSelect()
            }
            className={`p-1.5 rounded-lg transition-colors ${
              store.spotlight_selecting
                ? "bg-sky-600 text-white animate-pulse"
                : store.spotlight_locked
                  ? "bg-violet-100 text-violet-800 ring-1 ring-violet-500/60 dark:bg-violet-600/35 dark:text-violet-200 dark:ring-violet-400/60"
                  : "text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
            }`}
            title={
              store.spotlight_locked
                ? "点击恢复鼠标跟随聚光灯 (Ctrl+Alt+L)"
                : "框选固定聚光灯区域 (Ctrl+Alt+L)"
            }
          >
            <Scan className="w-4 h-4" />
          </button>
        </div>

        {divider}

        {/* Live Share + Anti-capture + Settings + Collapse */}
        <div className={`flex items-center gap-0.5 shrink-0 ${isVertical ? "flex-col" : "flex-row"}`}>
          <button
            onClick={() => store.setLiveShareMode(liveActive ? "off" : "region")}
            className={`p-1.5 rounded-lg transition-colors ${
              liveActive
                ? "bg-emerald-100 text-emerald-700 ring-1 ring-emerald-500/60 dark:bg-emerald-500/25 dark:text-emerald-300 dark:ring-emerald-400/60"
                : "text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
            }`}
            title={
              liveActive
                ? "关闭直播共享输出窗 (Ctrl+Shift+O)"
                : "开启自定义区域画框 + 纯净直播合成输出窗 (Ctrl+Shift+O，供 OBS/抖音窗口采集)"
            }
          >
            <Cast className="w-4 h-4" />
          </button>
          {liveActive && (
            <div
              className={`flex items-center gap-0.5 rounded-lg bg-emerald-50 dark:bg-emerald-500/10 border border-emerald-300 dark:border-emerald-400/30 px-1 py-0.5 ${
                isVertical ? "flex-col" : "flex-row"
              }`}
            >
              {store.live_share_mode === "region" && (
                <button
                  onClick={cycleRegionAspect}
                  className="px-1 text-[10px] font-mono text-emerald-700 hover:text-emerald-950 dark:text-emerald-200 dark:hover:text-white"
                  title="点击切换画框比例：16:9 横屏 / 9:16 抖音竖屏 / 自由比例"
                >
                  {store.region_aspect === "landscape16x9"
                    ? "16:9"
                    : store.region_aspect === "portrait9x16"
                      ? "9:16"
                      : "自由"}
                </button>
              )}
              <button
                onClick={() => store.sendLiveOutputToBottom()}
                className="p-1 rounded-md text-emerald-700 hover:bg-emerald-200/70 dark:text-emerald-200 dark:hover:bg-emerald-500/25"
                title="将直播输出窗置于底层（单屏用户防遮挡，OBS/抖音仍持续采集）"
              >
                <ArrowDownToLine className="w-3 h-3" />
              </button>
            </div>
          )}
          <button
            onClick={() => store.setHideFromCapture(!store.hide_toolbar_from_capture)}
            className={`p-1.5 rounded-lg transition-colors ${
              store.hide_toolbar_from_capture
                ? "bg-emerald-100 text-emerald-700 hover:bg-emerald-200/80 dark:bg-emerald-500/15 dark:text-emerald-300 dark:hover:bg-emerald-500/25"
                : "bg-amber-100 text-amber-700 hover:bg-amber-200/80 dark:bg-amber-500/15 dark:text-amber-300 dark:hover:bg-amber-500/25"
            }`}
            title={
              store.hide_toolbar_from_capture
                ? "工具条已开启防入镜（直播观众不可见，点击关闭）"
                : "工具条当前可被直播采集（点击开启防入镜）"
            }
          >
            {store.hide_toolbar_from_capture ? (
              <EyeOff className="w-4 h-4" />
            ) : (
              <Eye className="w-4 h-4" />
            )}
          </button>
          <button
            onClick={() => store.openSettings()}
            className="p-1.5 rounded-lg text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
            title="打开设置中心与效果调参"
          >
            <Settings className="w-4 h-4" />
          </button>
          <button
            onClick={() => store.setCollapsed(true)}
            className="p-1.5 rounded-lg text-zinc-500 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-400 dark:hover:bg-white/10 dark:hover:text-white"
            title="折叠工具条"
          >
            {isVertical ? <ChevronUp className="w-4 h-4" /> : <ChevronLeft className="w-4 h-4" />}
          </button>
        </div>
      </div>
    </div>
  );
};
