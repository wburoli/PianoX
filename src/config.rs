//! Config and sheets folder persistence for PianoX.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::constants::PRESET_SONGS;
use crate::parser::{count_playable_tokens, parse_vp_sheet};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PianoConfig {
    pub bpm: u32,
    pub humanize_percent: i32,
    pub hold_percent: i32,
    pub transpose: i32,
    pub loop_enabled: bool,
    pub play_pause_key: String,
    pub stop_key: String,
    pub key_send_mode: String,
    pub shift_pre_delay_ms: u32,
    pub chord_spread_ms: u32,
    pub countdown_seconds: u32,
    pub warmup_enabled: bool,
    pub show_hud: bool,
    pub always_on_top: bool,
    pub hide_from_capture: bool,
    pub auto_elevate: bool,
    pub target_mode: String,
    pub target_window_title: String,
    pub sheets_folder: String,
    pub accent_color: String,
    pub bg_color: String,
    pub card_color: String,
    pub hud_position: String,
    pub favorites: Vec<String>,
}

impl Default for PianoConfig {
    fn default() -> Self {
        Self {
            bpm: 120,
            humanize_percent: 12,
            hold_percent: 80,
            transpose: 0,
            loop_enabled: false,
            play_pause_key: "CTRL+0".to_string(),
            stop_key: "CTRL+9".to_string(),
            key_send_mode: "ScanCode".to_string(),
            shift_pre_delay_ms: 4,
            chord_spread_ms: 5,
            countdown_seconds: 0,
            warmup_enabled: true,
            show_hud: true,
            always_on_top: false,
            hide_from_capture: true,
            auto_elevate: false,
            target_mode: "All Applications".to_string(),
            target_window_title: String::new(),
            sheets_folder: String::new(),
            accent_color: "#FFFFFF".to_string(),
            bg_color: "#050506".to_string(),
            card_color: "#0B0B0E".to_string(),
            hud_position: "Left-Middle".to_string(),
            favorites: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SongItem {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub bpm: u32,
    pub transpose: i32,
    pub is_preset: bool,
    pub is_favorite: bool,
    pub file_path: Option<PathBuf>,
    pub note_count: usize,
    pub sheet: String,
}

pub fn get_base_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            return parent.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn get_config_path() -> PathBuf {
    get_base_dir().join("pianox_config.json")
}

pub fn get_sheets_dir(cfg: &PianoConfig) -> PathBuf {
    let custom = cfg.sheets_folder.trim();
    let folder = if custom.is_empty() {
        get_base_dir().join("sheets")
    } else {
        PathBuf::from(custom)
    };
    let _ = fs::create_dir_all(&folder);
    folder
}

pub fn load_config() -> PianoConfig {
    let path = get_config_path();
    if path.exists() {
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<PianoConfig>(&raw) {
                return cfg;
            }
        }
    }
    PianoConfig::default()
}

pub fn save_config(cfg: &PianoConfig) -> std::io::Result<()> {
    let path = get_config_path();
    let json = serde_json::to_string_pretty(cfg).unwrap_or_else(|_| "{}".to_string());
    fs::write(path, json)
}

/// Extract BPM from `; BPM: N`, `; Tempo: N`, or `~BPM:N~` headers, returning (Option<bpm>, cleaned_sheet).
pub fn parse_sheet_header(raw: &str, default_bpm: u32) -> (u32, String) {
    let mut found_bpm: Option<u32> = None;
    let mut kept_lines = Vec::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();

        if lower.starts_with(';') {
            if let Some(val) = extract_colon_number(&lower, "bpm:")
                .or_else(|| extract_colon_number(&lower, "tempo:"))
            {
                if found_bpm.is_none() {
                    found_bpm = Some(val);
                }
                continue;
            }
        }

        // Handle inline or standalone ~BPM:123~
        let mut line_cleaned = line.to_string();
        if let Some((bpm_val, stripped)) = strip_tilde_bpm(&line_cleaned) {
            if found_bpm.is_none() {
                found_bpm = Some(bpm_val);
            }
            line_cleaned = stripped;
        }

        if !line_cleaned.trim().is_empty() || !kept_lines.is_empty() {
            kept_lines.push(line_cleaned);
        }
    }

    let clean = kept_lines.join("\n").trim().to_string();
    let bpm = found_bpm.unwrap_or(default_bpm).clamp(30, 500);
    (bpm, clean)
}

fn extract_colon_number(lower: &str, key: &str) -> Option<u32> {
    let pos = lower.find(key)?;
    let after = lower[pos + key.len()..].trim_start();
    let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

fn strip_tilde_bpm(line: &str) -> Option<(u32, String)> {
    let lower = line.to_ascii_lowercase();
    let start = lower.find("~bpm:")?;
    let after_prefix = &lower[start + 5..];
    let end_rel = after_prefix.find('~')?;
    let num_str = &after_prefix[..end_rel];
    let bpm = num_str.trim().parse::<u32>().ok()?;
    let end_abs = start + 5 + end_rel + 1;
    let mut out = String::with_capacity(line.len());
    out.push_str(&line[..start]);
    out.push_str(line[end_abs..].trim_start());
    Some((bpm, out))
}

pub fn load_all_songs_from_dir(cfg: &PianoConfig, sheets_dir: &Path) -> Vec<SongItem> {
    let mut songs = Vec::new();
    for p in PRESET_SONGS {
        let is_fav = cfg.favorites.iter().any(|f| f == p.id);
        let note_count = count_playable_tokens(&parse_vp_sheet(p.sheet, 0));
        songs.push(SongItem {
            id: p.id.to_string(),
            title: p.title.to_string(),
            artist: p.artist.to_string(),
            bpm: p.bpm,
            transpose: p.transpose,
            is_preset: true,
            is_favorite: is_fav,
            file_path: None,
            note_count,
            sheet: p.sheet.to_string(),
        });
    }

    let mut files: Vec<PathBuf> = fs::read_dir(sheets_dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("txt"))
                    .unwrap_or(false)
        })
        .collect();

    files.sort_by(|a, b| {
        let sa = a.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        let sb = b.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        sa.cmp(&sb)
    });

    for file in files {
        let Ok(bytes) = fs::read(&file) else {
            continue;
        };
        let raw = String::from_utf8_lossy(&bytes);
        let raw = raw.trim_start_matches('\u{feff}').trim();
        if raw.is_empty() {
            continue;
        }
        let (bpm, clean_sheet) = parse_sheet_header(raw, cfg.bpm);
        let fname = file.file_name().and_then(|s| s.to_str()).unwrap_or("sheet.txt");
        let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("Untitled");
        let sid = format!("file:{fname}");
        let is_fav = cfg.favorites.iter().any(|f| f == &sid);
        let note_count = count_playable_tokens(&parse_vp_sheet(&clean_sheet, 0));

        songs.push(SongItem {
            id: sid,
            title: stem.to_string(),
            artist: "Sheet File".to_string(),
            bpm,
            transpose: 0,
            is_preset: false,
            is_favorite: is_fav,
            file_path: Some(file),
            note_count,
            sheet: clean_sheet,
        });
    }

    songs
}

pub fn load_all_songs(cfg: &PianoConfig) -> Vec<SongItem> {
    let dir = get_sheets_dir(cfg);
    load_all_songs_from_dir(cfg, &dir)
}

pub fn sanitize_sheet_filename(title: &str) -> String {
    let trimmed = title.trim();
    let base = if trimmed.is_empty() { "Untitled" } else { trimmed };
    let cleaned: String = base
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            _ => c,
        })
        .collect();
    let res = cleaned.trim().to_string();
    if res.is_empty() {
        "Untitled".to_string()
    } else {
        res
    }
}

pub fn save_sheet_file_to_dir(
    sheets_dir: &Path,
    title: &str,
    sheet_text: &str,
    bpm: Option<u32>,
) -> std::io::Result<PathBuf> {
    fs::create_dir_all(sheets_dir)?;
    let safe = sanitize_sheet_filename(title);
    let dest = sheets_dir.join(format!("{safe}.txt"));
    let (_, clean_body) = parse_sheet_header(sheet_text, 120);
    let body = if let Some(b) = bpm {
        format!("; BPM: {}\n{}", b.clamp(30, 500), clean_body)
    } else {
        clean_body
    };
    fs::write(&dest, body)?;
    Ok(dest)
}

pub fn save_sheet_file(
    cfg: &PianoConfig,
    title: &str,
    sheet_text: &str,
    bpm: Option<u32>,
) -> std::io::Result<PathBuf> {
    let dir = get_sheets_dir(cfg);
    save_sheet_file_to_dir(&dir, title, sheet_text, bpm)
}

pub fn delete_sheet_file(path: &Path) -> bool {
    if path.exists() && path.is_file() {
        fs::remove_file(path).is_ok()
    } else {
        false
    }
}
