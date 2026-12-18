//! Win32 stealth (exclude from screenshare/capture), dark titlebar, UAC elevation, and screen helpers.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetAncestor, GetSystemMetrics, GetWindowThreadProcessId, IsWindow,
    IsWindowVisible, SetWindowDisplayAffinity, GA_ROOT, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNORMAL,
    WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR, WDA_NONE,
};

const DWMWA_USE_IMMERSIVE_DARK_MODE_OLD: u32 = 19;

pub fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

pub fn relaunch_as_admin() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe_w = to_wide_null(&exe.to_string_lossy());
    let verb_w = to_wide_null("runas");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args_str = args.join(" ");
    let args_w = to_wide_null(&args_str);
    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb_w.as_ptr(),
            exe_w.as_ptr(),
            if args_str.is_empty() {
                std::ptr::null()
            } else {
                args_w.as_ptr()
            },
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    (rc as isize) > 32
}

/// Returns `true` if caller should continue running, `false` if an elevated instance was spawned.
pub fn ensure_admin(auto_elevate: bool) -> bool {
    if !auto_elevate {
        return true;
    }
    let has_no_elevate = std::env::args().any(|a| a == "--no-elevate" || a == "--smoke" || a == "--help" || a == "-h");
    if has_no_elevate || is_admin() {
        return true;
    }
    !relaunch_as_admin()
}

pub fn get_screen_size() -> (f32, f32) {
    unsafe {
        let w = GetSystemMetrics(SM_CXSCREEN).max(800) as f32;
        let h = GetSystemMetrics(SM_CYSCREEN).max(600) as f32;
        (w, h)
    }
}

pub fn compute_main_window_rect() -> ([f32; 2], [f32; 2]) {
    let (sw, sh) = get_screen_size();
    let win_w = (sw * 0.62).round().clamp(840.0, 1240.0);
    let win_h = (sh * 0.68).round().clamp(540.0, 820.0);
    let pos_x = ((sw - win_w) * 0.5).max(0.0);
    let pos_y = ((sh - win_h) * 0.5).max(0.0);
    ([win_w, win_h], [pos_x, pos_y])
}

pub fn apply_capture_protection_hwnd(hwnd: HWND, enabled: bool) -> bool {
    if hwnd.is_null() {
        return false;
    }
    unsafe {
        if IsWindow(hwnd) == 0 {
            return false;
        }
        let root = GetAncestor(hwnd, GA_ROOT);
        let target = if root.is_null() { hwnd } else { root };
        if !enabled {
            return SetWindowDisplayAffinity(target, WDA_NONE) != 0;
        }
        if SetWindowDisplayAffinity(target, WDA_EXCLUDEFROMCAPTURE) == 0 {
            return SetWindowDisplayAffinity(target, WDA_MONITOR) != 0;
        }
        true
    }
}

pub fn apply_dark_titlebar_hwnd(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    unsafe {
        if IsWindow(hwnd) == 0 {
            return;
        }
        let root = GetAncestor(hwnd, GA_ROOT);
        let target = if root.is_null() { hwnd } else { root };
        let val: i32 = 1;
        let sz = std::mem::size_of::<i32>() as u32;
        let hr = DwmSetWindowAttribute(
            target,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &val as *const i32 as *const _,
            sz,
        );
        if hr != 0 {
            let _ = DwmSetWindowAttribute(
                target,
                DWMWA_USE_IMMERSIVE_DARK_MODE_OLD,
                &val as *const i32 as *const _,
                sz,
            );
        }
    }
}

struct EnumPidCtx {
    pid: u32,
    hwnds: Vec<HWND>,
}

unsafe extern "system" fn enum_pid_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam as *mut EnumPidCtx);
    let mut win_pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, &mut win_pid);
    if win_pid == ctx.pid && IsWindowVisible(hwnd) != 0 {
        ctx.hwnds.push(hwnd);
    }
    1
}

/// Apply capture protection and dark titlebar to all visible top-level windows of this process (Main + HUD).
pub fn apply_stealth_to_process_windows(enabled: bool) -> usize {
    let mut ctx = EnumPidCtx {
        pid: unsafe { GetCurrentProcessId() },
        hwnds: Vec::new(),
    };
    unsafe {
        EnumWindows(
            Some(enum_pid_windows_cb),
            (&mut ctx as *mut EnumPidCtx) as LPARAM,
        );
    }
    for hwnd in &ctx.hwnds {
        apply_dark_titlebar_hwnd(*hwnd);
        apply_capture_protection_hwnd(*hwnd, enabled);
    }
    ctx.hwnds.len()
}

pub fn open_folder_in_explorer(folder: &Path) {
    let path_w = to_wide_null(&folder.to_string_lossy());
    let op_w = to_wide_null("open");
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op_w.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn open_url_in_browser(url: &str) {
    let url_w = to_wide_null(url);
    let op_w = to_wide_null("open");
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op_w.as_ptr(),
            url_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}
