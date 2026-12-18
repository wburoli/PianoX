//! Native Win32 SendInput + PostMessageW keyboard macro injector with ScanCode + Shift pre-delay.

use std::collections::HashSet;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_SCANCODE, MAPVK_VK_TO_VSC, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowTextLengthW,
    GetWindowTextW, IsWindow, IsWindowVisible, PostMessageW, WM_CHAR, WM_KEYDOWN, WM_KEYUP,
};

/// Map VirtualPiano symbol characters to (VirtualKey, needs_shift).
pub fn map_symbol(ch: char) -> Option<(u16, bool)> {
    match ch {
        '!' => Some((0x31, true)),
        '@' => Some((0x32, true)),
        '#' => Some((0x33, true)),
        '$' => Some((0x34, true)),
        '%' => Some((0x35, true)),
        '^' => Some((0x36, true)),
        '&' => Some((0x37, true)),
        '*' => Some((0x38, true)),
        '(' => Some((0x39, true)),
        ')' => Some((0x30, true)),
        '_' => Some((0xBD, true)),
        '+' => Some((0xBB, true)),
        '{' => Some((0xDB, true)),
        '}' => Some((0xDD, true)),
        ':' => Some((0xBA, true)),
        '"' => Some((0xDE, true)),
        '<' => Some((0xBC, true)),
        '>' => Some((0xBE, true)),
        '?' => Some((0xBF, true)),
        '-' => Some((0xBD, false)),
        '=' => Some((0xBB, false)),
        '[' => Some((0xDB, false)),
        ']' => Some((0xDD, false)),
        ';' => Some((0xBA, false)),
        '\'' => Some((0xDE, false)),
        ',' => Some((0xBC, false)),
        '.' => Some((0xBE, false)),
        '/' => Some((0xBF, false)),
        '\\' => Some((0xDC, false)),
        _ => None,
    }
}

/// Map a character (`0-9`, `a-z`, `A-Z`, or mapped symbol) to `(vk, needs_shift)`.
/// Strictly rejects `Esc` (`0x1B`), `Space` (`0x20`), `Tab` (`0x09`), and `F1-F24` (`0x70..=0x87`).
pub fn map_char(ch: char) -> Option<(u16, bool)> {
    let (vk, shift) = if let Some(sym) = map_symbol(ch) {
        sym
    } else if ch.is_ascii_lowercase() {
        ((ch as u16) - 32, false)
    } else if ch.is_ascii_uppercase() {
        (ch as u16, true)
    } else if ch.is_ascii_digit() {
        (ch as u16, false)
    } else {
        return None;
    };

    // Never allow Escape (0x1B), Space (0x20), Tab (0x09), or F1-F24 (0x70..=0x87)
    if vk == 0x1B || vk == 0x20 || vk == 0x09 || (0x70..=0x87).contains(&vk) {
        return None;
    }
    Some((vk, shift))
}

/// Reject named non-piano keys such as `"F1"`, `"ESC"`, `"TAB"`, `"SPACE"`, or multi-char strings.
#[allow(dead_code)]
pub fn map_key_str(s: &str) -> Option<(u16, bool)> {
    let mut chars = s.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    map_char(ch)
}

#[derive(Debug, Clone)]
pub struct WindowEntry {
    pub hwnd: isize,
    pub title: String,
}

pub fn list_open_windows() -> Vec<WindowEntry> {
    let mut results: Vec<WindowEntry> = Vec::new();
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return 1;
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let read = GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
        if read <= 0 {
            return 1;
        }
        let title = String::from_utf16_lossy(&buf[..read as usize]).trim().to_string();
        if title.is_empty()
            || title == "Program Manager"
            || title == "Settings"
            || title == "Windows Input Experience"
            || title.starts_with("PianoX")
        {
            return 1;
        }
        let out = &mut *(lparam as *mut Vec<WindowEntry>);
        out.push(WindowEntry {
            hwnd: hwnd as isize,
            title,
        });
        1
    }
    unsafe {
        EnumWindows(Some(cb), (&mut results as *mut Vec<WindowEntry>) as LPARAM);
    }
    results.sort_by(|a, b| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()));
    results
}

/// Resolve the best visible child HWND for background `PostMessageW` (skips invisible WebView2 children).
pub fn resolve_input_hwnd(hwnd: isize) -> Option<isize> {
    let raw = hwnd as HWND;
    if raw.is_null() || unsafe { IsWindow(raw) } == 0 {
        return None;
    }
    struct ChildSearch {
        found: Option<isize>,
    }
    unsafe extern "system" fn child_cb(child: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(child) == 0 {
            return 1;
        }
        let mut buf = [0u16; 128];
        let read = GetClassNameW(child, buf.as_mut_ptr(), buf.len() as i32);
        if read > 0 {
            let cls = String::from_utf16_lossy(&buf[..read as usize]);
            if matches!(
                cls.as_str(),
                "Chrome_RenderWidgetHostHWND" | "Edit" | "RichEditD2DPT"
            ) {
                let ctx = &mut *(lparam as *mut ChildSearch);
                ctx.found = Some(child as isize);
                return 0;
            }
        }
        1
    }
    let mut ctx = ChildSearch { found: None };
    unsafe {
        EnumChildWindows(raw, Some(child_cb), (&mut ctx as *mut ChildSearch) as LPARAM);
    }
    Some(ctx.found.unwrap_or(hwnd))
}

#[derive(Default)]
struct SenderState {
    held_vks: HashSet<u16>,
    held_bg: HashSet<(isize, u16)>,
}

pub struct Win32KeySender {
    state: Mutex<SenderState>,
}

impl Win32KeySender {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(SenderState::default()),
        }
    }

    fn make_input(vk: u16, is_up: bool, scan_only: bool) -> INPUT {
        let scan = (unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } & 0xFFFF) as u16;
        let mut flags = if is_up { KEYEVENTF_KEYUP } else { 0 };
        if scan_only && scan != 0 {
            flags |= KEYEVENTF_SCANCODE;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: if scan_only && scan != 0 { 0 } else { vk },
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn send_one(inp: INPUT) {
        unsafe {
            SendInput(1, &inp as *const INPUT, std::mem::size_of::<INPUT>() as i32);
        }
    }

    pub fn send_notes(
        &self,
        notes: &[char],
        is_down: bool,
        send_mode: &str,
        shift_pre_delay_ms: u32,
        chord_spread_ms: u32,
        target_hwnd: Option<isize>,
    ) {
        if notes.is_empty() {
            return;
        }
        if let Some(target) = target_hwnd {
            let fg = unsafe { GetForegroundWindow() } as isize;
            if fg != target {
                self.send_notes_bg(notes, is_down, target, chord_spread_ms);
                return;
            }
        }

        let scan_only = send_mode.eq_ignore_ascii_case("scancode");
        for (i, &ch) in notes.iter().enumerate() {
            let Some((vk, need_shift)) = map_char(ch) else {
                continue;
            };
            {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if is_down {
                    if need_shift {
                        Self::send_one(Self::make_input(VK_SHIFT, false, scan_only));
                        if shift_pre_delay_ms > 0 {
                            thread::sleep(Duration::from_millis(shift_pre_delay_ms as u64));
                        }
                    }
                    Self::send_one(Self::make_input(vk, false, scan_only));
                    guard.held_vks.insert(vk);
                } else {
                    Self::send_one(Self::make_input(vk, true, scan_only));
                    if need_shift {
                        Self::send_one(Self::make_input(VK_SHIFT, true, scan_only));
                    }
                    guard.held_vks.remove(&vk);
                }
            }

            if is_down && chord_spread_ms > 0 && i + 1 < notes.len() {
                thread::sleep(Duration::from_millis(chord_spread_ms as u64));
            }
        }
    }

    fn send_notes_bg(
        &self,
        notes: &[char],
        is_down: bool,
        target_hwnd: isize,
        chord_spread_ms: u32,
    ) {
        let Some(dest) = resolve_input_hwnd(target_hwnd) else {
            return;
        };
        let dest_hwnd = dest as HWND;
        for (i, &ch) in notes.iter().enumerate() {
            let Some((vk, need_shift)) = map_char(ch) else {
                continue;
            };
            let scan = (unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } & 0xFFFF) as isize;
            let shift_scan =
                (unsafe { MapVirtualKeyW(VK_SHIFT as u32, MAPVK_VK_TO_VSC) } & 0xFFFF) as isize;

            {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if is_down {
                    if need_shift {
                        unsafe {
                            PostMessageW(
                                dest_hwnd,
                                WM_KEYDOWN,
                                VK_SHIFT as WPARAM,
                                (1 | (shift_scan << 16)) as LPARAM,
                            );
                        }
                    }
                    let lparam_dn = (1 | (scan << 16)) as LPARAM;
                    unsafe {
                        PostMessageW(dest_hwnd, WM_KEYDOWN, vk as WPARAM, lparam_dn);
                        PostMessageW(dest_hwnd, WM_CHAR, ch as WPARAM, lparam_dn);
                    }
                    guard.held_bg.insert((dest, vk));
                } else {
                    let lparam_up = (1 | (scan << 16) | (1 << 30) | (1 << 31)) as LPARAM;
                    unsafe {
                        PostMessageW(dest_hwnd, WM_KEYUP, vk as WPARAM, lparam_up);
                        if need_shift {
                            PostMessageW(
                                dest_hwnd,
                                WM_KEYUP,
                                VK_SHIFT as WPARAM,
                                (1 | (shift_scan << 16) | (1 << 30) | (1 << 31)) as LPARAM,
                            );
                        }
                    }
                    guard.held_bg.remove(&(dest, vk));
                }
            }

            if is_down && chord_spread_ms > 0 && i + 1 < notes.len() {
                thread::sleep(Duration::from_millis(chord_spread_ms as u64));
            }
        }
    }

    pub fn release_all(&self) {
        let (vks, bg) = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let vks: Vec<u16> = guard.held_vks.drain().collect();
            let bg: Vec<(isize, u16)> = guard.held_bg.drain().collect();
            (vks, bg)
        };

        for &vk in &vks {
            Self::send_one(Self::make_input(vk, true, false));
            Self::send_one(Self::make_input(vk, true, true));
        }
        if !vks.is_empty() {
            Self::send_one(Self::make_input(VK_SHIFT, true, false));
            Self::send_one(Self::make_input(VK_SHIFT, true, true));
        }
        for (dest, vk) in bg {
            let dest_hwnd = dest as HWND;
            if unsafe { IsWindow(dest_hwnd) } != 0 {
                let scan =
                    (unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } & 0xFFFF) as isize;
                let lparam_up = (1 | (scan << 16) | (1 << 30) | (1 << 31)) as LPARAM;
                unsafe {
                    PostMessageW(dest_hwnd, WM_KEYUP, vk as WPARAM, lparam_up);
                }
            }
        }
    }
}
