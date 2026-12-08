/// Bidirectional mapping between platform-neutral virtual keycodes (matching Windows VK codes
/// produced by `engine::hotkey::parse_hotkey_combo`) and X11 KeySym constants.
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub fn vk_to_x11_keysym(vk: u32) -> Option<u32> {
    let ks = match vk {
        // Letters A-Z -> lowercase X11 Latin-1 KeySyms (XKeysymToKeycode resolves base key)
        0x41..=0x5A => vk + 0x20,
        // Digits 0-9
        0x30..=0x39 => vk,
        // Function keys F1-F12
        0x70..=0x7B => 0xFFBE + (vk - 0x70),
        // Punctuation & symbols
        0xBB => 0x003D, // = (XK_equal)
        0xBD => 0x002D, // - (XK_minus)
        0xDB => 0x005B, // [ (XK_bracketleft)
        0xDD => 0x005D, // ] (XK_bracketright)
        0xBA => 0x003B, // ; (XK_semicolon)
        0xDE => 0x0027, // ' (XK_apostrophe)
        0xBC => 0x002C, // , (XK_comma)
        0xBE => 0x002E, // . (XK_period)
        0xBF => 0x002F, // / (XK_slash)
        0xDC => 0x005C, // \ (XK_backslash)
        0xC0 => 0x0060, // ` (XK_grave)
        // Control / navigation keys
        0x20 => 0x0020, // Space (XK_space)
        0x09 => 0xFF09, // Tab (XK_Tab)
        0x1B => 0xFF1B, // Escape (XK_Escape)
        0x2D => 0xFF63, // Insert (XK_Insert)
        0x2E => 0xFFFF, // Delete (XK_Delete)
        0x24 => 0xFF50, // Home (XK_Home)
        0x23 => 0xFF57, // End (XK_End)
        0x21 => 0xFF55, // PageUp (XK_Page_Up)
        0x22 => 0xFF56, // PageDown (XK_Page_Down)
        _ => return None,
    };
    Some(ks)
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
pub fn x11_keysym_to_vk(ks: u32) -> Option<u32> {
    let vk = match ks {
        0x0061..=0x007A => ks - 0x20, // a-z
        0x0041..=0x005A => ks,        // A-Z
        0x0030..=0x0039 => ks,        // 0-9
        0xFFBE..=0xFFC9 => 0x70 + (ks - 0xFFBE),
        0x003D => 0xBB,
        0x002D => 0xBD,
        0x005B => 0xDB,
        0x005D => 0xDD,
        0x003B => 0xBA,
        0x0027 => 0xDE,
        0x002C => 0xBC,
        0x002E => 0xBE,
        0x002F => 0xBF,
        0x005C => 0xDC,
        0x0060 => 0xC0,
        0x0020 => 0x20,
        0xFF09 => 0x09,
        0xFF1B => 0x1B,
        0xFF63 => 0x2D,
        0xFFFF => 0x2E,
        0xFF50 => 0x24,
        0xFF57 => 0x23,
        0xFF55 => 0x21,
        0xFF56 => 0x22,
        _ => return None,
    };
    Some(vk)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::hotkey::{default_hotkey_map, parse_hotkey_combo};

    #[test]
    fn round_trips_all_supported_x11_keysyms() {
        let mut vks: Vec<u32> = (b'A'..=b'Z').map(|b| b as u32).collect();
        vks.extend((b'0'..=b'9').map(|b| b as u32));
        vks.extend(0x70..=0x7B);
        vks.extend([
            0xBB, 0xBD, 0xDB, 0xDD, 0xBA, 0xDE, 0xBC, 0xBE, 0xBF, 0xDC, 0xC0, 0x20, 0x09, 0x1B,
            0x2D, 0x2E, 0x24, 0x23, 0x21, 0x22,
        ]);
        for vk in vks {
            let ks = vk_to_x11_keysym(vk).unwrap_or_else(|| panic!("missing keysym for {vk:#x}"));
            let back = x11_keysym_to_vk(ks).unwrap_or_else(|| panic!("missing vk for keysym {ks:#x}"));
            assert_eq!(back, vk, "X11 keysym round-trip mismatch for {vk:#x}");
        }
    }

    #[test]
    fn maps_every_default_hotkey_action_to_x11_keysym() {
        for (action, combo) in default_hotkey_map() {
            let parsed = parse_hotkey_combo(&combo).expect("valid default combo");
            assert!(
                vk_to_x11_keysym(parsed.vk).is_some(),
                "action {} combo {} missing X11 keysym",
                action,
                combo
            );
        }
    }
}
