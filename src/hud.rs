//! Native Win32 topmost draggable GDI layered HUD overlay for PianoX.
//! Runs on its own Win32 thread so eframe keeps a single, interference-free OpenGL context.

use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use egui::Color32;
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateRoundRectRgn, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint,
    FillRect, InvalidateRect, RoundRect, SelectObject, SetBkMode, SetTextColor, SetWindowRgn,
    DT_END_ELLIPSIS, DT_LEFT, DT_RIGHT, DT_SINGLELINE, PAINTSTRUCT, PS_SOLID, SRCCOPY,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW,
    SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HTCAPTION, HWND_TOPMOST, IDC_ARROW, LWA_ALPHA, MSG,
    SWP_NOACTIVATE, SWP_NOMOVE, SW_HIDE, SW_SHOWNOACTIVATE, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND,
    WM_EXITSIZEMOVE, WM_NCHITTEST, WM_PAINT, WM_USER, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::player::PlayerStatus;
use crate::win32_stealth::{apply_capture_protection_hwnd, get_screen_size, to_wide_null};

const WM_APP_SYNC: u32 = WM_USER + 42;

pub fn fmt_sec(sec: f32) -> String {
    let total = sec.max(0.0).round() as u32;
    let m = total / 60;
    let s = total % 60;
    if m > 0 {
        format!("{m}:{s:02}")
    } else {
        format!("{s}s")
    }
}

pub fn parse_hex_color(hex: &str, fallback: Color32) -> Color32 {
    let raw = hex.trim().trim_start_matches('#');
    if raw.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&raw[0..2], 16),
            u8::from_str_radix(&raw[2..4], 16),
            u8::from_str_radix(&raw[4..6], 16),
        ) {
            return Color32::from_rgb(r, g, b);
        }
    }
    fallback
}

fn color32_to_colorref(c: Color32) -> COLORREF {
    (c.r() as u32) | ((c.g() as u32) << 8) | ((c.b() as u32) << 16)
}

#[derive(Clone, PartialEq)]
pub struct HudSnapshot {
    pub visible: bool,
    pub hide_from_capture: bool,
    pub position_preset: String,
    pub accent_hex: String,
    pub play_key: String,
    pub stop_key: String,
    pub song_title: String,
    pub is_playing: bool,
    pub is_paused: bool,
    pub progress_pct: f32,
    pub current_note: usize,
    pub total_notes: usize,
    pub elapsed_sec: f32,
    pub remaining_sec: f32,
    pub active_keys: Vec<char>,
    pub status_text: String,
}

impl Default for HudSnapshot {
    fn default() -> Self {
        Self {
            visible: true,
            hide_from_capture: true,
            position_preset: "Left-Middle".to_string(),
            accent_hex: "#FFFFFF".to_string(),
            play_key: "CTRL+0".to_string(),
            stop_key: "CTRL+9".to_string(),
            song_title: "No song loaded".to_string(),
            is_playing: false,
            is_paused: false,
            progress_pct: 0.0,
            current_note: 0,
            total_notes: 0,
            elapsed_sec: 0.0,
            remaining_sec: 0.0,
            active_keys: Vec::new(),
            status_text: "READY".to_string(),
        }
    }
}

struct HudWindowState {
    shared: Arc<Mutex<HudSnapshot>>,
    user_dragged: bool,
    last_preset: String,
    last_stealth: Option<bool>,
    last_size: (i32, i32),
    last_visible: bool,
}

pub struct PianoHudOverlay {
    shared: Arc<Mutex<HudSnapshot>>,
    hwnd: Arc<Mutex<isize>>,
    thread: Option<JoinHandle<()>>,
    last_pushed: Option<HudSnapshot>,
    force_reposition: bool,
}

impl PianoHudOverlay {
    pub fn new(initial: HudSnapshot) -> Self {
        let shared = Arc::new(Mutex::new(initial.clone()));
        let hwnd = Arc::new(Mutex::new(0isize));
        let shared_t = Arc::clone(&shared);
        let hwnd_t = Arc::clone(&hwnd);

        let thread = thread::spawn(move || {
            run_hud_thread(shared_t, hwnd_t);
        });

        Self {
            shared,
            hwnd,
            thread: Some(thread),
            last_pushed: Some(initial),
            force_reposition: false,
        }
    }

    pub fn request_reposition(&mut self) {
        self.force_reposition = true;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sync(
        &mut self,
        visible: bool,
        hide_from_capture: bool,
        position_preset: &str,
        accent_hex: &str,
        play_key: &str,
        stop_key: &str,
        song_title: &str,
        st: &PlayerStatus,
    ) {
        let next = HudSnapshot {
            visible,
            hide_from_capture,
            position_preset: position_preset.to_string(),
            accent_hex: accent_hex.to_string(),
            play_key: play_key.to_string(),
            stop_key: stop_key.to_string(),
            song_title: if song_title.trim().is_empty() {
                "Untitled Sheet".to_string()
            } else {
                song_title.trim().to_string()
            },
            is_playing: st.is_playing,
            is_paused: st.is_paused,
            progress_pct: st.progress_pct,
            current_note: st.current_note,
            total_notes: st.total_notes,
            elapsed_sec: st.elapsed_sec,
            remaining_sec: st.remaining_sec,
            active_keys: st.active_keys.clone(),
            status_text: st.status_text.clone(),
        };

        if !self.force_reposition && self.last_pushed.as_ref() == Some(&next) {
            return;
        }
        self.last_pushed = Some(next.clone());
        let repo = self.force_reposition;
        self.force_reposition = false;

        if let Ok(mut g) = self.shared.lock() {
            *g = next;
        }
        if let Ok(h) = self.hwnd.lock() {
            let raw = *h;
            if raw != 0 {
                unsafe {
                    PostMessageW(raw as HWND, WM_APP_SYNC, if repo { 1 } else { 0 }, 0);
                }
            }
        }
    }

    pub fn close(&mut self) {
        if let Ok(h) = self.hwnd.lock() {
            let raw = *h;
            if raw != 0 {
                unsafe {
                    PostMessageW(raw as HWND, WM_CLOSE, 0, 0);
                }
            }
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for PianoHudOverlay {
    fn drop(&mut self) {
        self.close();
    }
}

fn compute_hud_size(snap: &HudSnapshot) -> (i32, i32) {
    let (sw, sh) = get_screen_size();
    let max_w = ((sw * 0.28) as i32).clamp(260, 380);
    let title_chars = snap.song_title.chars().count().min(36) as i32;
    let hk_chars = (snap.play_key.len() + snap.stop_key.len() + 18) as i32;
    let w = (title_chars * 8 + 44).max(hk_chars * 7 + 34).clamp(238, max_w);
    let h = (132).min(((sh * 0.35) as i32).max(126));
    (w, h)
}

fn compute_preset_xy(preset: &str, w: i32, h: i32) -> (i32, i32) {
    let (sw, sh) = get_screen_size();
    let sw = sw as i32;
    let sh = sh as i32;
    match preset {
        "Top-Left" => (14, 18),
        "Top-Right" => ((sw - w - 14).max(14), 18),
        "Bottom-Left" => (14, (sh - h - 54).max(20)),
        _ => (14, ((sh - h) / 2).max(20)),
    }
}

fn run_hud_thread(shared: Arc<Mutex<HudSnapshot>>, hwnd_out: Arc<Mutex<isize>>) {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls_name = to_wide_null("PianoX_Win32_Hud_Class");
        let title_name = to_wide_null("PianoX HUD");

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(hud_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls_name.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        RegisterClassExW(&wc);

        let snap = shared.lock().map(|g| g.clone()).unwrap_or_default();
        let (w, h) = compute_hud_size(&snap);
        let (x, y) = compute_preset_xy(&snap.position_preset, w, h);

        let mut state = Box::new(HudWindowState {
            shared: Arc::clone(&shared),
            user_dragged: false,
            last_preset: snap.position_preset.clone(),
            last_stealth: None,
            last_size: (w, h),
            last_visible: snap.visible,
        });

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            cls_name.as_ptr(),
            title_name.as_ptr(),
            WS_POPUP,
            x,
            y,
            w,
            h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }

        let state_ptr = &mut *state as *mut HudWindowState;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        SetLayeredWindowAttributes(hwnd, 0, 240, LWA_ALPHA);
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, 14, 14);
        SetWindowRgn(hwnd, rgn, 1);

        apply_capture_protection_hwnd(hwnd, snap.hide_from_capture);
        state.last_stealth = Some(snap.hide_from_capture);

        if snap.visible {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }

        if let Ok(mut g) = hwnd_out.lock() {
            *g = hwnd as isize;
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if let Ok(mut g) = hwnd_out.lock() {
            *g = 0;
        }
        drop(state);
    }
}

unsafe extern "system" fn hud_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => HTCAPTION as LRESULT,
        WM_EXITSIZEMOVE => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut HudWindowState;
            if !ptr.is_null() {
                (*ptr).user_dragged = true;
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_APP_SYNC => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut HudWindowState;
            if !ptr.is_null() {
                let st = &mut *ptr;
                let snap = st.shared.lock().map(|g| g.clone()).unwrap_or_default();

                if wparam != 0 || st.last_preset != snap.position_preset {
                    st.user_dragged = false;
                    st.last_preset = snap.position_preset.clone();
                }

                let (w, h) = compute_hud_size(&snap);
                if st.last_size != (w, h) || !st.user_dragged {
                    let flags = if st.user_dragged {
                        SWP_NOMOVE | SWP_NOACTIVATE
                    } else {
                        SWP_NOACTIVATE
                    };
                    let (x, y) = compute_preset_xy(&snap.position_preset, w, h);
                    SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, flags);
                    if st.last_size != (w, h) {
                        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, 14, 14);
                        SetWindowRgn(hwnd, rgn, 1);
                        st.last_size = (w, h);
                    }
                }

                if st.last_stealth != Some(snap.hide_from_capture) {
                    apply_capture_protection_hwnd(hwnd, snap.hide_from_capture);
                    st.last_stealth = Some(snap.hide_from_capture);
                }

                if snap.visible != st.last_visible {
                    ShowWindow(hwnd, if snap.visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
                    st.last_visible = snap.visible;
                }
                if snap.visible {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            }
            0
        }
        WM_PAINT => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut HudWindowState;
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !ptr.is_null() {
                let st = &*ptr;
                let snap = st.shared.lock().map(|g| g.clone()).unwrap_or_default();
                let (w, h) = st.last_size;
                paint_hud(hdc, w, h, &snap);
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn draw_txt(
    hdc: *mut std::ffi::c_void,
    text: &str,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    color: COLORREF,
    flags: u32,
) {
    SetTextColor(hdc, color);
    let mut wide = to_wide_null(text);
    let mut rc = RECT {
        left: x0,
        top: y0,
        right: x1,
        bottom: y1,
    };
    DrawTextW(hdc, wide.as_mut_ptr(), -1, &mut rc, flags);
}

unsafe fn paint_hud(hdc: *mut std::ffi::c_void, w: i32, h: i32, snap: &HudSnapshot) {
    let mem_dc = CreateCompatibleDC(hdc);
    let bmp = CreateCompatibleBitmap(hdc, w, h);
    let old_bmp = SelectObject(mem_dc, bmp);
    SetBkMode(mem_dc, TRANSPARENT as i32);

    // Card background (#0B0B0E) + crisp border (#3F3F46)
    let bg_brush = CreateSolidBrush(0x000E_0B0B);
    let full = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    FillRect(mem_dc, &full, bg_brush);

    let border_pen = CreatePen(PS_SOLID as i32, 1, 0x0046_3F3F);
    let old_pen = SelectObject(mem_dc, border_pen);
    let old_br = SelectObject(mem_dc, bg_brush);
    RoundRect(mem_dc, 0, 0, w, h, 14, 14);
    SelectObject(mem_dc, old_br);
    SelectObject(mem_dc, old_pen);
    DeleteObject(border_pen);
    DeleteObject(bg_brush);

    // Fonts
    let segoe = to_wide_null("Segoe UI");
    let mono = to_wide_null("Consolas");
    let f_small = CreateFontW(-13, 0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 5, 0, segoe.as_ptr());
    let f_title = CreateFontW(-17, 0, 0, 0, 700, 0, 0, 0, 0, 0, 0, 5, 0, segoe.as_ptr());
    let f_sub = CreateFontW(-13, 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 5, 0, segoe.as_ptr());
    let f_mono = CreateFontW(-13, 0, 0, 0, 700, 0, 0, 0, 0, 0, 0, 5, 0, mono.as_ptr());

    // Top row: indicator dot + state + PIANOX
    let dot_col: COLORREF = if snap.is_playing && snap.is_paused {
        0x000B_9EF5 // amber
    } else if snap.is_playing {
        0x005E_C522 // green
    } else {
        0x007A_7171 // zinc
    };
    let dot_br = CreateSolidBrush(dot_col);
    let dot_pen = CreatePen(PS_SOLID as i32, 1, dot_col);
    let ob = SelectObject(mem_dc, dot_br);
    let op = SelectObject(mem_dc, dot_pen);
    Ellipse(mem_dc, 12, 14, 21, 23);
    SelectObject(mem_dc, ob);
    SelectObject(mem_dc, op);
    DeleteObject(dot_br);
    DeleteObject(dot_pen);

    let state_txt = if snap.is_playing && snap.is_paused {
        "PAUSED"
    } else {
        snap.status_text.as_str()
    };

    let old_font = SelectObject(mem_dc, f_small);
    draw_txt(
        mem_dc,
        state_txt,
        26,
        11,
        w - 64,
        28,
        0x00EB_E4E4,
        DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    draw_txt(
        mem_dc,
        "PIANOX",
        w - 64,
        11,
        w - 12,
        28,
        0x005B_5252,
        DT_RIGHT | DT_SINGLELINE,
    );

    // Song Title
    SelectObject(mem_dc, f_title);
    draw_txt(
        mem_dc,
        &snap.song_title,
        12,
        32,
        w - 12,
        54,
        0x00FF_FFFF,
        DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
    );

    // Progress Bar
    let bar_x0 = 12;
    let bar_x1 = w - 12;
    let bar_y0 = 58;
    let bar_y1 = 64;
    let track_br = CreateSolidBrush(0x002A_2727);
    let track_rc = RECT {
        left: bar_x0,
        top: bar_y0,
        right: bar_x1,
        bottom: bar_y1,
    };
    FillRect(mem_dc, &track_rc, track_br);
    DeleteObject(track_br);

    let frac = if snap.is_playing {
        (snap.progress_pct / 100.0).clamp(0.0, 1.0)
    } else if snap.status_text == "COMPLETED" {
        1.0
    } else {
        0.0
    };
    let accent_col = color32_to_colorref(parse_hex_color(&snap.accent_hex, Color32::WHITE));
    if frac > 0.0 {
        let fill_w = ((bar_x1 - bar_x0) as f32 * frac).round() as i32;
        if fill_w > 0 {
            let fill_br = CreateSolidBrush(accent_col);
            let fill_rc = RECT {
                left: bar_x0,
                top: bar_y0,
                right: bar_x0 + fill_w,
                bottom: bar_y1,
            };
            FillRect(mem_dc, &fill_rc, fill_br);
            DeleteObject(fill_br);
        }
    }

    // Time + Note count row
    SelectObject(mem_dc, f_sub);
    let time_txt = if snap.is_playing && snap.is_paused {
        format!(
            "Paused · {} / {} left",
            fmt_sec(snap.elapsed_sec),
            fmt_sec(snap.remaining_sec)
        )
    } else if snap.is_playing {
        format!(
            "{} elapsed · {} left",
            fmt_sec(snap.elapsed_sec),
            fmt_sec(snap.remaining_sec)
        )
    } else if snap.status_text == "COMPLETED" {
        "Finished".to_string()
    } else {
        "Ready · Drag to move".to_string()
    };
    draw_txt(
        mem_dc,
        &time_txt,
        12,
        70,
        w - 64,
        88,
        0x00AA_A1A1,
        DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    let notes_txt = if snap.total_notes > 0 {
        if snap.is_playing {
            format!("{}/{}", snap.current_note, snap.total_notes)
        } else {
            format!("{}n", snap.total_notes)
        }
    } else {
        String::new()
    };
    draw_txt(
        mem_dc,
        &notes_txt,
        w - 64,
        70,
        w - 12,
        88,
        0x007A_7171,
        DT_RIGHT | DT_SINGLELINE,
    );

    // Active keys row
    let keys_str = if snap.active_keys.is_empty() {
        "Keys: —".to_string()
    } else {
        let joined: String = snap
            .active_keys
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        format!("Keys: {joined}")
    };
    SelectObject(mem_dc, f_mono);
    draw_txt(
        mem_dc,
        &keys_str,
        12,
        90,
        w - 12,
        108,
        if snap.active_keys.is_empty() {
            0x007A_7171
        } else {
            accent_col
        },
        DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
    );

    // Hotkeys row
    SelectObject(mem_dc, f_sub);
    let hotkeys_str = format!("{} Play/Pause  ·  {} Stop", snap.play_key, snap.stop_key);
    draw_txt(
        mem_dc,
        &hotkeys_str,
        12,
        108,
        w - 12,
        h - 8,
        0x00AA_A1A1,
        DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
    );

    BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);

    SelectObject(mem_dc, old_font);
    DeleteObject(f_small);
    DeleteObject(f_title);
    DeleteObject(f_sub);
    DeleteObject(f_mono);
    SelectObject(mem_dc, old_bmp);
    DeleteObject(bmp);
    DeleteDC(mem_dc);
}
