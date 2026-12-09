#[cfg(target_os = "windows")]
use crate::state::WM_APP_WHEEL_ADJUST;
use std::collections::BTreeMap;
#[cfg(target_os = "windows")]
use std::sync::atomic::{AtomicIsize, Ordering};
#[cfg(target_os = "windows")]
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
#[cfg(target_os = "windows")]
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL,
    MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VK_CONTROL, VK_ESCAPE, VK_MENU,
};
#[cfg(target_os = "windows")]
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, PostMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK,
    MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_MOUSEWHEEL,
};

#[cfg(target_os = "windows")]
pub const HK_TOGGLE_DRAW: i32 = 1001;
#[cfg(target_os = "windows")]
pub const HK_CLEAR: i32 = 1002;
#[cfg(target_os = "windows")]
pub const HK_TOGGLE_TOOLBAR: i32 = 1003;
#[cfg(target_os = "windows")]
pub const HK_TOGGLE_LOCAL_ZOOM: i32 = 1004;
#[cfg(target_os = "windows")]
pub const HK_TOGGLE_FREEZE: i32 = 1006;
#[cfg(target_os = "windows")]
pub const HK_TOGGLE_SPOTLIGHT: i32 = 1007;
#[cfg(target_os = "windows")]
pub const HK_SPOTLIGHT_BOX: i32 = 1008;
#[cfg(target_os = "windows")]
pub const HK_ZOOM_IN: i32 = 1009;
#[cfg(target_os = "windows")]
pub const HK_ZOOM_OUT: i32 = 1010;
#[cfg(target_os = "windows")]
pub const HK_TOGGLE_ZOOM_LOCK: i32 = 1011;
#[cfg(target_os = "windows")]
pub const HK_REFRESH_ZOOM_SNAPSHOT: i32 = 1012;
#[cfg(target_os = "windows")]
pub const HK_TOGGLE_LIVE_OUTPUT: i32 = 1013;
#[cfg(target_os = "windows")]
pub const HK_SCREENSHOT: i32 = 1014;

// Drawing-mode-only hotkeys (registered only while drawing mode is active so we never
// intercept Ctrl+Z / 1-7 / Esc inside normal applications).
#[cfg(target_os = "windows")]
pub const HK_UNDO: i32 = 2001;
#[cfg(target_os = "windows")]
pub const HK_REDO: i32 = 2002;
#[cfg(target_os = "windows")]
pub const HK_ESC: i32 = 2003;
#[cfg(target_os = "windows")]
pub const HK_TOOL_1: i32 = 2011;
#[cfg(target_os = "windows")]
pub const HK_TOOL_2: i32 = 2012;
#[cfg(target_os = "windows")]
pub const HK_TOOL_3: i32 = 2013;
#[cfg(target_os = "windows")]
pub const HK_TOOL_4: i32 = 2014;
#[cfg(target_os = "windows")]
pub const HK_TOOL_5: i32 = 2015;
#[cfg(target_os = "windows")]
pub const HK_TOOL_6: i32 = 2016;
#[cfg(target_os = "windows")]
pub const HK_TOOL_7: i32 = 2017;
#[cfg(target_os = "windows")]
pub const HK_TOOL_8: i32 = 2018;
#[cfg(target_os = "windows")]
pub const HK_TOOL_9: i32 = 2019;

pub struct HotkeyActionMeta {
    #[cfg(target_os = "windows")]
    pub id: i32,
    pub action: &'static str,
    pub default_combo: &'static str,
}

pub const HOTKEY_ACTIONS: &[HotkeyActionMeta] = &[
    HotkeyActionMeta {
        #[cfg(target_os = "windows")]
        id: HK_TOGGLE_DRAW,
        action: "toggle_draw",
        default_combo: "Ctrl+Shift+D",
    },
    HotkeyActionMeta {
        #[cfg(target_os = "windows")]
        id: HK_CLEAR,
        action: "clear",
        default_combo: "Ctrl+Shift+C",
    },
    HotkeyActionMeta {
        #[cfg(target_os = "windows")]
        id: HK_TOGGLE_TOOLBAR,
        action: "toggle_toolbar",
        default_combo: "Ctrl+Shift+H",
    },
    HotkeyActionMeta {
        #[cfg(target_os = "windows")]
        id: HK_TOGGLE_LOCAL_ZOOM,
        action: "toggle_local_zoom",
        default_combo: "Ctrl+Shift+Z",
    },
    HotkeyActionMeta {
        #[cfg(target_os = "windows")]
        id: HK_ZOOM_IN,
        action: "zoom_in",
        default_combo: "Ctrl+Shift+=",
    },
    HotkeyActionMeta {
        #[cfg(target_os = "windows")]
        id: HK_ZOOM_OUT,
        action: "zoom_out",
        default_combo: "Ctrl+Shift+-",
    },
    HotkeyActionMeta {
        #[cfg(target_os = "windows")]
        id: HK_TOGGLE_ZOOM_LOCK,
        action: "toggle_zoom_lock",
        default_combo: "Ctrl+Alt+P",
    },
    HotkeyActionMeta {
        #[cfg(target_os = "windows")]
        id: HK_REFRESH_ZOOM_SNAPSHOT,
        action: "refresh_zoom_snapshot",
        default_combo: "Ctrl+Shift+R",
    },
    HotkeyActionMeta {
        #[cfg(target_os = "windows")]
        id: HK_TOGGLE_FREEZE,
        action: "toggle_freeze",
        default_combo: "Ctrl+Shift+F",
    },
    HotkeyActionMeta {
        #[cfg(target_os = "windows")]
        id: HK_TOGGLE_SPOTLIGHT,
        action: "toggle_spotlight",
        default_combo: "Ctrl+Shift+L",
    },
    HotkeyActionMeta {
        #[cfg(target_os = "windows")]
        id: HK_SPOTLIGHT_BOX,
        action: "spotlight_box",
        default_combo: "Ctrl+Alt+L",
    },
    HotkeyActionMeta {
        #[cfg(target_os = "windows")]
        id: HK_TOGGLE_LIVE_OUTPUT,
        action: "toggle_live_output",
        default_combo: "Ctrl+Shift+O",
    },
    HotkeyActionMeta {
        #[cfg(target_os = "windows")]
        id: HK_SCREENSHOT,
        action: "screenshot",
        default_combo: "Ctrl+Shift+S",
    },
];

pub fn default_hotkey_map() -> BTreeMap<String, String> {
    HOTKEY_ACTIONS
        .iter()
        .map(|m| (m.action.to_string(), m.default_combo.to_string()))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HotkeyModifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub cmd: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedHotkey {
    pub modifiers: HotkeyModifiers,
    pub vk: u32,
    pub canonical: String,
}

#[cfg(target_os = "windows")]
impl ParsedHotkey {
    pub fn win32_modifiers(&self) -> HOT_KEY_MODIFIERS {
        let mut mods = MOD_NOREPEAT;
        if self.modifiers.ctrl {
            mods |= MOD_CONTROL;
        }
        if self.modifiers.alt {
            mods |= MOD_ALT;
        }
        if self.modifiers.shift {
            mods |= MOD_SHIFT;
        }
        if self.modifiers.cmd {
            mods |= MOD_WIN;
        }
        mods
    }
}

fn parse_key_token(tok: &str) -> Option<(u32, String)> {
    let upper = tok.trim().to_ascii_uppercase();
    if upper.len() == 1 {
        let b = upper.as_bytes()[0];
        if b.is_ascii_alphabetic() || b.is_ascii_digit() {
            return Some((b as u32, upper));
        }
        return match b {
            b'=' | b'+' => Some((0xBB, "=".to_string())),
            b'-' | b'_' => Some((0xBD, "-".to_string())),
            b'[' => Some((0xDB, "[".to_string())),
            b']' => Some((0xDD, "]".to_string())),
            b';' => Some((0xBA, ";".to_string())),
            b'\'' => Some((0xDE, "'".to_string())),
            b',' => Some((0xBC, ",".to_string())),
            b'.' => Some((0xBE, ".".to_string())),
            b'/' => Some((0xBF, "/".to_string())),
            b'\\' => Some((0xDC, "\\".to_string())),
            b'`' => Some((0xC0, "`".to_string())),
            _ => None,
        };
    }

    if let Some(num) = upper.strip_prefix('F') {
        if let Ok(n) = num.parse::<u32>() {
            if (1..=12).contains(&n) {
                return Some((0x70 + (n - 1), format!("F{}", n)));
            }
        }
    }

    match upper.as_str() {
        "PLUS" | "EQUAL" => Some((0xBB, "=".to_string())),
        "MINUS" => Some((0xBD, "-".to_string())),
        "SPACE" => Some((0x20, "Space".to_string())),
        "TAB" => Some((0x09, "Tab".to_string())),
        "INSERT" | "INS" => Some((0x2D, "Insert".to_string())),
        "DELETE" | "DEL" => Some((0x2E, "Delete".to_string())),
        "HOME" => Some((0x24, "Home".to_string())),
        "END" => Some((0x23, "End".to_string())),
        "PAGEUP" | "PGUP" => Some((0x21, "PageUp".to_string())),
        "PAGEDOWN" | "PGDN" => Some((0x22, "PageDown".to_string())),
        _ => None,
    }
}

/// Parses a human-readable hotkey combo such as `"Ctrl+Shift+D"` or `"Ctrl+Alt+F9"`.
pub fn parse_hotkey_combo(input: &str) -> Result<ParsedHotkey, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("快捷键不能为空".to_string());
    }

    let mut has_ctrl = false;
    let mut has_alt = false;
    let mut has_shift = false;
    let mut has_cmd = false;
    let mut key: Option<(u32, String)> = None;

    for raw_part in trimmed.split('+') {
        let part = raw_part.trim();
        if part.is_empty() {
            continue;
        }
        match part.to_ascii_uppercase().as_str() {
            "CTRL" | "CONTROL" => has_ctrl = true,
            "ALT" | "OPTION" | "OPT" | "MENU" => has_alt = true,
            "SHIFT" => has_shift = true,
            "CMD" | "COMMAND" | "META" | "SUPER" | "WIN" => has_cmd = true,
            _ => {
                if key.is_some() {
                    return Err("快捷键只能包含一个主键".to_string());
                }
                key = Some(
                    parse_key_token(part)
                        .ok_or_else(|| format!("不支持的按键：{}", part))?,
                );
            }
        }
    }

    if !has_ctrl && !has_alt && !has_shift && !has_cmd {
        return Err("全局快捷键至少需要包含 Ctrl / Alt / Shift / Cmd 中的一个修饰键".to_string());
    }
    let (vk, key_label) = key.ok_or_else(|| "请按下有效的主按键（例如 A-Z、0-9、F1-F12）".to_string())?;

    let modifiers = HotkeyModifiers {
        ctrl: has_ctrl,
        alt: has_alt,
        shift: has_shift,
        cmd: has_cmd,
    };
    let mut parts: Vec<String> = Vec::new();
    if has_ctrl {
        parts.push("Ctrl".to_string());
    }
    if has_alt {
        parts.push("Alt".to_string());
    }
    if has_shift {
        parts.push("Shift".to_string());
    }
    if has_cmd {
        parts.push("Cmd".to_string());
    }
    parts.push(key_label);

    Ok(ParsedHotkey {
        modifiers,
        vk,
        canonical: parts.join("+"),
    })
}

/// Validates `new_combo` for `action` against existing `bindings`, returning the normalized combo
/// string or a user-facing conflict/format error message.
pub fn validate_hotkey_change(
    bindings: &BTreeMap<String, String>,
    action: &str,
    new_combo: &str,
) -> Result<String, String> {
    if !HOTKEY_ACTIONS.iter().any(|m| m.action == action) {
        return Err(format!("未知快捷键动作：{}", action));
    }
    let parsed = parse_hotkey_combo(new_combo)?;

    for meta in HOTKEY_ACTIONS {
        if meta.action == action {
            continue;
        }
        let other_combo = bindings
            .get(meta.action)
            .map(String::as_str)
            .unwrap_or(meta.default_combo);
        if let Ok(other_parsed) = parse_hotkey_combo(other_combo) {
            if other_parsed.modifiers == parsed.modifiers && other_parsed.vk == parsed.vk {
                return Err(format!(
                    "快捷键 {} 与已有功能冲突，请更换其他组合键",
                    parsed.canonical
                ));
            }
        }
    }

    Ok(parsed.canonical)
}

#[cfg(target_os = "windows")]
static WHEEL_HOOK_HANDLE: AtomicIsize = AtomicIsize::new(0);
#[cfg(target_os = "windows")]
static WHEEL_TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
#[cfg(target_os = "windows")]
static LENS_DIRECT_WHEEL_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
#[cfg(target_os = "windows")]
static LENS_BOUNDS_IS_CIRCLE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
#[cfg(target_os = "windows")]
static LENS_BOUNDS_LEFT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
#[cfg(target_os = "windows")]
static LENS_BOUNDS_TOP: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
#[cfg(target_os = "windows")]
static LENS_BOUNDS_RIGHT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
#[cfg(target_os = "windows")]
static LENS_BOUNDS_BOTTOM: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

#[cfg(target_os = "windows")]
pub fn update_lens_direct_wheel_bounds(
    active: bool,
    is_circle: bool,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
) {
    LENS_DIRECT_WHEEL_ACTIVE.store(active, Ordering::SeqCst);
    LENS_BOUNDS_IS_CIRCLE.store(is_circle, Ordering::SeqCst);
    LENS_BOUNDS_LEFT.store(left, Ordering::SeqCst);
    LENS_BOUNDS_TOP.store(top, Ordering::SeqCst);
    LENS_BOUNDS_RIGHT.store(right, Ordering::SeqCst);
    LENS_BOUNDS_BOTTOM.store(bottom, Ordering::SeqCst);
}

#[cfg(target_os = "windows")]
fn is_point_in_lens_direct_wheel(x: i32, y: i32) -> bool {
    if !LENS_DIRECT_WHEEL_ACTIVE.load(Ordering::SeqCst) {
        return false;
    }
    let left = LENS_BOUNDS_LEFT.load(Ordering::SeqCst);
    let top = LENS_BOUNDS_TOP.load(Ordering::SeqCst);
    let right = LENS_BOUNDS_RIGHT.load(Ordering::SeqCst);
    let bottom = LENS_BOUNDS_BOTTOM.load(Ordering::SeqCst);
    if x < left || x > right || y < top || y > bottom {
        return false;
    }
    if LENS_BOUNDS_IS_CIRCLE.load(Ordering::SeqCst) {
        let cx = (left + right) as f32 * 0.5;
        let cy = (top + bottom) as f32 * 0.5;
        let rx = ((right - left) as f32 * 0.5).max(1.0);
        let ry = ((bottom - top) as f32 * 0.5).max(1.0);
        let nx = (x as f32 - cx) / rx;
        let ny = (y as f32 - cy) / ry;
        return nx * nx + ny * ny <= 1.0;
    }
    true
}

/// Registers all global hotkeys from `bindings` and returns any OS-level conflicts (`action -> msg`).
#[cfg(target_os = "windows")]
pub fn register_global_hotkeys(
    hwnd: HWND,
    bindings: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    unregister_global_hotkeys(hwnd);
    let mut conflicts = BTreeMap::new();
    unsafe {
        for meta in HOTKEY_ACTIONS {
            let combo = bindings
                .get(meta.action)
                .map(String::as_str)
                .unwrap_or(meta.default_combo);
            let parsed = parse_hotkey_combo(combo)
                .or_else(|_| parse_hotkey_combo(meta.default_combo));
            if let Ok(p) = parsed {
                if RegisterHotKey(hwnd, meta.id, p.win32_modifiers(), p.vk).is_err() {
                    conflicts.insert(
                        meta.action.to_string(),
                        format!("{} 已被系统或其他软件占用", p.canonical),
                    );
                }
            }
        }
    }
    conflicts
}

#[cfg(target_os = "windows")]
pub fn unregister_global_hotkeys(hwnd: HWND) {
    unsafe {
        for meta in HOTKEY_ACTIONS {
            let _ = UnregisterHotKey(hwnd, meta.id);
        }
    }
}

/// Registers single-key & editing hotkeys active only during Drawing mode.
#[cfg(target_os = "windows")]
pub fn register_drawing_hotkeys(hwnd: HWND) {
    unsafe {
        let ctrl = MOD_CONTROL | MOD_NOREPEAT;
        let none = HOT_KEY_MODIFIERS(0) | MOD_NOREPEAT;
        let _ = RegisterHotKey(hwnd, HK_UNDO, ctrl, b'Z' as u32);
        let _ = RegisterHotKey(hwnd, HK_REDO, ctrl, b'Y' as u32);
        for (idx, vk) in (b'1'..=b'9').enumerate() {
            let _ = RegisterHotKey(hwnd, HK_TOOL_1 + idx as i32, none, vk as u32);
        }
    }
}

#[cfg(target_os = "windows")]
pub fn unregister_drawing_hotkeys(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(hwnd, HK_UNDO);
        let _ = UnregisterHotKey(hwnd, HK_REDO);
        for idx in 0..9 {
            let _ = UnregisterHotKey(hwnd, HK_TOOL_1 + idx);
        }
    }
}

/// Registers only `Esc` temporarily (used during Spotlight box selection when not drawing).
#[cfg(target_os = "windows")]
pub fn register_escape_hotkey(hwnd: HWND) {
    unsafe {
        let none = HOT_KEY_MODIFIERS(0) | MOD_NOREPEAT;
        let _ = RegisterHotKey(hwnd, HK_ESC, none, VK_ESCAPE.0 as u32);
    }
}

#[cfg(target_os = "windows")]
pub fn unregister_escape_hotkey(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(hwnd, HK_ESC);
    }
}

/// Installs a lightweight global mouse wheel hook while Zoom or Spotlight is active
/// so `Ctrl + Wheel` adjusts magnification or spotlight radius even in click-through mode.
#[cfg(target_os = "windows")]
pub fn install_wheel_hook(target_hwnd: HWND) {
    WHEEL_TARGET_HWND.store(target_hwnd.0 as isize, Ordering::SeqCst);
    if WHEEL_HOOK_HANDLE.load(Ordering::SeqCst) != 0 {
        return;
    }
    unsafe {
        if let Ok(hhook) = SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_proc), None, 0) {
            WHEEL_HOOK_HANDLE.store(hhook.0 as isize, Ordering::SeqCst);
        }
    }
}

#[cfg(target_os = "windows")]
pub fn uninstall_wheel_hook() {
    let raw = WHEEL_HOOK_HANDLE.swap(0, Ordering::SeqCst);
    WHEEL_TARGET_HWND.store(0, Ordering::SeqCst);
    if raw != 0 {
        unsafe {
            let _ = UnhookWindowsHookEx(HHOOK(raw as *mut _));
        }
    }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn low_level_mouse_proc(
    ncode: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if ncode >= 0 && wparam.0 as u32 == WM_MOUSEWHEEL {
        let ctrl_held = GetAsyncKeyState(VK_CONTROL.0 as i32) < 0;
        let alt_held = GetAsyncKeyState(VK_MENU.0 as i32) < 0;
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        let direct_lens_wheel =
            !ctrl_held && !alt_held && is_point_in_lens_direct_wheel(info.pt.x, info.pt.y);
        if ctrl_held || alt_held || direct_lens_wheel {
            let target = WHEEL_TARGET_HWND.load(Ordering::SeqCst);
            if target != 0 {
                let raw_delta = (info.mouseData >> 16) as u16 as i16;
                let delta_steps = if raw_delta > 0 {
                    (raw_delta / 120).max(1)
                } else if raw_delta < 0 {
                    (raw_delta / 120).min(-1)
                } else {
                    0
                };
                if delta_steps != 0 {
                    let mode_flag: isize = if !ctrl_held && alt_held { 1 } else { 0 };
                    let _ = PostMessageW(
                        HWND(target as *mut _),
                        WM_APP_WHEEL_ADJUST,
                        WPARAM(delta_steps as isize as usize),
                        LPARAM(mode_flag),
                    );
                    return LRESULT(1);
                }
            }
        }
    }
    CallNextHookEx(None, ncode, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_normalizes_hotkey_accelerators() {
        let p1 = parse_hotkey_combo("alt + ctrl + f9").expect("parse alt+ctrl+f9");
        assert_eq!(p1.canonical, "Ctrl+Alt+F9");
        assert_eq!(
            p1.modifiers,
            HotkeyModifiers {
                ctrl: true,
                alt: true,
                shift: false,
                cmd: false,
            }
        );
        assert_eq!(p1.vk, 0x78);

        let p2 = parse_hotkey_combo("ctrl+shift+=").expect("parse equals");
        assert_eq!(p2.canonical, "Ctrl+Shift+=");
        assert_eq!(p2.vk, 0xBB);

        let p3 = parse_hotkey_combo("cmd+shift+d").expect("parse cmd+shift+d");
        assert_eq!(p3.canonical, "Shift+Cmd+D");
        assert!(p3.modifiers.cmd);
        assert!(p3.modifiers.shift);

        let p4 = parse_hotkey_combo("option+ctrl+f9").expect("parse option+ctrl+f9");
        assert_eq!(p4.canonical, "Ctrl+Alt+F9");

        assert!(parse_hotkey_combo("A").is_err());
        assert!(parse_hotkey_combo("").is_err());
    }

    #[test]
    fn detects_internal_hotkey_conflicts() {
        let mut map = default_hotkey_map();
        let err = validate_hotkey_change(&map, "screenshot", "ctrl+shift+d");
        assert!(err.is_err());

        // Keeping same hotkey on same action is valid
        let ok_same = validate_hotkey_change(&map, "screenshot", "ctrl+shift+s");
        assert_eq!(ok_same.expect("valid"), "Ctrl+Shift+S");

        // Free Cmd combo succeeds and detects conflict if reused
        let ok_cmd = validate_hotkey_change(&map, "screenshot", "cmd+shift+s").expect("valid cmd");
        assert_eq!(ok_cmd, "Shift+Cmd+S");
        map.insert("screenshot".to_string(), ok_cmd);
        assert!(validate_hotkey_change(&map, "clear", "Shift+Cmd+S").is_err());

        // Free combo succeeds
        let ok_new = validate_hotkey_change(&map, "screenshot", "ctrl+alt+f10");
        assert_eq!(ok_new.expect("valid"), "Ctrl+Alt+F10");
    }
}
