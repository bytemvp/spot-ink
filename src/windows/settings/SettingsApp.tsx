import React, { useEffect, useState } from "react";
import {
  AlertTriangle,
  AppWindow,
  ArrowDownToLine,
  Camera,
  Cast,
  FolderOpen,
  Keyboard,
  Monitor,
  Moon,
  Palette,
  Pin,
  PinOff,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  Sun,
  X,
  ZoomIn,
} from "lucide-react";
import { useMarkerStore } from "../../stores/useMarkerStore";

const HOTKEY_FIELDS: { action: string; desc: string }[] = [
  { action: "toggle_draw", desc: "切换「标注绘制」与「鼠标穿透」模式" },
  { action: "clear", desc: "一键清屏所有标注" },
  { action: "toggle_toolbar", desc: "显示 / 隐藏悬浮工具条" },
  { action: "toggle_local_zoom", desc: "开启 / 关闭「局部浮动放大视窗」" },
  { action: "zoom_in", desc: "增大放大倍率（1.25x–6.0x）" },
  { action: "zoom_out", desc: "减小放大倍率（1.25x–6.0x）" },
  { action: "toggle_zoom_lock", desc: "切换放大视窗「固定 / 跟随光标」" },
  { action: "refresh_zoom_snapshot", desc: "录屏兼容（静态快照）模式下刷新放大底图" },
  { action: "toggle_freeze", desc: "一键定格 / 恢复当前屏幕画面" },
  { action: "toggle_spotlight", desc: "开启 / 关闭聚光灯聚焦" },
  { action: "spotlight_box", desc: "框选固定聚光灯区域 / 恢复跟随" },
  { action: "toggle_live_output", desc: "开启 / 关闭「自定义区域画框 + 直播输出窗」" },
  { action: "screenshot", desc: "一键截取带放大/聚光灯/标注的纯净画面" },
];

const FIXED_INTERACTIONS = [
  { keys: "1 ~ 9（绘制态）", desc: "快速切换：1画笔 2荧光笔 3直线 4箭头 5矩形 6圆形 7橡皮擦 8激光笔 9序号气泡" },
  { keys: "Ctrl + Z / Ctrl + Y", desc: "绘制态内撤销 / 重做" },
  { keys: "Ctrl / Alt + 鼠标滚轮", desc: "固定放大视窗内直接滚轮调倍率；Ctrl 调倍率/半径/线宽；Alt+滚轮调放大视窗大小" },
  { keys: "绘制拖拽中右键", desc: "取消当前正在绘制的一笔草稿或视窗拖拽（不退出标注，防误触）" },
  { keys: "Esc", desc: "取消聚光灯框选（标注与放大视窗统一通过对应组合键或工具条按钮开关，防误触）" },
  { keys: "按住 Shift 拖拽", desc: "矩形变正方形、椭圆变正圆、直线/箭头吸附 45°" },
];

function formatKeyboardEventToCombo(e: KeyboardEvent): string | null {
  const mods: string[] = [];
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  if (e.metaKey) mods.push("Cmd");
  if (mods.length === 0) return null;

  const ignore = ["Control", "Shift", "Alt", "Meta"];
  if (ignore.includes(e.key)) return null;

  let keyToken: string | null = null;
  if (/^Key[A-Z]$/.test(e.code)) {
    keyToken = e.code.slice(3);
  } else if (/^Digit[0-9]$/.test(e.code)) {
    keyToken = e.code.slice(5);
  } else if (/^F([1-9]|1[0-2])$/.test(e.code)) {
    keyToken = e.code;
  } else {
    const map: Record<string, string> = {
      Equal: "=",
      Minus: "-",
      BracketLeft: "[",
      BracketRight: "]",
      Semicolon: ";",
      Quote: "'",
      Comma: ",",
      Period: ".",
      Slash: "/",
      Backslash: "\\",
      Backquote: "`",
      Space: "Space",
      Tab: "Tab",
      Insert: "Insert",
      Delete: "Delete",
      Home: "Home",
      End: "End",
      PageUp: "PageUp",
      PageDown: "PageDown",
    };
    keyToken = map[e.code] ?? null;
  }
  if (!keyToken) return null;
  return [...mods, keyToken].join("+");
}

export const SettingsApp: React.FC = () => {
  const store = useMarkerStore();
  const [recordingAction, setRecordingAction] = useState<string | null>(null);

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
    const onKeyDown = (e: KeyboardEvent) => {
      if (recordingAction) {
        e.preventDefault();
        e.stopPropagation();
        if (e.key === "Escape") {
          setRecordingAction(null);
          return;
        }
        const combo = formatKeyboardEventToCombo(e);
        if (combo) {
          store.setHotkey(recordingAction, combo);
          setRecordingAction(null);
        }
        return;
      }
      if (e.key === "Escape") {
        store.closeSettings();
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [recordingAction]);

  useEffect(() => {
    document.documentElement.classList.toggle("dark", store.theme !== "light");
  }, [store.theme]);

  const isDark = store.theme !== "light";

  return (
    <div className="h-screen w-screen flex flex-col bg-slate-50 dark:bg-zinc-950 text-zinc-900 dark:text-zinc-100 select-none overflow-hidden">
      <header className="shrink-0 flex items-center justify-between gap-3 border-b border-zinc-200 dark:border-white/10 px-5 py-3.5 bg-white dark:bg-zinc-950">
        <div className="min-w-0">
          <h1 className="text-lg font-semibold tracking-tight">SpotInk · 划重点 设置中心</h1>
          <p className="text-xs text-zinc-500 dark:text-zinc-400 mt-0.5">
            {store.platform === "macos"
              ? "macOS 屏幕标注与直播共享工具（自动记忆全部配置）"
              : "Windows 屏幕标注与直播共享工具（自动记忆全部配置）"}
          </p>
        </div>
        <div className="flex items-center gap-2 shrink-0">
          <span className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-xs whitespace-nowrap shrink-0 bg-emerald-50 text-emerald-700 border border-emerald-200 dark:bg-emerald-500/15 dark:text-emerald-300 dark:border-emerald-500/30">
            <ShieldCheck className="w-3.5 h-3.5 shrink-0" />
            {store.hide_toolbar_from_capture ? "工具条防入镜已开启" : "工具条未防入镜"}
          </span>
          <button
            onClick={() => store.setTheme(isDark ? "light" : "dark")}
            className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-xs whitespace-nowrap shrink-0 bg-zinc-100 hover:bg-zinc-200 text-zinc-800 border border-zinc-300 dark:bg-zinc-800 dark:hover:bg-zinc-700 dark:text-zinc-200 dark:border-white/10 transition-colors"
            title={isDark ? "当前：黑夜模式，点击切换为白天模式" : "当前：白天模式，点击切换为黑夜模式"}
          >
            {isDark ? (
              <>
                <Sun className="w-3.5 h-3.5 text-amber-400 shrink-0" />
                <span>白天</span>
              </>
            ) : (
              <>
                <Moon className="w-3.5 h-3.5 text-sky-600 shrink-0" />
                <span>黑夜</span>
              </>
            )}
          </button>
          <button
            onClick={() => store.setSettingsAlwaysOnTop(!store.settings_always_on_top)}
            className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-xs whitespace-nowrap shrink-0 bg-zinc-100 hover:bg-zinc-200 text-zinc-800 border border-zinc-300 dark:bg-zinc-800 dark:hover:bg-zinc-700 dark:text-zinc-200 dark:border-white/10 transition-colors"
            title={
              store.settings_always_on_top
                ? "当前：设置窗口已置顶，点击取消置顶"
                : "当前：设置窗口未置顶，点击置顶"
            }
          >
            {store.settings_always_on_top ? (
              <>
                <Pin className="w-3.5 h-3.5 text-emerald-500 shrink-0" />
                <span>已置顶</span>
              </>
            ) : (
              <>
                <PinOff className="w-3.5 h-3.5 text-zinc-500 dark:text-zinc-400 shrink-0" />
                <span>置顶</span>
              </>
            )}
          </button>
          <button
            onClick={() => store.closeSettings()}
            className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg text-xs whitespace-nowrap shrink-0 bg-zinc-100 hover:bg-zinc-200 text-zinc-800 border border-zinc-300 dark:bg-zinc-800 dark:hover:bg-zinc-700 dark:text-zinc-200 dark:border-white/10 transition-colors"
            title="关闭设置窗口 (Esc)"
          >
            <X className="w-3.5 h-3.5 shrink-0" />
            <span>关闭</span>
          </button>
        </div>
      </header>

      <main className="flex-1 min-h-0 overflow-y-auto px-5 py-4 space-y-4 settings-scroll">
        {store.platform === "macos" &&
          (!store.screen_recording_granted || !store.accessibility_granted) && (
            <section className="rounded-xl bg-amber-50 dark:bg-amber-500/10 border border-amber-300 dark:border-amber-500/35 p-4 space-y-2.5">
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2 text-sm font-medium text-amber-900 dark:text-amber-200">
                  <AlertTriangle className="w-4 h-4 text-amber-600 dark:text-amber-400 shrink-0" />
                  <span>macOS 系统权限引导（授予后功能完整生效）</span>
                </div>
                <button
                  onClick={() => store.checkPlatformPermissions()}
                  className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg text-xs whitespace-nowrap shrink-0 bg-white hover:bg-amber-100 text-amber-900 border border-amber-300 dark:bg-amber-950/60 dark:hover:bg-amber-900/60 dark:text-amber-200 dark:border-amber-500/40"
                >
                  <RefreshCw className="w-3 h-3" />
                  重新检测
                </button>
              </div>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-2 text-xs">
                <div className="flex items-center justify-between rounded-lg bg-white/80 dark:bg-zinc-900/60 border border-amber-200 dark:border-white/10 px-3 py-2">
                  <div>
                    <div className="font-medium text-zinc-900 dark:text-zinc-100">
                      屏幕录制 {store.screen_recording_granted ? "✅ 已授权" : "⚠️ 未授权"}
                    </div>
                    <div className="text-[11px] text-zinc-500 dark:text-zinc-400">
                      用于 60fps 实时缩放、定格、单窗采集与截图
                    </div>
                  </div>
                  {!store.screen_recording_granted && (
                    <button
                      onClick={() => store.openPermissionSettings("screen_recording")}
                      className="px-2 py-1 rounded-md text-[11px] whitespace-nowrap shrink-0 bg-amber-600 hover:bg-amber-500 text-white"
                    >
                      前往授权
                    </button>
                  )}
                </div>
                <div className="flex items-center justify-between rounded-lg bg-white/80 dark:bg-zinc-900/60 border border-amber-200 dark:border-white/10 px-3 py-2">
                  <div>
                    <div className="font-medium text-zinc-900 dark:text-zinc-100">
                      辅助功能 {store.accessibility_granted ? "✅ 已授权" : "⚠️ 未授权"}
                    </div>
                    <div className="text-[11px] text-zinc-500 dark:text-zinc-400">
                      用于穿透态全局快捷键与 Ctrl+滚轮调节
                    </div>
                  </div>
                  {!store.accessibility_granted && (
                    <button
                      onClick={() => store.openPermissionSettings("accessibility")}
                      className="px-2 py-1 rounded-md text-[11px] whitespace-nowrap shrink-0 bg-amber-600 hover:bg-amber-500 text-white"
                    >
                      前往授权
                    </button>
                  )}
                </div>
              </div>
            </section>
          )}

        {store.platform_notice && (
          <div className="rounded-xl bg-sky-50 dark:bg-sky-500/10 border border-sky-200 dark:border-sky-500/30 px-4 py-2.5 text-xs text-sky-800 dark:text-sky-200">
            {store.platform_notice}
          </div>
        )}

        {/* Monitor Selection */}
      <section className="rounded-xl bg-white dark:bg-zinc-900/70 border border-zinc-200 dark:border-white/10 p-4 space-y-3">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2 text-sm font-medium">
            <Monitor className="w-4 h-4 text-sky-500 dark:text-sky-400" />
            <span>目标标注显示器（多屏高 DPI 适配）</span>
          </div>
          <button
            onClick={() => store.refreshMonitors()}
            className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg text-xs bg-zinc-100 hover:bg-zinc-200 text-zinc-800 border border-zinc-300 dark:bg-zinc-800 dark:hover:bg-zinc-700 dark:text-zinc-200 dark:border-transparent transition-colors"
          >
            <RefreshCw className="w-3.5 h-3.5" />
            刷新显示器
          </button>
        </div>
        <div className="grid grid-cols-1 gap-2">
          {store.monitors.map((m) => {
            const active = m.id === store.active_monitor_id;
            return (
              <button
                key={m.id}
                onClick={() => store.selectMonitor(m.id)}
                className={`flex items-center justify-between px-3 py-2.5 rounded-lg border text-left transition-all ${
                  active
                    ? "bg-blue-50 border-blue-500 text-blue-950 dark:bg-blue-600/20 dark:border-blue-500/60 dark:text-white"
                    : "bg-zinc-50 border-zinc-200 text-zinc-700 hover:border-zinc-400 dark:bg-zinc-950/50 dark:border-white/10 dark:text-zinc-300 dark:hover:border-white/25"
                }`}
              >
                <div>
                  <div className="text-xs font-medium">{m.name}</div>
                  <div className="text-[11px] text-zinc-500 dark:text-zinc-400 mt-0.5">
                    坐标 ({m.x}, {m.y}) · 缩放 {Math.round(m.dpi_scale * 100)}%
                  </div>
                </div>
                {active && (
                  <span className="text-[11px] px-2 py-0.5 rounded bg-blue-600 dark:bg-blue-500 text-white">
                    当前画布
                  </span>
                )}
              </button>
            );
          })}
        </div>
      </section>

      {/* Live Share Output Mode (M3) */}
      <section className="rounded-xl bg-white dark:bg-zinc-900/70 border border-zinc-200 dark:border-white/10 p-4 space-y-3">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2 text-sm font-medium">
            <Cast className="w-4 h-4 text-emerald-600 dark:text-emerald-400" />
            <span>直播共享输出模式（OBS / 抖音窗口采集）</span>
          </div>
          {store.live_share_mode !== "off" && (
            <span className="text-[11px] px-2 py-0.5 rounded bg-emerald-100 text-emerald-700 border border-emerald-300 dark:bg-emerald-500/20 dark:text-emerald-300 dark:border-emerald-500/30">
              输出窗口运行中
            </span>
          )}
        </div>
        <p className="text-[11px] text-zinc-500 dark:text-zinc-400">
          开启后将弹出独立不透明合成窗口「SpotInk 直播共享输出」，在 OBS / 抖音直播伴侣中添加「窗口采集」选中即可屏蔽桌面其余隐私。
        </p>

        <div className="grid grid-cols-3 gap-2">
          {(
            [
              { id: "off", label: "关闭（显示器叠加）" },
              { id: "region", label: "自定义区域画框" },
              { id: "window", label: "单应用窗口绑定" },
            ] as const
          ).map((opt) => (
            <button
              key={opt.id}
              onClick={() => store.setLiveShareMode(opt.id)}
              className={`px-2.5 py-2 rounded-lg text-xs border transition-all ${
                store.live_share_mode === opt.id
                  ? "bg-emerald-50 border-emerald-500 text-emerald-800 font-medium dark:bg-emerald-600/25 dark:border-emerald-500/60 dark:text-emerald-200"
                  : "bg-zinc-50 border-zinc-200 text-zinc-700 hover:border-zinc-400 dark:bg-zinc-950/50 dark:border-white/10 dark:text-zinc-300 dark:hover:border-white/25"
              }`}
            >
              {opt.label}
            </button>
          ))}
        </div>

        {store.live_share_mode === "region" && (
          <div className="space-y-2.5 border-t border-zinc-200 dark:border-white/5 pt-2.5">
            <div className="flex items-center justify-between">
              <span className="text-xs text-zinc-700 dark:text-zinc-300">
                画框比例（当前 {store.region_rect.width}×{store.region_rect.height}）
              </span>
              <div className="flex gap-1.5">
                {(
                  [
                    { id: "landscape16x9", label: "16:9 横屏" },
                    { id: "portrait9x16", label: "9:16 抖音竖屏" },
                    { id: "free", label: "自由比例" },
                  ] as const
                ).map((opt) => (
                  <button
                    key={opt.id}
                    onClick={() => store.setRegionAspect(opt.id)}
                    className={`px-2.5 py-1 rounded-lg text-xs ${
                      store.region_aspect === opt.id
                        ? "bg-emerald-600 text-white"
                        : "bg-zinc-100 text-zinc-700 hover:bg-zinc-200 dark:bg-zinc-800 dark:text-zinc-300 dark:hover:bg-zinc-700"
                    }`}
                  >
                    {opt.label}
                  </button>
                ))}
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-1.5">
              <span className="text-[11px] text-zinc-500 dark:text-zinc-400 mr-1">常用分辨率预设：</span>
              {[
                { label: "1280×720 (16:9)", w: 1280, h: 720 },
                { label: "1920×1080 (16:9)", w: 1920, h: 1080 },
                { label: "540×960 (9:16)", w: 540, h: 960 },
                { label: "720×1280 (9:16)", w: 720, h: 1280 },
              ].map((p) => (
                <button
                  key={p.label}
                  onClick={() => store.setRegionPresetSize(p.w, p.h)}
                  className="px-2 py-0.5 rounded text-[11px] font-mono bg-zinc-100 text-zinc-700 hover:bg-zinc-200 dark:bg-zinc-800 dark:text-zinc-300 dark:hover:bg-zinc-700"
                >
                  {p.label}
                </button>
              ))}
            </div>
          </div>
        )}

        {store.live_share_mode === "window" && (
          <div className="space-y-2 border-t border-zinc-200 dark:border-white/5 pt-2.5">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-1.5 text-xs text-zinc-700 dark:text-zinc-300">
                <AppWindow className="w-3.5 h-3.5 text-emerald-600 dark:text-emerald-400" />
                <span>选择要绑定采集的应用窗口</span>
              </div>
              <button
                onClick={() => store.refreshWindowList()}
                className="inline-flex items-center gap-1 px-2 py-1 rounded-lg text-xs bg-zinc-100 hover:bg-zinc-200 text-zinc-800 border border-zinc-300 dark:bg-zinc-800 dark:hover:bg-zinc-700 dark:text-zinc-200 dark:border-transparent"
              >
                <RefreshCw className="w-3 h-3" />
                刷新窗口列表
              </button>
            </div>
            <div className="max-h-40 overflow-y-auto space-y-1 pr-1">
              {store.available_windows.length === 0 ? (
                <div className="text-xs text-zinc-500 py-2">未检测到可绑定的应用窗口，请点击刷新</div>
              ) : (
                store.available_windows.map((w) => {
                  const active = w.hwnd_raw === store.bound_window_hwnd;
                  return (
                    <button
                      key={w.hwnd_raw}
                      onClick={() => store.bindWindow(w.hwnd_raw)}
                      className={`w-full flex items-center justify-between px-2.5 py-1.5 rounded-lg border text-left text-xs transition-all ${
                        active
                          ? "bg-emerald-50 border-emerald-500 text-emerald-950 dark:bg-emerald-600/20 dark:border-emerald-500/60 dark:text-white"
                          : "bg-zinc-50 border-zinc-200 text-zinc-700 hover:border-zinc-400 dark:bg-zinc-950/50 dark:border-white/10 dark:text-zinc-300 dark:hover:border-white/25"
                      }`}
                    >
                      <div className="truncate pr-2">
                        <div className="truncate font-medium">{w.title}</div>
                        <div className="text-[10px] text-zinc-500 dark:text-zinc-400">
                          {w.process_name || "窗口"} · {w.width}×{w.height}
                        </div>
                      </div>
                      {active && (
                        <span className="text-[10px] px-1.5 py-0.5 rounded bg-emerald-600 dark:bg-emerald-500 text-white shrink-0">
                          已绑定
                        </span>
                      )}
                    </button>
                  );
                })
              )}
            </div>
          </div>
        )}

        {store.live_share_mode !== "off" && (
          <div className="flex flex-wrap gap-2 border-t border-zinc-200 dark:border-white/5 pt-2.5">
            <button
              onClick={() => store.sendLiveOutputToBottom()}
              className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-xs bg-zinc-100 hover:bg-zinc-200 text-zinc-800 border border-zinc-300 dark:bg-zinc-800 dark:hover:bg-zinc-700 dark:text-zinc-200 dark:border-white/10"
            >
              <ArrowDownToLine className="w-3.5 h-3.5 text-emerald-600 dark:text-emerald-400" />
              输出窗置底（单屏防遮挡）
            </button>
            <button
              onClick={() => store.resetLiveOutputPosition()}
              className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-xs bg-zinc-100 hover:bg-zinc-200 text-zinc-800 border border-zinc-300 dark:bg-zinc-800 dark:hover:bg-zinc-700 dark:text-zinc-200 dark:border-white/10"
            >
              <RotateCcw className="w-3.5 h-3.5" />
              重置输出窗位置
            </button>
          </div>
        )}
      </section>

      {/* Annotated Screenshot (M3) */}
      <section className="rounded-xl bg-white dark:bg-zinc-900/70 border border-zinc-200 dark:border-white/10 p-4 space-y-2.5">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2 text-sm font-medium">
            <Camera className="w-4 h-4 text-sky-500 dark:text-sky-400" />
            <span>一键带标注截图</span>
          </div>
          <div className="flex gap-1.5">
            <button
              onClick={() => store.takeScreenshot()}
              className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg text-xs bg-sky-600 hover:bg-sky-500 text-white"
            >
              <Camera className="w-3.5 h-3.5" />
              立即截图 ({store.hotkeys.screenshot || "Ctrl+Shift+S"})
            </button>
            <button
              onClick={() => store.openScreenshotFolder()}
              className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg text-xs bg-zinc-100 hover:bg-zinc-200 text-zinc-800 border border-zinc-300 dark:bg-zinc-800 dark:hover:bg-zinc-700 dark:text-zinc-200 dark:border-transparent"
            >
              <FolderOpen className="w-3.5 h-3.5" />
              打开截图目录
            </button>
          </div>
        </div>
        <div className="text-[11px] text-zinc-500 dark:text-zinc-400 truncate">
          {store.last_screenshot_path
            ? `已自动复制剪贴板并保存：${store.last_screenshot_path}`
            : "截图会自动合成底层画面、放大/聚光灯与全部标注，同步写入剪贴板与「图片/SpotInk」目录。"}
        </div>
      </section>

      {/* Zoom & Freeze Settings */}
      <section className="rounded-xl bg-white dark:bg-zinc-900/70 border border-zinc-200 dark:border-white/10 p-4 space-y-3">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2 text-sm font-medium">
            <ZoomIn className="w-4 h-4 text-sky-500 dark:text-sky-400" />
            <span>局部浮动放大视窗参数</span>
          </div>
          <span className="text-xs font-mono text-sky-600 dark:text-sky-300">{store.zoom_factor.toFixed(2)}x</span>
        </div>

        <div className="space-y-2">
          <div className="flex justify-between text-xs text-zinc-700 dark:text-zinc-300">
            <span>放大倍率（1.25x – 6.0x）</span>
            <span className="font-mono text-zinc-500 dark:text-zinc-400">{store.zoom_factor.toFixed(2)}x</span>
          </div>
          <div className="flex flex-wrap gap-1.5">
            {[1.5, 2.0, 2.5, 3.0, 4.0, 5.0].map((preset) => (
              <button
                key={preset}
                onClick={() => store.setZoomFactor(preset)}
                className={`px-2 py-0.5 rounded text-xs font-mono ${
                  Math.abs(store.zoom_factor - preset) < 0.05
                    ? "bg-sky-600 text-white"
                    : "bg-zinc-100 text-zinc-700 hover:bg-zinc-200 dark:bg-zinc-800 dark:text-zinc-300 dark:hover:bg-zinc-700"
                }`}
              >
                {preset.toFixed(1)}x
              </button>
            ))}
          </div>
          <input
            type="range"
            min={1.25}
            max={6.0}
            step={0.25}
            value={store.zoom_factor}
            onChange={(e) => store.setZoomFactor(parseFloat(e.target.value))}
            className="w-full accent-sky-500"
          />
        </div>

        <label className="flex items-center justify-between py-1 cursor-pointer">
          <div>
            <div className="text-xs font-medium text-zinc-800 dark:text-zinc-200">固定放大视窗位置（默认关闭，跟随鼠标）</div>
            <div className="text-[11px] text-zinc-500 dark:text-zinc-400">
              开启放大镜时默认跟随鼠标移动；勾选固定后可直接在屏幕上拖拽移动与拉边角调尺寸，进入标注时也会自动固定以便精准落笔
            </div>
          </div>
          <input
            type="checkbox"
            checked={store.zoom_locked}
            onChange={(e) => store.setZoomLocked(e.target.checked)}
            className="w-4 h-4 accent-sky-500"
          />
        </label>

        {store.lens_shape === "rounded_rect" ? (
          <div className="space-y-2">
            <div className="flex justify-between text-xs text-zinc-700 dark:text-zinc-300">
              <span>圆角矩形视窗尺寸（也可直接在屏幕上拖拽四边/四角）</span>
              <span className="font-mono text-zinc-500 dark:text-zinc-400">
                {Math.round(store.lens_width)} × {Math.round(store.lens_height)} px
              </span>
            </div>
            <div className="flex flex-wrap gap-1.5">
              {[
                { w: 360, h: 240, label: "小 (360×240)" },
                { w: 480, h: 320, label: "标准 (480×320)" },
                { w: 640, h: 420, label: "大 (640×420)" },
                { w: 800, h: 520, label: "宽屏 (800×520)" },
              ].map((preset) => (
                <button
                  key={preset.label}
                  onClick={() => store.setLensDimensions(preset.w, preset.h)}
                  className={`px-2 py-0.5 rounded text-xs font-mono ${
                    Math.abs(store.lens_width - preset.w) < 20 &&
                    Math.abs(store.lens_height - preset.h) < 20
                      ? "bg-sky-600 text-white"
                      : "bg-zinc-100 text-zinc-700 hover:bg-zinc-200 dark:bg-zinc-800 dark:text-zinc-300 dark:hover:bg-zinc-700"
                  }`}
                >
                  {preset.label}
                </button>
              ))}
            </div>
          </div>
        ) : (
          <div className="space-y-2">
            <div className="flex justify-between text-xs text-zinc-700 dark:text-zinc-300">
              <span>圆形放大镜直径（160 – 900 px，也可 Alt+滚轮或拖拽边缘调节）</span>
              <span className="font-mono text-zinc-500 dark:text-zinc-400">{Math.round(store.lens_size)} px</span>
            </div>
            <div className="flex flex-wrap gap-1.5">
              {[280, 380, 500, 640, 780].map((preset) => (
                <button
                  key={preset}
                  onClick={() => store.setLensSize(preset)}
                  className={`px-2 py-0.5 rounded text-xs font-mono ${
                    Math.abs(store.lens_size - preset) < 15
                      ? "bg-sky-600 text-white"
                      : "bg-zinc-100 text-zinc-700 hover:bg-zinc-200 dark:bg-zinc-800 dark:text-zinc-300 dark:hover:bg-zinc-700"
                  }`}
                >
                  {preset}px
                </button>
              ))}
            </div>
            <input
              type="range"
              min={160}
              max={900}
              step={20}
              value={store.lens_size}
              onChange={(e) => store.setLensSize(parseFloat(e.target.value))}
              className="w-full accent-sky-500"
            />
          </div>
        )}

        <div className="space-y-2 pt-2 border-t border-zinc-200 dark:border-white/5">
          <div className="flex items-center justify-between">
            <span className="text-xs font-medium text-zinc-800 dark:text-zinc-200">放大镜采集模式</span>
            <span className="text-[11px] text-zinc-500 dark:text-zinc-400">
              按使用场景切换：实时画面 vs 直接录屏可见
            </span>
          </div>
          <div className="grid grid-cols-2 gap-2">
            {(
              [
                {
                  id: "live_dxgi",
                  title: "实时动态（推荐）",
                  badge: "60fps 实时",
                  desc: "视频、滚动与动画实时放大；适合本地演示，或配合「直播共享窗口」供 OBS/抖音窗口采集。直接共享整个屏幕时会被防捕获隐藏。",
                  activeClass:
                    "bg-sky-50 border-sky-500 text-sky-900 dark:bg-sky-500/20 dark:border-sky-400/60 dark:text-sky-100",
                  badgeClass:
                    "bg-sky-600 text-white dark:bg-sky-500",
                },
                {
                  id: "obs_snapshot",
                  title: "录屏兼容（静态快照）",
                  badge: "全屏共享可见",
                  desc: "直接用 OBS 显示器采集或腾讯会议/飞书「共享整个屏幕」时选用，观众可直接看到放大镜与标注；画面变化后点刷新或按 Ctrl+Shift+R 更新。",
                  activeClass:
                    "bg-violet-50 border-violet-500 text-violet-900 dark:bg-violet-500/20 dark:border-violet-400/60 dark:text-violet-100",
                  badgeClass:
                    "bg-violet-600 text-white dark:bg-violet-500",
                },
              ] as const
            ).map((opt) => {
              const active = store.zoom_capture_mode === opt.id;
              return (
                <button
                  key={opt.id}
                  onClick={() => store.setZoomCaptureMode(opt.id)}
                  className={`p-2.5 rounded-lg border text-left transition-all space-y-1 ${
                    active
                      ? opt.activeClass
                      : "bg-zinc-50 border-zinc-200 text-zinc-700 hover:border-zinc-400 dark:bg-zinc-950/50 dark:border-white/10 dark:text-zinc-300 dark:hover:border-white/25"
                  }`}
                >
                  <div className="flex items-center justify-between gap-1.5">
                    <span className="text-xs font-medium">{opt.title}</span>
                    <span
                      className={`text-[10px] px-1.5 py-0.5 rounded shrink-0 ${
                        active
                          ? opt.badgeClass
                          : "bg-zinc-200 text-zinc-600 dark:bg-zinc-800 dark:text-zinc-400"
                      }`}
                    >
                      {opt.badge}
                    </span>
                  </div>
                  <p className="text-[11px] leading-relaxed text-zinc-500 dark:text-zinc-400">
                    {opt.desc}
                  </p>
                </button>
              );
            })}
          </div>
        </div>

        <div className="flex items-center justify-between pt-1">
          <span className="text-xs text-zinc-700 dark:text-zinc-300">放大视窗形状</span>
          <div className="flex gap-1.5">
            {(
              [
                { id: "rounded_rect", label: "圆角矩形（自由宽高）" },
                { id: "circle", label: "圆形" },
              ] as const
            ).map((opt) => (
              <button
                key={opt.id}
                onClick={() => store.setLensShape(opt.id)}
                className={`px-2.5 py-1 rounded-lg text-xs ${
                  store.lens_shape === opt.id
                    ? "bg-sky-600 text-white"
                    : "bg-zinc-100 text-zinc-700 hover:bg-zinc-200 dark:bg-zinc-800 dark:text-zinc-300 dark:hover:bg-zinc-700"
                }`}
              >
                {opt.label}
              </button>
            ))}
          </div>
        </div>
      </section>

      {/* Spotlight Settings */}
      <section className="rounded-xl bg-white dark:bg-zinc-900/70 border border-zinc-200 dark:border-white/10 p-4 space-y-3">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2 text-sm font-medium">
            <Sun className="w-4 h-4 text-violet-500 dark:text-violet-400" />
            <span>聚光灯（Spotlight）参数</span>
          </div>
          <div className="flex gap-1.5">
            <button
              onClick={() => store.startSpotlightBoxSelect()}
              className="px-2.5 py-1 rounded-lg text-xs bg-violet-100 text-violet-700 hover:bg-violet-200 border border-violet-300 dark:bg-violet-600/30 dark:text-violet-200 dark:hover:bg-violet-600/50 dark:border-violet-500/40"
            >
              框选固定区
            </button>
            {store.spotlight_locked && (
              <button
                onClick={() => store.unlockSpotlight()}
                className="px-2.5 py-1 rounded-lg text-xs bg-zinc-100 text-zinc-800 hover:bg-zinc-200 border border-zinc-300 dark:bg-zinc-800 dark:text-zinc-200 dark:hover:bg-zinc-700 dark:border-transparent"
              >
                恢复跟随
              </button>
            )}
          </div>
        </div>

        <div className="flex items-center justify-between">
          <span className="text-xs text-zinc-700 dark:text-zinc-300">聚光灯形状</span>
          <div className="flex gap-1.5">
            {(
              [
                { id: "circle", label: "圆形" },
                { id: "rect", label: "矩形" },
              ] as const
            ).map((opt) => (
              <button
                key={opt.id}
                onClick={() => store.setSpotlightShape(opt.id)}
                className={`px-2.5 py-1 rounded-lg text-xs ${
                  store.spotlight_shape === opt.id
                    ? "bg-violet-600 text-white"
                    : "bg-zinc-100 text-zinc-700 hover:bg-zinc-200 dark:bg-zinc-800 dark:text-zinc-300 dark:hover:bg-zinc-700"
                }`}
              >
                {opt.label}
              </button>
            ))}
          </div>
        </div>

        <div className="space-y-1">
          <div className="flex justify-between text-xs text-zinc-700 dark:text-zinc-300">
            <span>跟随半径</span>
            <span className="font-mono text-zinc-500 dark:text-zinc-400">{Math.round(store.spotlight_radius)} px</span>
          </div>
          <input
            type="range"
            min={50}
            max={520}
            step={10}
            value={store.spotlight_radius}
            onChange={(e) => store.setSpotlightRadius(parseFloat(e.target.value))}
            className="w-full accent-violet-500"
          />
        </div>

        <div className="space-y-1">
          <div className="flex justify-between text-xs text-zinc-700 dark:text-zinc-300">
            <span>周围遮罩压暗透明度</span>
            <span className="font-mono text-zinc-500 dark:text-zinc-400">
              {Math.round(store.spotlight_opacity * 100)}%
            </span>
          </div>
          <input
            type="range"
            min={0.2}
            max={0.92}
            step={0.04}
            value={store.spotlight_opacity}
            onChange={(e) => store.setSpotlightOpacity(parseFloat(e.target.value))}
            className="w-full accent-violet-500"
          />
        </div>

        <div className="space-y-1">
          <div className="flex justify-between text-xs text-zinc-700 dark:text-zinc-300">
            <span>边缘羽化柔和度</span>
            <span className="font-mono text-zinc-500 dark:text-zinc-400">{Math.round(store.spotlight_feather)} px</span>
          </div>
          <input
            type="range"
            min={0}
            max={120}
            step={4}
            value={store.spotlight_feather}
            onChange={(e) => store.setSpotlightFeather(parseFloat(e.target.value))}
            className="w-full accent-violet-500"
          />
        </div>
      </section>

      {/* Behavior & Live Streaming */}
      <section className="rounded-xl bg-white dark:bg-zinc-900/70 border border-zinc-200 dark:border-white/10 p-4 space-y-3">
        <h2 className="text-sm font-medium">直播兼容与交互行为</h2>

        <label className="flex items-center justify-between py-1 cursor-pointer">
          <div>
            <div className="text-xs font-medium text-zinc-800 dark:text-zinc-200">
              悬浮工具条防入镜（WDA_EXCLUDEFROMCAPTURE）
            </div>
            <div className="text-[11px] text-zinc-500 dark:text-zinc-400">
              开启后，OBS / 抖音直播伴侣显示器采集时仅主播可见工具条，观众画面纯净无遮挡
            </div>
          </div>
          <input
            type="checkbox"
            checked={store.hide_toolbar_from_capture}
            onChange={(e) => store.setHideFromCapture(e.target.checked)}
            className="w-4 h-4 accent-blue-500"
          />
        </label>

        <label className="flex items-center justify-between py-1 cursor-pointer border-t border-zinc-200 dark:border-white/5 pt-2.5">
          <div>
            <div className="text-xs font-medium text-zinc-800 dark:text-zinc-200">切回鼠标穿透时自动清屏</div>
            <div className="text-[11px] text-zinc-500 dark:text-zinc-400">
              默认关闭（保留屏幕上已画标注）；开启后每次切回鼠标操作会自动清空画布
            </div>
          </div>
          <input
            type="checkbox"
            checked={store.auto_clear_on_click_through}
            onChange={(e) => store.setAutoClear(e.target.checked)}
            className="w-4 h-4 accent-blue-500"
          />
        </label>

        <div className="flex items-center justify-between border-t border-zinc-200 dark:border-white/5 pt-2.5">
          <div>
            <div className="text-xs font-medium text-zinc-800 dark:text-zinc-200">悬浮工具条排列方向</div>
            <div className="text-[11px] text-zinc-500 dark:text-zinc-400">支持横排胶囊或竖排侧边栏吸附</div>
          </div>
          <div className="flex gap-1.5">
            {(["horizontal", "vertical"] as const).map((dir) => (
              <button
                key={dir}
                onClick={() => store.setOrientation(dir)}
                className={`px-2.5 py-1 rounded-lg text-xs ${
                  store.orientation === dir
                    ? "bg-blue-600 text-white"
                    : "bg-zinc-100 text-zinc-700 hover:bg-zinc-200 dark:bg-zinc-800 dark:text-zinc-300 dark:hover:bg-zinc-700"
                }`}
              >
                {dir === "horizontal" ? "横排" : "竖排"}
              </button>
            ))}
          </div>
        </div>

        <label className="flex items-center justify-between py-1 cursor-pointer border-t border-zinc-200 dark:border-white/5 pt-2.5">
          <div>
            <div className="text-xs font-medium text-zinc-800 dark:text-zinc-200">开机自动启动（Windows 当前用户）</div>
            <div className="text-[11px] text-zinc-500 dark:text-zinc-400">
              开启后将在用户登录 Windows 时静默启动并在系统托盘待命
            </div>
          </div>
          <input
            type="checkbox"
            checked={store.launch_at_startup}
            onChange={(e) => store.setLaunchAtStartup(e.target.checked)}
            className="w-4 h-4 accent-blue-500"
          />
        </label>

        <div className="flex flex-wrap gap-2 border-t border-zinc-200 dark:border-white/5 pt-2.5">
          <button
            onClick={() => store.resetToolbarPosition()}
            className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-xs bg-zinc-100 hover:bg-zinc-200 text-zinc-800 border border-zinc-300 dark:bg-zinc-800 dark:hover:bg-zinc-700 dark:text-zinc-200 dark:border-white/10"
          >
            <RotateCcw className="w-3.5 h-3.5" />
            重置工具条位置
          </button>
          <button
            onClick={() => store.openConfigFolder()}
            className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-xs bg-zinc-100 hover:bg-zinc-200 text-zinc-800 border border-zinc-300 dark:bg-zinc-800 dark:hover:bg-zinc-700 dark:text-zinc-200 dark:border-white/10"
          >
            <FolderOpen className="w-3.5 h-3.5" />
            打开配置目录
          </button>
          <button
            onClick={() => store.resetAllConfig()}
            className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-xs bg-rose-50 hover:bg-rose-100 text-rose-700 border border-rose-300 dark:bg-rose-600/20 dark:hover:bg-rose-600/35 dark:text-rose-200 dark:border-rose-500/30"
          >
            恢复全部默认配置
          </button>
        </div>
      </section>

      {/* Custom Palette & Default Stroke Settings (M4) */}
      <section className="rounded-xl bg-white dark:bg-zinc-900/70 border border-zinc-200 dark:border-white/10 p-4 space-y-3">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2 text-sm font-medium">
            <Palette className="w-4 h-4 text-amber-500 dark:text-amber-400" />
            <span>自定义色板与默认线宽</span>
          </div>
          <button
            onClick={() => store.resetPalette()}
            className="inline-flex items-center gap-1 px-2 py-1 rounded-lg text-xs bg-zinc-100 hover:bg-zinc-200 text-zinc-800 border border-zinc-300 dark:bg-zinc-800 dark:hover:bg-zinc-700 dark:text-zinc-200 dark:border-transparent"
          >
            <RotateCcw className="w-3 h-3" />
            恢复默认色板
          </button>
        </div>

        <div className="flex items-center justify-between">
          <span className="text-xs text-zinc-700 dark:text-zinc-300">工具条 6 组快捷配色（点击色块自定义）</span>
          <div className="flex items-center gap-2">
            {store.palette.map((hex, idx) => (
              <label
                key={idx}
                className="relative cursor-pointer group"
                title={`色槽 ${idx + 1}：${hex}`}
              >
                <span
                  className="block w-6 h-6 rounded-full ring-1 ring-black/20 dark:ring-white/25 group-hover:scale-110 transition-transform"
                  style={{ backgroundColor: hex }}
                />
                <input
                  type="color"
                  value={hex.slice(0, 7)}
                  onChange={(e) => store.setPaletteColor(idx, e.target.value)}
                  className="sr-only"
                />
              </label>
            ))}
          </div>
        </div>

        <div className="space-y-1">
          <div className="flex justify-between text-xs text-zinc-700 dark:text-zinc-300">
            <span>画笔 / 图形默认粗细</span>
            <span className="font-mono text-zinc-500 dark:text-zinc-400">{store.stroke_width.toFixed(1)} px</span>
          </div>
          <input
            type="range"
            min={1}
            max={16}
            step={0.5}
            value={store.stroke_width}
            onChange={(e) => store.setStrokeWidth(parseFloat(e.target.value))}
            className="w-full accent-blue-500"
          />
        </div>

        <div className="space-y-1">
          <div className="flex justify-between text-xs text-zinc-700 dark:text-zinc-300">
            <span>荧光笔默认宽度</span>
            <span className="font-mono text-zinc-500 dark:text-zinc-400">{Math.round(store.highlighter_width)} px</span>
          </div>
          <input
            type="range"
            min={8}
            max={40}
            step={2}
            value={store.highlighter_width}
            onChange={(e) => store.setHighlighterWidth(parseFloat(e.target.value))}
            className="w-full accent-amber-500"
          />
        </div>
      </section>

      {/* Customizable Global Hotkeys + Conflict Detection (M4) */}
      <section className="rounded-xl bg-white dark:bg-zinc-900/70 border border-zinc-200 dark:border-white/10 p-4 space-y-2.5">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2 text-sm font-medium">
            <Keyboard className="w-4 h-4 text-sky-500 dark:text-sky-400" />
            <span>全局快捷键自定义（点击按钮后按下组合键）</span>
          </div>
          <button
            onClick={() => store.resetHotkeys()}
            className="inline-flex items-center gap-1 px-2 py-1 rounded-lg text-xs bg-zinc-100 hover:bg-zinc-200 text-zinc-800 border border-zinc-300 dark:bg-zinc-800 dark:hover:bg-zinc-700 dark:text-zinc-200 dark:border-transparent"
          >
            <RotateCcw className="w-3 h-3" />
            恢复默认快捷键
          </button>
        </div>

        {store.hotkey_error && (
          <div className="rounded-lg bg-rose-50 border border-rose-300 px-3 py-2 text-xs text-rose-700 dark:bg-rose-500/15 dark:border-rose-500/35 dark:text-rose-200 flex items-center gap-2">
            <AlertTriangle className="w-4 h-4 shrink-0 text-rose-500 dark:text-rose-400" />
            <span>{store.hotkey_error}</span>
          </div>
        )}

        <div className="grid grid-cols-1 gap-1">
          {HOTKEY_FIELDS.map((field) => {
            const combo = store.hotkeys[field.action] || "未绑定";
            const conflict = store.hotkey_conflicts[field.action];
            const isRecording = recordingAction === field.action;
            return (
              <div
                key={field.action}
                className="flex items-center justify-between text-xs py-1.5 border-b border-zinc-200 dark:border-white/5 last:border-0"
              >
                <div className="pr-2">
                  <div className="text-zinc-800 dark:text-zinc-200">{field.desc}</div>
                  {conflict && (
                    <div className="text-[11px] text-amber-700 dark:text-amber-300 mt-0.5 flex items-center gap-1">
                      <AlertTriangle className="w-3 h-3" />
                      <span>{conflict}</span>
                    </div>
                  )}
                </div>
                <button
                  onClick={() => setRecordingAction(isRecording ? null : field.action)}
                  className={`px-2.5 py-1 rounded-lg font-mono text-[11px] border shrink-0 transition-all ${
                    isRecording
                      ? "bg-sky-600 text-white border-sky-400 animate-pulse"
                      : conflict
                        ? "bg-amber-50 text-amber-800 border-amber-300 hover:bg-amber-100 dark:bg-amber-500/15 dark:text-amber-200 dark:border-amber-500/40 dark:hover:bg-amber-500/25"
                        : "bg-zinc-100 text-zinc-800 border-zinc-300 hover:bg-zinc-200 dark:bg-zinc-800 dark:text-zinc-200 dark:border-white/10 dark:hover:bg-zinc-700"
                  }`}
                  title="点击后按下含 Ctrl/Alt/Shift/Cmd 的新组合键，按 Esc 取消录入"
                >
                  {isRecording ? "请按组合键 (Esc 取消)..." : combo}
                </button>
              </div>
            );
          })}
        </div>

        <div className="border-t border-zinc-200 dark:border-white/10 pt-2.5 space-y-1">
          <div className="text-[11px] font-medium text-zinc-500 dark:text-zinc-400 mb-1">绘制态内置固定交互</div>
          {FIXED_INTERACTIONS.map((s) => {
            const keysLabel =
              store.platform === "macos" && s.keys.startsWith("Ctrl + Z")
                ? "Cmd + Z / Cmd + Shift + Z"
                : s.keys;
            return (
              <div
                key={s.keys}
                className="flex items-center justify-between text-[11px] py-0.5 text-zinc-500 dark:text-zinc-400"
              >
                <span>{s.desc}</span>
                <kbd className="px-2 py-0.5 rounded bg-zinc-100 text-zinc-700 font-mono border border-zinc-300 dark:bg-zinc-900 dark:text-zinc-300 dark:border-white/10 shrink-0 ml-2">
                  {keysLabel}
                </kbd>
              </div>
            );
          })}
        </div>
      </section>
      </main>
    </div>
  );
};
