//! Global Win32 GetAsyncKeyState hotkey watcher (supports CTRL+0..9, ALT+0..9, MOUSE3..5, F1..F12).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_MENU,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeyBind {
    pub mod_vk: i32,
    pub main_vk: i32,
}

pub fn parse_hotkey(name: &str) -> HotkeyBind {
    let mut raw = name.trim().to_ascii_uppercase();
    if raw.is_empty() {
        return HotkeyBind {
            mod_vk: 0,
            main_vk: 0,
        };
    }

    let mut mod_vk = 0;
    if let Some(rest) = raw.strip_prefix("CTRL+") {
        mod_vk = VK_CONTROL as i32;
        raw = rest.to_string();
    } else if let Some(rest) = raw.strip_prefix("ALT+") {
        mod_vk = VK_MENU as i32;
        raw = rest.to_string();
    }

    let main_vk = match raw.as_str() {
        "MOUSE3" => 0x04,
        "MOUSE4" => 0x05,
        "MOUSE5" => 0x06,
        _ if raw.starts_with('F') => {
            if let Ok(num) = raw[1..].parse::<i32>() {
                if (1..=12).contains(&num) {
                    0x70 + (num - 1)
                } else {
                    0
                }
            } else {
                0
            }
        }
        _ if raw.len() == 1 => {
            let b = raw.as_bytes()[0];
            if b.is_ascii_digit() || b.is_ascii_uppercase() {
                b as i32
            } else {
                0
            }
        }
        _ => 0,
    };

    HotkeyBind { mod_vk, main_vk }
}

pub fn is_vk_down(vk: i32) -> bool {
    if vk == 0 {
        return false;
    }
    (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0
}

/// Wait briefly so Ctrl/Alt from a hotkey never leaks into piano keystrokes.
pub fn wait_modifiers_released(timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if !is_vk_down(VK_CONTROL as i32) && !is_vk_down(VK_MENU as i32) {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    PlayPause,
    Stop,
}

struct HotkeyConfig {
    play: HotkeyBind,
    stop: HotkeyBind,
}

pub struct GlobalHotkeyWatcher {
    binds: Arc<Mutex<HotkeyConfig>>,
    stop_flag: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl GlobalHotkeyWatcher {
    pub fn new(
        play_key: &str,
        stop_key: &str,
        on_action: Arc<dyn Fn(HotkeyAction) + Send + Sync>,
    ) -> Self {
        let mut pb = parse_hotkey(play_key);
        if pb.main_vk == 0 {
            pb = HotkeyBind {
                mod_vk: VK_CONTROL as i32,
                main_vk: b'0' as i32,
            };
        }
        let mut sb = parse_hotkey(stop_key);
        if sb.main_vk == 0 {
            sb = HotkeyBind {
                mod_vk: VK_CONTROL as i32,
                main_vk: b'9' as i32,
            };
        }

        let binds = Arc::new(Mutex::new(HotkeyConfig { play: pb, stop: sb }));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let binds_c = Arc::clone(&binds);
        let stop_c = Arc::clone(&stop_flag);

        let handle = thread::spawn(move || {
            let mut prev_play = false;
            let mut prev_stop = false;
            while !stop_c.load(Ordering::Relaxed) {
                let (play_b, stop_b) = {
                    let g = binds_c.lock().unwrap_or_else(|e| e.into_inner());
                    (g.play, g.stop)
                };
                let cur_play = is_combo_down(play_b);
                let cur_stop = is_combo_down(stop_b);

                if cur_play && !prev_play {
                    on_action(HotkeyAction::PlayPause);
                }
                if cur_stop && !prev_stop {
                    on_action(HotkeyAction::Stop);
                }

                prev_play = cur_play;
                prev_stop = cur_stop;
                thread::sleep(Duration::from_millis(15));
            }
        });

        Self {
            binds,
            stop_flag,
            handle: Some(handle),
        }
    }

    pub fn set_keys(&self, play_key: &str, stop_key: &str) {
        let mut pb = parse_hotkey(play_key);
        if pb.main_vk == 0 {
            pb = HotkeyBind {
                mod_vk: VK_CONTROL as i32,
                main_vk: b'0' as i32,
            };
        }
        let mut sb = parse_hotkey(stop_key);
        if sb.main_vk == 0 {
            sb = HotkeyBind {
                mod_vk: VK_CONTROL as i32,
                main_vk: b'9' as i32,
            };
        }
        let mut guard = self.binds.lock().unwrap_or_else(|e| e.into_inner());
        guard.play = pb;
        guard.stop = sb;
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for GlobalHotkeyWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

fn is_combo_down(bind: HotkeyBind) -> bool {
    if !is_vk_down(bind.main_vk) {
        return false;
    }
    if bind.mod_vk != 0 {
        is_vk_down(bind.mod_vk)
    } else {
        true
    }
}
