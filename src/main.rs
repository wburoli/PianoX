#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod constants;
mod hotkeys;
mod hud;
mod key_sender;
mod online_sheets;
mod parser;
mod player;
mod win32_stealth;

use app::PianoXApp;
use config::{get_config_path, get_sheets_dir, load_all_songs, load_config};
use constants::APP_VERSION;
use key_sender::list_open_windows;
use online_sheets::fallback_catalog;
use parser::{analyze_top_keys, build_playback_queue, build_warmup_queue, parse_vp_sheet};
use win32_stealth::{compute_main_window_rect, ensure_admin, is_admin};

fn print_help() {
    println!(
        "PianoX v{APP_VERSION} — Native Rust Windows VirtualPiano Macro Studio\n\
         Usage:\n\
         \tPianoX.exe [OPTIONS]\n\
         \n\
         Options:\n\
         \t--help, -h     Show this help message and exit\n\
         \t--smoke        Run non-GUI self-check (config, presets, parser, warmup, windows) and exit\n\
         \t--no-elevate   Skip UAC auto-elevation even if enabled in config"
    );
}

fn run_smoke() -> i32 {
    let cfg = load_config();
    let cfg_path = get_config_path();
    let sheets_dir = get_sheets_dir(&cfg);
    let songs = load_all_songs(&cfg);
    let preset_count = songs.iter().filter(|s| s.is_preset).count();
    let sheet_count = songs.len().saturating_sub(preset_count);

    let sample_sheet = songs
        .first()
        .map(|s| s.sheet.as_str())
        .unwrap_or("[6p] a s d - f | g");
    let tokens = parse_vp_sheet(sample_sheet, cfg.transpose);
    let (queue, playable, total_beats) =
        build_playback_queue(&tokens, cfg.humanize_percent, cfg.hold_percent);
    let top_keys = analyze_top_keys(&tokens, 3, 5);
    let (warmup_queue, warmup_beats) =
        build_warmup_queue(&tokens, cfg.bpm, cfg.hold_percent, Some(2.0));

    let windows = list_open_windows();
    let (win_size, win_pos) = compute_main_window_rect();
    let fb_catalog = fallback_catalog();

    println!(
        "PianoX v{APP_VERSION} smoke check OK:\n\
         - admin: {}\n\
         - config_path: {} (exists: {})\n\
         - sheets_dir: {}\n\
         - songs: {} total ({} presets, {} custom sheets)\n\
         - parser: {} tokens -> {} playable notes, {} events, {:.2} beats\n\
         - warmup: top_keys={:?}, {} events, {:.2} beats\n\
         - window_rect: {}x{} at ({}, {})\n\
         - open_windows: {}\n\
         - fallback_online_catalog: {} entries",
        is_admin(),
        cfg_path.display(),
        cfg_path.exists(),
        sheets_dir.display(),
        songs.len(),
        preset_count,
        sheet_count,
        tokens.len(),
        playable,
        queue.len(),
        total_beats,
        top_keys,
        warmup_queue.len(),
        warmup_beats,
        win_size[0],
        win_size[1],
        win_pos[0],
        win_pos[1],
        windows.len(),
        fb_catalog.len(),
    );

    if preset_count < 5 || queue.is_empty() || top_keys.is_empty() || warmup_queue.is_empty() {
        eprintln!("Smoke check assertion failed!");
        return 1;
    }
    0
}

fn load_app_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/pianox.ico");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width: w,
        height: h,
    })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        return;
    }
    if args.iter().any(|a| a == "--smoke") {
        let code = run_smoke();
        std::process::exit(code);
    }

    let cfg = load_config();
    if !ensure_admin(cfg.auto_elevate) {
        return;
    }

    let (win_size, win_pos) = compute_main_window_rect();
    let min_w = 840.0_f32.min(win_size[0]);
    let min_h = 540.0_f32.min(win_size[1]);

    let mut vp = egui::ViewportBuilder::default()
        .with_title(format!("PianoX v{APP_VERSION} — Keyboard Macro Studio"))
        .with_inner_size(win_size)
        .with_min_inner_size([min_w, min_h])
        .with_position(win_pos);

    if cfg.always_on_top {
        vp = vp.with_always_on_top();
    }
    if let Some(icon) = load_app_icon() {
        vp = vp.with_icon(std::sync::Arc::new(icon));
    }

    let native_options = eframe::NativeOptions {
        viewport: vp,
        ..Default::default()
    };

    let _ = eframe::run_native(
        "PianoX",
        native_options,
        Box::new(move |cc| Ok(Box::new(PianoXApp::new(cc, cfg)))),
    );
}

#[cfg(test)]
mod tests {
    use std::fs;

    use crate::config::{
        delete_sheet_file, load_all_songs_from_dir, save_sheet_file_to_dir, PianoConfig,
    };
    use crate::hotkeys::parse_hotkey;
    use crate::key_sender::{map_char, map_key_str};
    use crate::online_sheets::parse_online_sheet_raw;
    use crate::parser::{
        analyze_top_keys, build_playback_queue, build_warmup_queue, is_allowed_note_char,
        parse_vp_sheet, transpose_char, TokenKind,
    };

    #[test]
    fn test_parse_chords_rests_annotations_and_transpose() {
        let tokens = parse_vp_sheet("~accel.~ [6fj] - | a TRANS+12", 0);
        assert!(tokens
            .iter()
            .any(|t| t.kind == TokenKind::Chord && t.notes == vec!['6', 'f', 'j']));
        assert!(tokens
            .iter()
            .any(|t| t.kind == TokenKind::Rest && t.symbol == '-'));
        assert!(tokens
            .iter()
            .any(|t| t.kind == TokenKind::Rest && t.symbol == '|'));
        assert!(!tokens
            .iter()
            .any(|t| t.notes.contains(&'~') || t.notes.contains(&'T')));
        assert_eq!(transpose_char('1', 1), '!');
        assert_eq!(transpose_char('1', 0), '1');
    }

    #[test]
    fn test_only_allowed_keys_and_block_esc_fkey_space_tab() {
        let tokens = parse_vp_sheet("0 1 9 a z A Z ! @ [ywrohda9] [^ZOD] \x1b \t", 0);
        let played: Vec<char> = tokens
            .iter()
            .filter(|t| matches!(t.kind, TokenKind::Single | TokenKind::Chord))
            .flat_map(|t| t.notes.iter().copied())
            .collect();

        for ch in ['0', '1', '9', 'a', 'z', 'A', 'Z', '!', '@', '^'] {
            assert!(played.contains(&ch), "expected {ch} in played notes");
        }
        assert!(!played.contains(&'\x1b'));
        assert!(!played.contains(&'\t'));
        assert!(!played.contains(&' '));
        assert!(tokens.iter().any(|t| t.kind == TokenKind::Space));

        // Key sender mapping strictly allows 0-9, a-z, A-Z, mapped symbols and blocks Esc, Space, Tab, F1-F24
        for ch in ['0', '9', 'a', 'z', 'A', 'Z', '!', '@', '\\', '/'] {
            assert!(is_allowed_note_char(ch));
            assert!(map_char(ch).is_some(), "expected map_char({ch:?}) Some");
        }
        for bad in [' ', '\x1b', '\t', '\n', '\r'] {
            assert!(!is_allowed_note_char(bad));
            assert!(map_char(bad).is_none(), "expected map_char({bad:?}) None");
        }
        assert!(map_key_str("F1").is_none());
        assert!(map_key_str("F12").is_none());
        assert!(map_key_str("F24").is_none());
        assert!(map_key_str("ESC").is_none());
        assert!(map_key_str("TAB").is_none());
        assert!(map_key_str("SPACE").is_none());
    }

    #[test]
    fn test_space_waits_and_playback_queue() {
        let tokens = parse_vp_sheet("[6fj] a - b", 0);
        let (queue, playable, total_beats) = build_playback_queue(&tokens, 12, 80);
        assert_eq!(playable, 3);
        assert_eq!(queue.len(), 6);
        assert!(total_beats > 0.0);

        // Spaces add 0.30 beat pure wait without emitting key events
        let space_tokens = parse_vp_sheet("a   b", 0);
        let (sq, sp_playable, sp_beats) = build_playback_queue(&space_tokens, 0, 80);
        assert_eq!(sp_playable, 2);
        assert_eq!(sq.len(), 4);
        // 1 note (0.50) + 1 collapsed space (0.30) + 1 note hold (0.40) = 1.20 beats
        assert!((sp_beats - 1.20).abs() < 0.01);
    }

    #[test]
    fn test_warmup_top_keys_and_queue() {
        let tokens = parse_vp_sheet("o o o o t t t w w y y [8o] [5t] [8w] 9 a b c", 0);
        let top = analyze_top_keys(&tokens, 3, 5);
        assert!(top.len() >= 3 && top.len() <= 5);
        assert_eq!(top[0], 'o');

        let (warmup, w_beats) = build_warmup_queue(&tokens, 120, 80, Some(2.5));
        assert!(w_beats > 0.0);
        assert!(!warmup.is_empty());
        let downs = warmup.iter().filter(|e| e.is_down).count();
        let ups = warmup.iter().filter(|e| !e.is_down).count();
        assert_eq!(downs, ups);
        for ev in &warmup {
            for n in &ev.notes {
                assert!(top.contains(n));
            }
        }
    }

    #[test]
    fn test_sheets_save_load_bpm_headers_and_delete() {
        let tmp = std::env::temp_dir().join(format!(
            "pianox_rs_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&tmp).unwrap();

        let cfg = PianoConfig::default();
        let dest = save_sheet_file_to_dir(&tmp, "My Song", "[6p] a s d", Some(184)).unwrap();
        assert!(dest.exists());
        let saved_text = fs::read_to_string(&dest).unwrap();
        assert!(saved_text.starts_with("; BPM: 184"));

        // Also verify legacy ~BPM:140~ header works
        let legacy_path = tmp.join("Legacy Song.txt");
        fs::write(&legacy_path, "~BPM:140~\na s d f").unwrap();

        let songs = load_all_songs_from_dir(&cfg, &tmp);
        assert!(songs.iter().any(|s| s.is_preset));
        let my_song = songs
            .iter()
            .find(|s| !s.is_preset && s.title == "My Song")
            .unwrap();
        assert_eq!(my_song.bpm, 184);
        assert_eq!(my_song.sheet, "[6p] a s d");

        let leg_song = songs
            .iter()
            .find(|s| !s.is_preset && s.title == "Legacy Song")
            .unwrap();
        assert_eq!(leg_song.bpm, 140);
        assert_eq!(leg_song.sheet, "a s d f");

        assert!(delete_sheet_file(&dest));
        assert!(!dest.exists());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_hotkeys_and_online_header_parse() {
        let h1 = parse_hotkey("CTRL+0");
        assert_ne!(h1.mod_vk, 0);
        assert_eq!(h1.main_vk, b'0' as i32);

        let h2 = parse_hotkey("MOUSE4");
        assert_eq!(h2.mod_vk, 0);
        assert_eq!(h2.main_vk, 0x05);

        let h3 = parse_hotkey("F12");
        assert_eq!(h3.main_vk, 0x7B);

        let online = parse_online_sheet_raw("; Tempo: 175\n; Transpose: -2\n; Difficulty: Hard\n[6p] [7a] s d");
        assert_eq!(online.bpm, 175);
        assert_eq!(online.transpose, -2);
        assert_eq!(online.difficulty, "Hard");
        assert_eq!(online.sheet, "[6p] [7a] s d");
    }
}
