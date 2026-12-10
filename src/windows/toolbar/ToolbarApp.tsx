import React, { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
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
  Hash,
  Highlighter,
  Minus,
  Monitor,
  Pen,
  Pin,
  PinOff,
  Plus,
  RectangleHorizontal,
  Redo2,
  RefreshCw,
  Scan,
  Search,
  Settings,
  Snowflake,
  Sparkles,
  Square,
  Sun,
  Trash2,
  Undo2,
  Zap,
} from "lucide-react";
import { api, RegionAspectPreset, ToolKind } from "../../ipc/bridge";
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
  { id: "laser", label: "激光笔（自动淡出尾迹）", shortcut: "8", icon: Sparkles },
  { id: "number", label: "序号气泡（① ② ③）", shortcut: "9", icon: Hash },
];

const WIN_PAD = 10;
const HORIZONTAL_PILL_H = 42;
const HORIZONTAL_WIN_H = HORIZONTAL_PILL_H + WIN_PAD * 2;
const SHRINK_DELAY_MS = 205;

export const ToolbarApp: React.FC = () => {
  const store = useMarkerStore();
  const isVertical = store.orientation === "vertical";
  const zoomActive = store.zoom_mode !== "off";
  const drawingActive = store.drawing_mode;
  const liveActive = store.live_share_mode !== "off";
  const [screenshotFlash, setScreenshotFlash] = useState(false);

  const hk = (action: string, fallback: string) => store.hotkeys[action] || fallback;
  const undoKey = store.platform === "macos" ? "Cmd+Z" : "Ctrl+Z";
  const redoKey = store.platform === "macos" ? "Cmd+Shift+Z" : "Ctrl+Y";

  const [annOpen, setAnnOpen] = useState(false);
  const [zoomOpen, setZoomOpen] = useState(false);

  const pillRef = useRef<HTMLDivElement>(null);
  const annInnerRef = useRef<HTMLDivElement>(null);
  const zoomInnerRef = useRef<HTMLDivElement>(null);

  const shrinkTimerRef = useRef<number | null>(null);
  const expandRafRef = useRef<number | null>(null);
  const lastSizeRef = useRef<{ w: number; h: number }>({ w: 0, h: 0 });
  const prevLayoutModeRef = useRef<{ collapsed: boolean; vertical: boolean }>({
    collapsed: store.toolbar_collapsed,
    vertical: isVertical,
  });
  const macCursorRef = useRef<number>(0);
  const macTipTimerRef = useRef<number | null>(null);
  const macTipElRef = useRef<HTMLElement | null>(null);
  const macTipShownRef = useRef<boolean>(false);
  const isDarkRef = useRef<boolean>(store.theme !== "light");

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
      const timer = window.setTimeout(() => setScreenshotFlash(false), 1800);
      return () => window.clearTimeout(timer);
    }
  }, [store.last_screenshot_at]);

  useEffect(() => {
    const dark = store.theme !== "light";
    isDarkRef.current = dark;
    document.documentElement.classList.toggle("dark", dark);
  }, [store.theme]);

  const clearMacTooltip = useCallback(() => {
    if (macTipTimerRef.current !== null) {
      window.clearTimeout(macTipTimerRef.current);
      macTipTimerRef.current = null;
    }
    macTipElRef.current = null;
    if (macTipShownRef.current) {
      macTipShownRef.current = false;
      void api.macHideToolbarTooltip();
    }
  }, []);

  useEffect(() => {
    if (store.platform !== "macos") return;

    const setCursor = (kind: number) => {
      if (macCursorRef.current !== kind) {
        macCursorRef.current = kind;
        void api.macSetToolbarCursor(kind);
      }
    };

    const onMouseOver = (e: MouseEvent) => {
      const target = e.target as HTMLElement | null;
      if (!target) return;

      if (target.closest("[data-tauri-drag-region]")) {
        setCursor(2);
      } else if (target.closest("button:not(:disabled), [role='button']")) {
        setCursor(1);
      } else {
        setCursor(0);
      }

      const tipTarget = target.closest<HTMLElement>("[title], [data-mac-tip]");
      if (!tipTarget) {
        clearMacTooltip();
        return;
      }

      const attrTitle = tipTarget.getAttribute("title");
      if (attrTitle !== null) {
        tipTarget.dataset.macTip = attrTitle;
        tipTarget.removeAttribute("title");
      }

      if (tipTarget === macTipElRef.current) return;
      clearMacTooltip();

      const tip = tipTarget.dataset.macTip?.trim();
      if (!tip) return;

      macTipElRef.current = tipTarget;
      macTipTimerRef.current = window.setTimeout(() => {
        macTipTimerRef.current = null;
        if (macTipElRef.current !== tipTarget || !tipTarget.isConnected) return;
        const rect = tipTarget.getBoundingClientRect();
        macTipShownRef.current = true;
        void api.macShowToolbarTooltip(
          tip,
          rect.left,
          rect.top,
          rect.width,
          rect.height,
          isDarkRef.current
        );
      }, 300);
    };

    const onMouseOut = (e: MouseEvent) => {
      const related = e.relatedTarget as Node | null;
      if (macTipElRef.current && (!related || !macTipElRef.current.contains(related))) {
        clearMacTooltip();
      }
      if (!related) {
        setCursor(0);
      }
    };

    const onMouseDown = () => {
      clearMacTooltip();
    };

    document.addEventListener("mouseover", onMouseOver, true);
    document.addEventListener("mouseout", onMouseOut, true);
    document.addEventListener("mousedown", onMouseDown, true);
    window.addEventListener("blur", clearMacTooltip);
    return () => {
      document.removeEventListener("mouseover", onMouseOver, true);
      document.removeEventListener("mouseout", onMouseOut, true);
      document.removeEventListener("mousedown", onMouseDown, true);
      window.removeEventListener("blur", clearMacTooltip);
      clearMacTooltip();
      setCursor(0);
    };
  }, [store.platform, clearMacTooltip]);

  useEffect(() => {
    if (store.platform === "macos") {
      clearMacTooltip();
    }
  }, [store.platform, store.toolbar_collapsed, isVertical, drawingActive, zoomActive, clearMacTooltip]);

  const clearPendingOrchestration = useCallback(() => {
    if (shrinkTimerRef.current !== null) {
      window.clearTimeout(shrinkTimerRef.current);
      shrinkTimerRef.current = null;
    }
    if (expandRafRef.current !== null) {
      window.cancelAnimationFrame(expandRafRef.current);
      expandRafRef.current = null;
    }
  }, []);

  const measureTargetWindowSize = useCallback(
    (wantAnn: boolean, wantZoom: boolean): { w: number; h: number } | null => {
      const pill = pillRef.current;
      if (!pill) return null;

      if (store.toolbar_collapsed) {
        const w = Math.ceil(pill.offsetWidth) + WIN_PAD * 2;
        return w > 24 ? { w, h: HORIZONTAL_WIN_H } : null;
      }

      const cs = window.getComputedStyle(pill);
      const padX =
        (parseFloat(cs.paddingLeft) || 0) +
        (parseFloat(cs.paddingRight) || 0) +
        (parseFloat(cs.borderLeftWidth) || 0) +
        (parseFloat(cs.borderRightWidth) || 0);
      const padY =
        (parseFloat(cs.paddingTop) || 0) +
        (parseFloat(cs.paddingBottom) || 0) +
        (parseFloat(cs.borderTopWidth) || 0) +
        (parseFloat(cs.borderBottomWidth) || 0);

      const slots = Array.from(pill.querySelectorAll<HTMLElement>("[data-static-slot]"));
      const annEl = annInnerRef.current;
      const zoomEl = zoomInnerRef.current;

      if (!isVertical) {
        let contentW = 0;
        for (const slot of slots) {
          contentW += slot.offsetWidth;
        }
        if (wantAnn && annEl) {
          contentW += annEl.offsetWidth;
        }
        if (wantZoom && zoomEl) {
          contentW += zoomEl.offsetWidth;
        }
        return {
          w: Math.max(48, Math.ceil(contentW + padX) + WIN_PAD * 2),
          h: HORIZONTAL_WIN_H,
        };
      } else {
        let contentH = 0;
        let maxW = 0;
        for (const slot of slots) {
          contentH += slot.offsetHeight;
          if (slot.offsetWidth > maxW) maxW = slot.offsetWidth;
        }
        if (wantAnn && annEl) {
          contentH += annEl.offsetHeight;
          if (annEl.offsetWidth > maxW) maxW = annEl.offsetWidth;
        }
        if (wantZoom && zoomEl) {
          contentH += zoomEl.offsetHeight;
          if (zoomEl.offsetWidth > maxW) maxW = zoomEl.offsetWidth;
        }
        return {
          w: Math.max(40, Math.ceil(maxW + padX) + WIN_PAD * 2),
          h: Math.max(48, Math.ceil(contentH + padY) + WIN_PAD * 2),
        };
      }
    },
    [store.toolbar_collapsed, isVertical]
  );

  const commitLeftAnchoredResize = useCallback(
    async (targetW: number, targetH: number): Promise<void> => {
      const prev = lastSizeRef.current;
      if (prev.w === targetW && prev.h === targetH) return;
      lastSizeRef.current = { w: targetW, h: targetH };
      try {
        await api.resizeToolbarAnchored(targetW, targetH, 0, 0);
      } catch {
        // ignore transient window resize errors
      }
    },
    []
  );

  useLayoutEffect(() => {
    clearPendingOrchestration();
    let cancelled = false;

    const modeChanged =
      prevLayoutModeRef.current.collapsed !== store.toolbar_collapsed ||
      prevLayoutModeRef.current.vertical !== isVertical;
    prevLayoutModeRef.current = {
      collapsed: store.toolbar_collapsed,
      vertical: isVertical,
    };

    if (store.toolbar_collapsed) {
      setAnnOpen(false);
      setZoomOpen(false);
      const next = measureTargetWindowSize(false, false);
      if (next) void commitLeftAnchoredResize(next.w, next.h);
      return () => {
        cancelled = true;
        clearPendingOrchestration();
      };
    }

    const next = measureTargetWindowSize(drawingActive, zoomActive);
    if (!next) return;

    const prev = lastSizeRef.current;
    if (prev.w === 0 || modeChanged) {
      setAnnOpen(drawingActive);
      setZoomOpen(zoomActive);
      void commitLeftAnchoredResize(next.w, next.h);
      return () => {
        cancelled = true;
        clearPendingOrchestration();
      };
    }

    const growing = next.w > prev.w || next.h > prev.h;
    const shrinking = next.w < prev.w || next.h < prev.h;

    if (growing) {
      void commitLeftAnchoredResize(next.w, next.h).then(() => {
        if (cancelled) return;
        expandRafRef.current = window.requestAnimationFrame(() => {
          expandRafRef.current = null;
          if (cancelled) return;
          setAnnOpen(drawingActive);
          setZoomOpen(zoomActive);
        });
      });
    } else if (shrinking) {
      setAnnOpen(drawingActive);
      setZoomOpen(zoomActive);
      shrinkTimerRef.current = window.setTimeout(() => {
        shrinkTimerRef.current = null;
        if (cancelled) return;
        const latest = measureTargetWindowSize(drawingActive, zoomActive);
        if (latest) void commitLeftAnchoredResize(latest.w, latest.h);
      }, SHRINK_DELAY_MS);
    } else {
      setAnnOpen(drawingActive);
      setZoomOpen(zoomActive);
    }

    return () => {
      cancelled = true;
      clearPendingOrchestration();
    };
  }, [
    store.toolbar_collapsed,
    isVertical,
    drawingActive,
    zoomActive,
    liveActive,
    store.live_share_mode,
    store.region_aspect,
    store.zoom_capture_mode,
    store.freeze_enabled,
    measureTargetWindowSize,
    commitLeftAnchoredResize,
    clearPendingOrchestration,
  ]);

  const divider = isVertical ? (
    <div className="w-6 h-px bg-zinc-300/80 dark:bg-zinc-700/80 my-0.5 shrink-0" />
  ) : (
    <div className="h-5 w-px bg-zinc-300/80 dark:bg-zinc-700/80 mx-0.5 shrink-0" />
  );

  if (store.toolbar_collapsed) {
    return (
      <div className="w-full h-full flex items-start justify-start p-[10px] overflow-hidden bg-transparent">
        <div
          ref={pillRef}
          className="w-max h-[42px] px-2 rounded-xl bg-white dark:bg-[#14161B] border border-zinc-300/90 dark:border-zinc-600/80 shadow-[0_2px_8px_rgba(0,0,0,0.18)] flex items-center gap-1 text-zinc-800 dark:text-zinc-100 select-none whitespace-nowrap shrink-0"
        >
          <div
            data-tauri-drag-region
            className="cursor-grab active:cursor-grabbing text-zinc-400 hover:text-zinc-700 dark:text-zinc-500 dark:hover:text-zinc-200 p-1 shrink-0"
            title="拖拽工具条"
          >
            <GripVertical className="w-4 h-4 pointer-events-none" />
          </div>
          <button
            onClick={() => store.setDrawingMode(!store.drawing_mode)}
            className={`toolbar-btn flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-xs font-medium shrink-0 ${
              store.drawing_mode
                ? "bg-blue-600 text-white shadow-sm ring-1 ring-blue-400/70"
                : "bg-zinc-100 text-zinc-700 hover:bg-zinc-200/90 hover:text-zinc-950 dark:bg-white/5 dark:text-zinc-200 dark:hover:bg-white/15 dark:hover:text-white"
            }`}
            title={`切换 标注 / 穿透 (${hk("toggle_draw", "Ctrl+Shift+D")})`}
          >
            <Pen className="w-3.5 h-3.5" />
            <span>标注</span>
          </button>
          {zoomActive && (
            <span className="px-1 text-[11px] font-mono text-sky-700 dark:text-sky-300 shrink-0">
              {store.zoom_factor.toFixed(1)}x
            </span>
          )}
          <button
            onClick={() => store.setCollapsed(false)}
            className="toolbar-btn p-1.5 rounded-lg text-zinc-500 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-400 dark:hover:bg-white/10 dark:hover:text-white shrink-0"
            title="展开工具条"
          >
            <ChevronRight className="w-4 h-4" />
          </button>
        </div>
      </div>
    );
  }

  const drawerClass = isVertical ? "island-drawer-v" : "island-drawer-h";

  return (
    <div className="w-full h-full flex items-start justify-start p-[10px] overflow-hidden bg-transparent">
      <div
        ref={pillRef}
        className={`w-max rounded-xl bg-white dark:bg-[#14161B] border border-zinc-300/90 dark:border-zinc-600/80 shadow-[0_2px_8px_rgba(0,0,0,0.18)] text-zinc-800 dark:text-zinc-100 select-none flex items-center whitespace-nowrap shrink-0 ${
          isVertical ? "h-max flex-col py-2 px-1.5" : "h-[42px] flex-row px-2"
        }`}
      >
        {/* Static Slot 1: Drag Handle + Annotation Toggle */}
        <div
          data-static-slot
          className={`flex items-center gap-1 shrink-0 ${isVertical ? "flex-col" : "flex-row"}`}
        >
          <div
            data-tauri-drag-region
            className="cursor-grab active:cursor-grabbing text-zinc-400 hover:text-zinc-700 dark:text-zinc-500 dark:hover:text-zinc-200 p-1 shrink-0"
            title="拖拽移动工具条"
          >
            <GripVertical className="w-4 h-4 pointer-events-none" />
          </div>
          <button
            onClick={() => store.setDrawingMode(!store.drawing_mode)}
            className={`toolbar-btn flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-xs font-medium shrink-0 ${
              store.drawing_mode
                ? "bg-blue-600 text-white shadow-sm ring-1 ring-blue-400/70"
                : "bg-zinc-100 text-zinc-700 hover:bg-zinc-200/90 hover:text-zinc-950 dark:bg-white/5 dark:text-zinc-200 dark:hover:bg-white/15 dark:hover:text-white"
            }`}
            title={
              store.drawing_mode
                ? `点击退出标注并回到鼠标穿透 (${hk("toggle_draw", "Ctrl+Shift+D")})`
                : `开启屏幕标注工具 (${hk("toggle_draw", "Ctrl+Shift+D")})`
            }
          >
            <Pen className="w-3.5 h-3.5" />
            {!isVertical && <span>标注</span>}
          </button>
        </div>

        {/* Inline Expandable Drawer 1: Annotation Tools, Colors, Widths, History */}
        <div
          className={`${drawerClass} shrink-0 ${annOpen ? "" : "pointer-events-none"}`}
          data-open={annOpen ? "true" : "false"}
        >
          <div className="island-drawer-inner">
            <div
              ref={annInnerRef}
              className={`island-drawer-content w-max h-max flex items-center gap-1 whitespace-nowrap shrink-0 ${
                isVertical ? "flex-col pt-1" : "flex-row pl-1"
              }`}
            >
              {divider}
              <div
                className={`flex items-center gap-0.5 shrink-0 ${
                  isVertical ? "flex-col" : "flex-row"
                }`}
              >
                {DRAWING_TOOLS.map((tool) => {
                  const Icon = tool.icon;
                  const active = store.drawing_mode && store.active_tool === tool.id;
                  return (
                    <button
                      key={tool.id}
                      onClick={() => store.setTool(tool.id)}
                      className={`toolbar-btn p-1.5 rounded-lg ${
                        active
                          ? "bg-blue-600 text-white shadow-sm ring-1 ring-blue-400/70"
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
                      className={`w-4 h-4 rounded-full transition-transform duration-150 ${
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

              <div
                className={`flex items-center gap-0.5 shrink-0 ${
                  isVertical ? "flex-col" : "flex-row"
                }`}
              >
                {QUICK_WIDTHS.map((w) => {
                  const active = Math.abs(store.stroke_width - w.value) < 0.8;
                  return (
                    <button
                      key={w.value}
                      onClick={() => store.setStrokeWidth(w.value)}
                      className={`toolbar-btn w-6 h-6 rounded-lg flex items-center justify-center ${
                        active
                          ? "bg-blue-600/15 ring-1 ring-blue-500/80 dark:bg-blue-500/25 dark:ring-1 dark:ring-blue-400/80"
                          : "hover:bg-zinc-200/80 dark:hover:bg-white/10"
                      }`}
                      title={w.label}
                    >
                      <span
                        className={`${w.dot} rounded-full block ${
                          active ? "bg-blue-600 dark:bg-blue-300" : "bg-zinc-800 dark:bg-zinc-100"
                        }`}
                      />
                    </button>
                  );
                })}
              </div>

              {divider}

              <div
                className={`flex items-center gap-0.5 shrink-0 ${
                  isVertical ? "flex-col" : "flex-row"
                }`}
              >
                <button
                  onClick={() => store.undo()}
                  disabled={!store.can_undo}
                  className="toolbar-btn p-1.5 rounded-lg text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white disabled:opacity-30 disabled:pointer-events-none"
                  title={`撤销 (${undoKey})`}
                >
                  <Undo2 className="w-4 h-4" />
                </button>
                <button
                  onClick={() => store.redo()}
                  disabled={!store.can_redo}
                  className="toolbar-btn p-1.5 rounded-lg text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white disabled:opacity-30 disabled:pointer-events-none"
                  title={`重做 (${redoKey})`}
                >
                  <Redo2 className="w-4 h-4" />
                </button>
                <button
                  onClick={() => store.clear()}
                  disabled={store.annotation_count === 0}
                  className="toolbar-btn p-1.5 rounded-lg text-rose-600 hover:bg-rose-500/15 dark:text-rose-300 dark:hover:bg-rose-500/20 disabled:opacity-30 disabled:pointer-events-none"
                  title={`一键清屏 (${hk("clear", "Ctrl+Shift+C")})`}
                >
                  <Trash2 className="w-4 h-4" />
                </button>
              </div>
            </div>
          </div>
        </div>

        {/* Static Slot 2: Divider + Magnifier Toggle */}
        <div
          data-static-slot
          className={`flex items-center gap-1 shrink-0 ${
            isVertical ? "flex-col pt-1" : "flex-row pl-1"
          }`}
        >
          {divider}
          <button
            onClick={() => store.setZoomMode(zoomActive ? "off" : "local_lens")}
            className={`toolbar-btn p-1.5 rounded-lg ${
              zoomActive
                ? "bg-sky-100 text-sky-700 ring-1 ring-sky-500/60 dark:bg-sky-500/25 dark:text-sky-300 dark:ring-sky-400/60"
                : "text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
            }`}
            title={`局部浮动放大视窗 (${hk("toggle_local_zoom", "Ctrl+Shift+Z")} 开启/关闭，支持拖移、拉边角缩放与滚轮调倍率)`}
          >
            <Search className="w-4 h-4" />
          </button>
        </div>

        {/* Inline Expandable Drawer 2: Magnifier Controls */}
        <div
          className={`${drawerClass} shrink-0 ${zoomOpen ? "" : "pointer-events-none"}`}
          data-open={zoomOpen ? "true" : "false"}
        >
          <div className="island-drawer-inner">
            <div
              ref={zoomInnerRef}
              className={`island-drawer-content w-max h-max flex items-center whitespace-nowrap shrink-0 ${
                isVertical ? "flex-col pt-1" : "flex-row pl-1"
              }`}
            >
              <div
                className={`flex items-center gap-0.5 rounded-lg bg-sky-50/90 dark:bg-sky-950/80 border border-sky-300/80 dark:border-sky-400/40 px-1 py-0.5 ${
                  isVertical ? "flex-col" : "flex-row"
                }`}
              >
                <button
                  onClick={() => store.stepZoomFactor(-0.25)}
                  className="toolbar-btn p-1 rounded-md text-sky-700 hover:bg-sky-200/70 dark:text-sky-100 dark:hover:bg-sky-400/20"
                  title={`减小放大倍率 (${hk("zoom_out", "Ctrl+Shift+-")})`}
                >
                  <Minus className="w-3 h-3" />
                </button>
                <button
                  onClick={cycleZoomPreset}
                  className="toolbar-btn px-1 text-[11px] font-mono font-medium text-sky-800 hover:text-sky-950 dark:text-sky-100 dark:hover:text-white"
                  title="点击切换常用倍率 (1.5x–4.0x)，固定态下在放大区滚轮也可直接调节"
                >
                  {store.zoom_factor.toFixed(1)}x
                </button>
                <button
                  onClick={() => store.stepZoomFactor(0.25)}
                  className="toolbar-btn p-1 rounded-md text-sky-700 hover:bg-sky-200/70 dark:text-sky-100 dark:hover:bg-sky-400/20"
                  title={`增大放大倍率 (${hk("zoom_in", "Ctrl+Shift+=")})`}
                >
                  <Plus className="w-3 h-3" />
                </button>
                <button
                  onClick={() =>
                    store.setLensShape(
                      store.lens_shape === "rounded_rect" ? "circle" : "rounded_rect"
                    )
                  }
                  className="toolbar-btn flex items-center gap-1 px-1 py-0.5 rounded-md text-[10px] font-medium text-sky-800 hover:bg-sky-200/70 dark:text-sky-100 dark:hover:bg-sky-400/20 border-l border-sky-300/70 dark:border-sky-400/25 ml-0.5 pl-1.5"
                  title="切换放大视窗形状（圆角矩形支持自由宽高，圆形支持等比缩放）"
                >
                  {store.lens_shape === "rounded_rect" ? (
                    <>
                      <RectangleHorizontal className="w-3 h-3" />
                      {!isVertical && <span>矩形</span>}
                    </>
                  ) : (
                    <>
                      <Circle className="w-3 h-3" />
                      {!isVertical && <span>圆形</span>}
                    </>
                  )}
                </button>
                <button
                  onClick={() => store.setZoomLocked(!store.zoom_locked)}
                  className={`toolbar-btn flex items-center gap-0.5 px-1 py-0.5 rounded-md text-[10px] font-medium border-l border-sky-300/70 dark:border-sky-400/25 ml-0.5 pl-1.5 ${
                    store.zoom_locked
                      ? "bg-sky-200/75 text-sky-800 dark:bg-sky-500/30 dark:text-sky-50"
                      : "bg-teal-100 text-teal-700 dark:bg-teal-500/30 dark:text-teal-100"
                  }`}
                  title={
                    store.zoom_locked
                      ? `当前：固定视窗（点击切换为跟随光标，${hk("toggle_zoom_lock", "Ctrl+Alt+P")}）`
                      : `当前：跟随光标（点击切换为固定视窗，进入标注时自动固定，${hk("toggle_zoom_lock", "Ctrl+Alt+P")}）`
                  }
                >
                  {store.zoom_locked ? (
                    <>
                      <Pin className="w-3 h-3" />
                      {!isVertical && <span>固定</span>}
                    </>
                  ) : (
                    <>
                      <PinOff className="w-3 h-3" />
                      {!isVertical && <span>跟随</span>}
                    </>
                  )}
                </button>
                <button
                  onClick={() =>
                    store.setZoomCaptureMode(
                      store.zoom_capture_mode === "live_dxgi" ? "obs_snapshot" : "live_dxgi"
                    )
                  }
                  className={`toolbar-btn flex items-center gap-0.5 px-1 py-0.5 rounded-md text-[10px] font-medium border-l border-sky-300/70 dark:border-sky-400/25 ml-0.5 pl-1.5 ${
                    store.zoom_capture_mode === "live_dxgi"
                      ? "bg-sky-200/75 text-sky-800 dark:bg-sky-500/30 dark:text-sky-50"
                      : "bg-violet-100 text-violet-700 dark:bg-violet-500/35 dark:text-violet-100"
                  }`}
                  title={
                    store.zoom_capture_mode === "live_dxgi"
                      ? "当前：实时动态（60fps 实时刷新，适合本地演示或配合「直播共享窗口」）。点击切换为「录屏兼容」以便直接共享整个屏幕时观众可见"
                      : "当前：录屏兼容（静态快照，直接共享整个屏幕 / OBS 显示器采集时观众可见，画面变化后可点右侧刷新）。点击切换为「实时动态」"
                  }
                >
                  {store.zoom_capture_mode === "live_dxgi" ? (
                    <>
                      <Zap className="w-3 h-3" />
                      {!isVertical && <span>动态</span>}
                    </>
                  ) : (
                    <>
                      <Monitor className="w-3 h-3" />
                      {!isVertical && <span>录屏</span>}
                    </>
                  )}
                </button>
                {!store.freeze_enabled && store.zoom_capture_mode === "obs_snapshot" && (
                  <button
                    onClick={() => store.refreshZoomSnapshot()}
                    className="toolbar-btn p-1 rounded-md text-violet-700 hover:bg-violet-200/70 dark:text-violet-100 dark:hover:bg-violet-400/25"
                    title={`刷新放大底图 (${hk("refresh_zoom_snapshot", "Ctrl+Shift+R")})`}
                  >
                    <RefreshCw className="w-3 h-3" />
                  </button>
                )}
              </div>
            </div>
          </div>
        </div>

        {/* Static Slot 3: Freeze, Spotlight, Screenshot, Live Share, Anti-capture, Settings, Collapse */}
        <div
          data-static-slot
          className={`flex items-center gap-1 shrink-0 ${
            isVertical ? "flex-col pt-1" : "flex-row pl-1"
          }`}
        >
          <div
            className={`flex items-center gap-0.5 shrink-0 ${
              isVertical ? "flex-col" : "flex-row"
            }`}
          >
            <button
              onClick={() => store.setFreeze(!store.freeze_enabled)}
              className={`toolbar-btn p-1.5 rounded-lg ${
                store.freeze_enabled
                  ? "bg-amber-100 text-amber-700 ring-1 ring-amber-500/60 dark:bg-amber-500/25 dark:text-amber-300 dark:ring-amber-400/60"
                  : "text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
              }`}
              title={`一键定格画面 (${hk("toggle_freeze", "Ctrl+Shift+F")})`}
            >
              <Snowflake className="w-4 h-4" />
            </button>
            <button
              onClick={() => store.setSpotlightEnabled(!store.spotlight_enabled)}
              className={`toolbar-btn p-1.5 rounded-lg ${
                store.spotlight_enabled
                  ? "bg-violet-100 text-violet-700 ring-1 ring-violet-500/60 dark:bg-violet-500/25 dark:text-violet-300 dark:ring-violet-400/60"
                  : "text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
              }`}
              title={`聚光灯聚焦 (${hk("toggle_spotlight", "Ctrl+Shift+L")}，Ctrl+滚轮调大小)`}
            >
              <Sun className="w-4 h-4" />
            </button>
            <button
              onClick={() =>
                store.spotlight_locked ? store.unlockSpotlight() : store.startSpotlightBoxSelect()
              }
              className={`toolbar-btn p-1.5 rounded-lg ${
                store.spotlight_selecting
                  ? "bg-sky-600 text-white animate-pulse"
                  : store.spotlight_locked
                    ? "bg-violet-100 text-violet-800 ring-1 ring-violet-500/60 dark:bg-violet-600/35 dark:text-violet-200 dark:ring-violet-400/60"
                    : "text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
              }`}
              title={
                store.spotlight_locked
                  ? `点击恢复鼠标跟随聚光灯 (${hk("spotlight_box", "Ctrl+Alt+L")})`
                  : `框选固定聚光灯区域 (${hk("spotlight_box", "Ctrl+Alt+L")})`
              }
            >
              <Scan className="w-4 h-4" />
            </button>
          </div>

          {divider}

          <div
            className={`flex items-center gap-0.5 shrink-0 ${
              isVertical ? "flex-col" : "flex-row"
            }`}
          >
            <button
              onClick={() => store.takeScreenshot()}
              className={`toolbar-btn p-1.5 rounded-lg ${
                screenshotFlash
                  ? "bg-emerald-100 text-emerald-700 ring-1 ring-emerald-500/60 dark:bg-emerald-500/25 dark:text-emerald-300 dark:ring-emerald-400/60"
                  : "text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
              }`}
              title={
                store.last_screenshot_path
                  ? `一键带标注截图并复制到剪贴板 (${hk("screenshot", "Ctrl+Shift+S")})\n最近保存：${store.last_screenshot_path}`
                  : `一键带标注截图并复制到剪贴板 (${hk("screenshot", "Ctrl+Shift+S")})`
              }
            >
              {screenshotFlash ? <Check className="w-4 h-4" /> : <Camera className="w-4 h-4" />}
            </button>
            <button
              onClick={() => store.setLiveShareMode(liveActive ? "off" : "region")}
              className={`toolbar-btn p-1.5 rounded-lg ${
                liveActive
                  ? "bg-emerald-100 text-emerald-700 ring-1 ring-emerald-500/60 dark:bg-emerald-500/25 dark:text-emerald-300 dark:ring-emerald-400/60"
                  : "text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
              }`}
              title={
                liveActive
                  ? `关闭直播共享输出窗 (${hk("toggle_live_output", "Ctrl+Shift+O")})`
                  : `开启自定义区域画框 + 纯净直播合成输出窗 (${hk("toggle_live_output", "Ctrl+Shift+O")}，供 OBS/抖音窗口采集)`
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
          </div>

          {divider}

          <div
            className={`flex items-center gap-0.5 shrink-0 ${
              isVertical ? "flex-col" : "flex-row"
            }`}
          >
            <button
              onClick={() => store.setHideFromCapture(!store.hide_toolbar_from_capture)}
              className={`toolbar-btn p-1.5 rounded-lg ${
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
              className="toolbar-btn p-1.5 rounded-lg text-zinc-700 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-300 dark:hover:bg-white/10 dark:hover:text-white"
              title="打开设置中心与效果调参"
            >
              <Settings className="w-4 h-4" />
            </button>
            <button
              onClick={() => store.setCollapsed(true)}
              className="toolbar-btn p-1.5 rounded-lg text-zinc-500 hover:bg-zinc-200/80 hover:text-zinc-950 dark:text-zinc-400 dark:hover:bg-white/10 dark:hover:text-white"
              title="折叠工具条"
            >
              {isVertical ? (
                <ChevronUp className="w-4 h-4" />
              ) : (
                <ChevronLeft className="w-4 h-4" />
              )}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
};
