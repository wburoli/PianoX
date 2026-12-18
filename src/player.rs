//! High-precision Win32 playback thread for PianoX (timeBeginPeriod(1) + std::time::Instant).

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};

use crate::config::PianoConfig;
use crate::hotkeys::wait_modifiers_released;
use crate::key_sender::Win32KeySender;
use crate::parser::{
    build_playback_queue, build_warmup_queue, parse_vp_sheet, PlaybackEvent,
};

#[derive(Debug, Clone)]
pub struct PlayerStatus {
    pub is_playing: bool,
    pub is_paused: bool,
    pub progress_pct: f32,
    pub current_note: usize,
    pub total_notes: usize,
    pub elapsed_sec: f32,
    pub remaining_sec: f32,
    pub total_sec: f32,
    pub active_keys: Vec<char>,
    pub status_text: String,
}

impl Default for PlayerStatus {
    fn default() -> Self {
        Self {
            is_playing: false,
            is_paused: false,
            progress_pct: 0.0,
            current_note: 0,
            total_notes: 0,
            elapsed_sec: 0.0,
            remaining_sec: 0.0,
            total_sec: 0.0,
            active_keys: Vec::new(),
            status_text: "STOPPED".to_string(),
        }
    }
}

#[derive(Clone)]
struct LiveSettings {
    key_send_mode: String,
    shift_pre_delay_ms: u32,
    chord_spread_ms: u32,
    target_mode: String,
    target_hwnd: Option<isize>,
}

pub struct PianoPlayer {
    sender: Arc<Win32KeySender>,
    status: Arc<Mutex<PlayerStatus>>,
    live: Arc<Mutex<LiveSettings>>,
    bpm: Arc<AtomicU32>,
    loop_enabled: Arc<AtomicBool>,
    is_playing: Arc<AtomicBool>,
    is_paused: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl PianoPlayer {
    pub fn new() -> Self {
        Self {
            sender: Arc::new(Win32KeySender::new()),
            status: Arc::new(Mutex::new(PlayerStatus::default())),
            live: Arc::new(Mutex::new(LiveSettings {
                key_send_mode: "ScanCode".to_string(),
                shift_pre_delay_ms: 4,
                chord_spread_ms: 5,
                target_mode: "All Applications".to_string(),
                target_hwnd: None,
            })),
            bpm: Arc::new(AtomicU32::new(120)),
            loop_enabled: Arc::new(AtomicBool::new(false)),
            is_playing: Arc::new(AtomicBool::new(false)),
            is_paused: Arc::new(AtomicBool::new(false)),
            stop_flag: Arc::new(AtomicBool::new(false)),
            thread: None,
        }
    }

    pub fn snapshot(&self) -> PlayerStatus {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn is_playing(&self) -> bool {
        self.is_playing.load(Ordering::Relaxed)
    }

    pub fn set_target(&self, target_mode: &str, target_hwnd: Option<isize>) {
        let mut g = self.live.lock().unwrap_or_else(|e| e.into_inner());
        g.target_mode = if target_mode.is_empty() {
            "All Applications".to_string()
        } else {
            target_mode.to_string()
        };
        g.target_hwnd = target_hwnd;
    }

    pub fn update_live(&self, bpm: u32, loop_enabled: bool, cfg: &PianoConfig) {
        self.bpm.store(bpm.clamp(30, 1000), Ordering::Relaxed);
        self.loop_enabled.store(loop_enabled, Ordering::Relaxed);
        let mut g = self.live.lock().unwrap_or_else(|e| e.into_inner());
        g.key_send_mode = cfg.key_send_mode.clone();
        g.shift_pre_delay_ms = cfg.shift_pre_delay_ms;
        g.chord_spread_ms = cfg.chord_spread_ms;
        g.target_mode = cfg.target_mode.clone();
    }

    pub fn start(
        &mut self,
        sheet: &str,
        bpm: u32,
        humanize_percent: i32,
        hold_percent: i32,
        transpose: i32,
        loop_enabled: bool,
        cfg: &PianoConfig,
    ) -> bool {
        self.stop();

        let tokens = parse_vp_sheet(sheet, transpose);
        let (queue, total_playable, total_beats) =
            build_playback_queue(&tokens, humanize_percent, hold_percent);
        if queue.is_empty() {
            return false;
        }

        self.update_live(bpm, loop_enabled, cfg);
        let countdown = cfg.countdown_seconds;
        let (warmup_queue, warmup_beats) = if cfg.warmup_enabled {
            build_warmup_queue(&tokens, bpm.clamp(30, 500), hold_percent, None)
        } else {
            (Vec::new(), 0.0)
        };

        self.stop_flag.store(false, Ordering::SeqCst);
        self.is_playing.store(true, Ordering::SeqCst);
        self.is_paused.store(false, Ordering::SeqCst);

        let sender = Arc::clone(&self.sender);
        let status = Arc::clone(&self.status);
        let live = Arc::clone(&self.live);
        let bpm_atom = Arc::clone(&self.bpm);
        let loop_atom = Arc::clone(&self.loop_enabled);
        let playing_atom = Arc::clone(&self.is_playing);
        let paused_atom = Arc::clone(&self.is_paused);
        let stop_atom = Arc::clone(&self.stop_flag);

        self.thread = Some(thread::spawn(move || {
            run_playback_loop(
                sender,
                status,
                live,
                bpm_atom,
                loop_atom,
                playing_atom,
                paused_atom,
                stop_atom,
                queue,
                total_playable,
                total_beats,
                countdown,
                warmup_queue,
                warmup_beats,
            );
        }));
        true
    }

    pub fn toggle_pause(&self) {
        if !self.is_playing.load(Ordering::Relaxed) {
            return;
        }
        let next = !self.is_paused.load(Ordering::Relaxed);
        self.is_paused.store(next, Ordering::SeqCst);
        if next {
            self.sender.release_all();
        }
        let mut g = self.status.lock().unwrap_or_else(|e| e.into_inner());
        g.is_playing = true;
        g.is_paused = next;
        g.status_text = if next {
            "PAUSED".to_string()
        } else {
            "ACTIVE · PLAYING".to_string()
        };
    }

    pub fn stop(&mut self) {
        self.is_playing.store(false, Ordering::SeqCst);
        self.is_paused.store(false, Ordering::SeqCst);
        self.stop_flag.store(true, Ordering::SeqCst);
        self.sender.release_all();
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
        let mut g = self.status.lock().unwrap_or_else(|e| e.into_inner());
        *g = PlayerStatus {
            status_text: "STOPPED".to_string(),
            ..Default::default()
        };
    }
}

impl Drop for PianoPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[allow(clippy::too_many_arguments)]
fn run_playback_loop(
    sender: Arc<Win32KeySender>,
    status: Arc<Mutex<PlayerStatus>>,
    live: Arc<Mutex<LiveSettings>>,
    bpm_atom: Arc<AtomicU32>,
    loop_atom: Arc<AtomicBool>,
    playing_atom: Arc<AtomicBool>,
    paused_atom: Arc<AtomicBool>,
    stop_atom: Arc<AtomicBool>,
    queue: Vec<PlaybackEvent>,
    total_playable: usize,
    total_beats: f64,
    countdown: u32,
    warmup_queue: Vec<PlaybackEvent>,
    warmup_beats: f64,
) {
    unsafe {
        timeBeginPeriod(1);
    }

    let mut idx = 0usize;
    let mut active_keys: BTreeSet<char> = BTreeSet::new();

    let set_status = |st: PlayerStatus| {
        let mut g = status.lock().unwrap_or_else(|e| e.into_inner());
        *g = st;
    };

    'playback: {
        // Countdown phase
        for sec in (1..=countdown).rev() {
            if stop_atom.load(Ordering::Relaxed) {
                break 'playback;
            }
            set_status(PlayerStatus {
                is_playing: true,
                is_paused: false,
                progress_pct: 0.0,
                current_note: 0,
                total_notes: total_playable,
                elapsed_sec: 0.0,
                remaining_sec: sec as f32,
                total_sec: countdown as f32,
                active_keys: Vec::new(),
                status_text: format!("STARTING IN {sec}s"),
            });
            let end = Instant::now() + Duration::from_secs(1);
            while Instant::now() < end {
                if stop_atom.load(Ordering::Relaxed) {
                    break 'playback;
                }
                thread::sleep(Duration::from_millis(15));
            }
        }

        wait_modifiers_released(Duration::from_millis(450));

        // Optional 1-5s warmup phase using top 3-5 keys fading into beat 0
        if !warmup_queue.is_empty() && warmup_beats > 0.0 {
            let mut w_idx = 0usize;
            let mut w_beat = 0.0f64;
            let mut w_last = Instant::now();
            let mut w_last_ui = Instant::now() - Duration::from_millis(100);
            let mut w_active: BTreeSet<char> = BTreeSet::new();
            let mut was_paused = false;

            while !stop_atom.load(Ordering::Relaxed) && playing_atom.load(Ordering::Relaxed) {
                if paused_atom.load(Ordering::Relaxed) {
                    was_paused = true;
                    thread::sleep(Duration::from_millis(15));
                    continue;
                }
                if was_paused {
                    was_paused = false;
                    wait_modifiers_released(Duration::from_millis(450));
                    w_last = Instant::now();
                    continue;
                }

                let now = Instant::now();
                let dt = now.duration_since(w_last).as_secs_f64();
                w_last = now;
                let cur_bpm = bpm_atom.load(Ordering::Relaxed).max(30) as f64;
                let bps = cur_bpm / 60.0;
                w_beat += dt * bps;

                let live_snap = live.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let target_hwnd = if live_snap.target_mode == "Application Choose" {
                    live_snap.target_hwnd
                } else {
                    None
                };

                while w_idx < warmup_queue.len() && warmup_queue[w_idx].beat <= w_beat {
                    let ev = &warmup_queue[w_idx];
                    sender.send_notes(
                        &ev.notes,
                        ev.is_down,
                        &live_snap.key_send_mode,
                        live_snap.shift_pre_delay_ms,
                        live_snap.chord_spread_ms,
                        target_hwnd,
                    );
                    if ev.is_down {
                        w_active.extend(&ev.notes);
                    } else {
                        for c in &ev.notes {
                            w_active.remove(c);
                        }
                    }
                    w_idx += 1;
                }

                if w_beat >= warmup_beats && w_idx >= warmup_queue.len() {
                    break;
                }

                if now.duration_since(w_last_ui) >= Duration::from_millis(45) {
                    w_last_ui = now;
                    let total_w = (warmup_beats / bps) as f32;
                    let elapsed_w = ((w_beat / bps) as f32).clamp(0.0, total_w);
                    let rem_w = ((warmup_beats - w_beat) / bps).max(0.0) as f32;
                    set_status(PlayerStatus {
                        is_playing: true,
                        is_paused: false,
                        progress_pct: 0.0,
                        current_note: 0,
                        total_notes: total_playable,
                        elapsed_sec: elapsed_w,
                        remaining_sec: rem_w,
                        total_sec: total_w,
                        active_keys: w_active.iter().copied().collect(),
                        status_text: "WARMUP · TOP KEYS".to_string(),
                    });
                }

                thread::sleep(Duration::from_millis(1));
            }
            sender.release_all();
        }

        // Main playback loop
        let mut last_t = Instant::now();
        let mut current_beat = 0.0f64;
        let mut last_ui = Instant::now() - Duration::from_millis(100);
        let mut was_paused = false;

        while !stop_atom.load(Ordering::Relaxed) && playing_atom.load(Ordering::Relaxed) {
            if paused_atom.load(Ordering::Relaxed) {
                was_paused = true;
                thread::sleep(Duration::from_millis(15));
                continue;
            }
            if was_paused {
                was_paused = false;
                wait_modifiers_released(Duration::from_millis(450));
                last_t = Instant::now();
                continue;
            }

            let now = Instant::now();
            let dt = now.duration_since(last_t).as_secs_f64();
            last_t = now;

            let cur_bpm = bpm_atom.load(Ordering::Relaxed).max(30) as f64;
            let bps = cur_bpm / 60.0;
            current_beat += dt * bps;

            let live_snap = live.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let target_hwnd = if live_snap.target_mode == "Application Choose" {
                live_snap.target_hwnd
            } else {
                None
            };

            while idx < queue.len() && queue[idx].beat <= current_beat {
                let ev = &queue[idx];
                sender.send_notes(
                    &ev.notes,
                    ev.is_down,
                    &live_snap.key_send_mode,
                    live_snap.shift_pre_delay_ms,
                    live_snap.chord_spread_ms,
                    target_hwnd,
                );
                if ev.is_down {
                    active_keys.extend(&ev.notes);
                } else {
                    for c in &ev.notes {
                        active_keys.remove(c);
                    }
                }
                idx += 1;
            }

            if idx >= queue.len() {
                if loop_atom.load(Ordering::Relaxed) {
                    idx = 0;
                    current_beat = 0.0;
                    active_keys.clear();
                    sender.release_all();
                    continue;
                }
                break;
            }

            if now.duration_since(last_ui) >= Duration::from_millis(45) {
                last_ui = now;
                let note_idx = queue[idx.min(queue.len().saturating_sub(1))].token_index;
                let pct = ((note_idx as f32 * 100.0) / total_playable.max(1) as f32).clamp(0.0, 100.0);
                let total_sec = (total_beats / bps.max(0.1)) as f32;
                let elapsed_sec = ((current_beat / bps.max(0.1)) as f32).clamp(0.0, total_sec);
                let rem_sec = ((total_beats - current_beat) / bps.max(0.1)).max(0.0) as f32;
                set_status(PlayerStatus {
                    is_playing: true,
                    is_paused: false,
                    progress_pct: pct,
                    current_note: note_idx,
                    total_notes: total_playable,
                    elapsed_sec,
                    remaining_sec: rem_sec,
                    total_sec,
                    active_keys: active_keys.iter().copied().collect(),
                    status_text: "ACTIVE · PLAYING".to_string(),
                });
            }

            thread::sleep(Duration::from_millis(1));
        }
    }

    sender.release_all();
    let completed = idx >= queue.len() && !stop_atom.load(Ordering::Relaxed);
    playing_atom.store(false, Ordering::SeqCst);
    paused_atom.store(false, Ordering::SeqCst);
    unsafe {
        timeEndPeriod(1);
    }

    set_status(PlayerStatus {
        is_playing: false,
        is_paused: false,
        progress_pct: if completed { 100.0 } else { 0.0 },
        current_note: if completed { total_playable } else { 0 },
        total_notes: total_playable,
        elapsed_sec: 0.0,
        remaining_sec: 0.0,
        total_sec: 0.0,
        active_keys: Vec::new(),
        status_text: if completed {
            "COMPLETED".to_string()
        } else {
            "STOPPED".to_string()
        },
    });
}
