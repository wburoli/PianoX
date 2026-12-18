//! VirtualPiano sheet parser, transposer, and playback/warmup queue builder.

use std::collections::HashMap;

use rand::Rng;

use crate::constants::KEY_SCALE_61;
use crate::key_sender::map_symbol;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenKind {
    Single,
    Chord,
    Space,
    Rest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VpToken {
    pub kind: TokenKind,
    pub notes: Vec<char>,
    pub symbol: char,
    pub count: usize,
}

#[derive(Debug, Clone)]
pub struct PlaybackEvent {
    pub beat: f64,
    pub is_down: bool,
    pub notes: Vec<char>,
    pub token_index: usize,
}

/// Allow `0-9`, `a-z`, `A-Z`, and mapped keyboard symbols ONLY.
/// Strictly rejects Esc, F-keys, Space, Tab, and control chars.
pub fn is_allowed_note_char(ch: char) -> bool {
    ch.is_ascii_digit()
        || ch.is_ascii_lowercase()
        || ch.is_ascii_uppercase()
        || map_symbol(ch).is_some()
}

pub fn transpose_char(ch: char, semitones: i32) -> char {
    if semitones == 0 {
        return ch;
    }
    if let Some(idx) = KEY_SCALE_61.chars().position(|c| c == ch) {
        let len = KEY_SCALE_61.len() as i32;
        let shifted = (idx as i32 + semitones).clamp(0, len - 1) as usize;
        if let Some(candidate) = KEY_SCALE_61.chars().nth(shifted) {
            if is_allowed_note_char(candidate) {
                return candidate;
            }
        }
    }
    ch
}

fn strip_annotations_and_directives(raw_input: &str) -> String {
    let mut lines_out = String::with_capacity(raw_input.len());
    for line in raw_input.lines() {
        if line.trim_start().starts_with(';') {
            continue;
        }
        lines_out.push_str(line);
        lines_out.push(' ');
    }

    // Strip ~annotations~ (non-greedy within string)
    let mut no_tilde = String::with_capacity(lines_out.len());
    let mut in_tilde = false;
    for ch in lines_out.chars() {
        if ch == '~' {
            in_tilde = !in_tilde;
        } else if !in_tilde {
            no_tilde.push(ch);
        }
    }

    // Strip TRANS+N / TRANS-N directives (case-insensitive)
    let mut no_trans = String::with_capacity(no_tilde.len());
    let bytes = no_tilde.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 6 <= bytes.len() && bytes[i..i + 5].eq_ignore_ascii_case(b"TRANS") {
            let sign = bytes[i + 5];
            if (sign == b'+' || sign == b'-')
                && i + 6 < bytes.len()
                && bytes[i + 6].is_ascii_digit()
            {
                let mut j = i + 6;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                i = j;
                continue;
            }
        }
        // Safe char advance
        let rest = &no_tilde[i..];
        if let Some(ch) = rest.chars().next() {
            no_trans.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    // Collapse whitespace into single spaces and trim
    let mut collapsed = String::with_capacity(no_trans.len());
    let mut last_was_space = true;
    for ch in no_trans.chars() {
        if ch.is_whitespace() {
            if !last_was_space {
                collapsed.push(' ');
                last_was_space = true;
            }
        } else {
            collapsed.push(ch);
            last_was_space = false;
        }
    }
    if collapsed.ends_with(' ') {
        collapsed.pop();
    }
    collapsed
}

pub fn parse_vp_sheet(raw_input: &str, transpose: i32) -> Vec<VpToken> {
    if raw_input.trim().is_empty() {
        return Vec::new();
    }
    let cleaned = strip_annotations_and_directives(raw_input);
    let chars: Vec<char> = cleaned.chars().collect();
    let n = chars.len();
    let mut tokens = Vec::new();
    let mut pos = 0;

    while pos < n {
        let ch = chars[pos];
        if ch == ' ' {
            tokens.push(VpToken {
                kind: TokenKind::Space,
                notes: Vec::new(),
                symbol: ' ',
                count: 1,
            });
            pos += 1;
            continue;
        }

        if ch == '[' {
            if let Some(rel_close) = chars[pos + 1..].iter().position(|&c| c == ']') {
                let close_pos = pos + 1 + rel_close;
                let mut notes = Vec::new();
                for &c in &chars[pos + 1..close_pos] {
                    if is_allowed_note_char(c) {
                        let t = transpose_char(c, transpose);
                        if is_allowed_note_char(t) {
                            notes.push(t);
                        }
                    }
                }
                if notes.len() == 1 {
                    tokens.push(VpToken {
                        kind: TokenKind::Single,
                        notes,
                        symbol: '\0',
                        count: 1,
                    });
                } else if notes.len() > 1 {
                    tokens.push(VpToken {
                        kind: TokenKind::Chord,
                        notes,
                        symbol: '\0',
                        count: 1,
                    });
                }
                pos = close_pos + 1;
            } else {
                pos += 1;
            }
            continue;
        }

        if ch == '-' || ch == '|' {
            let mut cnt = 0;
            while pos < n && chars[pos] == ch {
                cnt += 1;
                pos += 1;
            }
            tokens.push(VpToken {
                kind: TokenKind::Rest,
                notes: Vec::new(),
                symbol: ch,
                count: cnt,
            });
            continue;
        }

        if is_allowed_note_char(ch) {
            let note = transpose_char(ch, transpose);
            if is_allowed_note_char(note) {
                tokens.push(VpToken {
                    kind: TokenKind::Single,
                    notes: vec![note],
                    symbol: '\0',
                    count: 1,
                });
            }
        }
        pos += 1;
    }

    tokens
}

pub fn count_playable_tokens(tokens: &[VpToken]) -> usize {
    tokens
        .iter()
        .filter(|t| matches!(t.kind, TokenKind::Single | TokenKind::Chord))
        .count()
}

pub fn build_playback_queue(
    tokens: &[VpToken],
    humanize_percent: i32,
    hold_percent: i32,
) -> (Vec<PlaybackEvent>, usize, f64) {
    let unit_beats = 0.50;
    let space_beats = 0.30;
    let dash_beats = 0.50;
    let bar_beats = 1.00;

    let hold_mult = (hold_percent as f64 / 100.0).clamp(0.1, 1.5);
    let max_jitter = (humanize_percent.clamp(0, 100) as f64 / 100.0) * 0.08;

    let mut rng = rand::thread_rng();
    let mut queue = Vec::with_capacity(tokens.len() * 2);
    let mut beat_pos = 0.0;
    let mut playable = 0;

    for tok in tokens {
        match tok.kind {
            TokenKind::Rest => {
                let unit = if tok.symbol == '|' { bar_beats } else { dash_beats };
                beat_pos += unit * (tok.count as f64);
            }
            TokenKind::Space => {
                beat_pos += space_beats;
            }
            TokenKind::Single | TokenKind::Chord => {
                playable += 1;
                let jitter = if max_jitter > 0.0 {
                    rng.gen_range(-max_jitter..=max_jitter)
                } else {
                    0.0
                };
                let down_beat = (beat_pos + jitter).max(0.0);
                let up_beat = down_beat + unit_beats * hold_mult;

                queue.push(PlaybackEvent {
                    beat: down_beat,
                    is_down: true,
                    notes: tok.notes.clone(),
                    token_index: playable,
                });
                queue.push(PlaybackEvent {
                    beat: up_beat,
                    is_down: false,
                    notes: tok.notes.clone(),
                    token_index: playable,
                });
                beat_pos += unit_beats;
            }
        }
    }

    queue.sort_by(|a, b| a.beat.partial_cmp(&b.beat).unwrap_or(std::cmp::Ordering::Equal));
    let total_beats = queue.last().map(|e| e.beat).unwrap_or(0.0);
    (queue, playable, total_beats)
}

/// Return the 3-5 most frequent playable keys in the parsed sheet.
pub fn analyze_top_keys(tokens: &[VpToken], min_k: usize, max_k: usize) -> Vec<char> {
    let mut counts: HashMap<char, usize> = HashMap::new();
    for tok in tokens {
        if matches!(tok.kind, TokenKind::Single | TokenKind::Chord) {
            for &n in &tok.notes {
                if is_allowed_note_char(n) {
                    *counts.entry(n).or_insert(0) += 1;
                }
            }
        }
    }
    if counts.is_empty() {
        return Vec::new();
    }

    let mut ranked: Vec<(char, usize)> = counts.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let lo = min_k.min(max_k);
    let hi = max_k.max(min_k);
    let k = if lo == hi {
        ranked.len().min(lo)
    } else {
        let span = hi - lo + 1;
        let pick = lo + (tokens.len() % span);
        ranked.len().min(pick)
    };
    ranked.into_iter().take(k).map(|(c, _)| c).collect()
}

/// Build a 1-5s human-like warmup rhythm using the 3-5 most common keys that fades into beat 0.
pub fn build_warmup_queue(
    tokens: &[VpToken],
    bpm: u32,
    hold_percent: i32,
    duration_sec: Option<f64>,
) -> (Vec<PlaybackEvent>, f64) {
    let top_keys = analyze_top_keys(tokens, 3, 5);
    if top_keys.is_empty() {
        return (Vec::new(), 0.0);
    }

    let mut rng = rand::thread_rng();
    let dur = duration_sec
        .unwrap_or_else(|| rng.gen_range(1.6..=4.4))
        .clamp(1.0, 5.0);
    let bps = (bpm.max(30) as f64 / 60.0).max(0.5);
    let total_beats = dur * bps;
    let hold_mult = (hold_percent as f64 / 100.0).clamp(0.25, 1.1);

    let mut events = Vec::new();
    let mut beat = 0.0;
    let mut last_key: Option<char> = None;
    let mut step_idx = 0;
    let end_fade_beat = (total_beats - 0.35).max(0.2);

    while beat < end_fade_beat {
        let progress = beat / end_fade_beat.max(0.1);
        let choices: Vec<char> = top_keys
            .iter()
            .copied()
            .filter(|&k| Some(k) != last_key)
            .collect();
        let pool = if choices.is_empty() { &top_keys } else { &choices };
        let key = pool[rng.gen_range(0..pool.len())];
        last_key = Some(key);

        let mut notes = vec![key];
        if top_keys.len() >= 2 && progress > 0.35 && rng.gen::<f64>() < 0.22 {
            let others: Vec<char> = top_keys.iter().copied().filter(|&k| k != key).collect();
            let second_pool = if others.is_empty() { &top_keys } else { &others };
            let second = second_pool[rng.gen_range(0..second_pool.len())];
            notes.push(second);
        }

        let base_step = 0.50;
        let spread = (1.0 - 0.75 * progress) * 0.32;
        let step = (base_step + rng.gen_range(-spread..=spread)).clamp(0.20, 0.95);
        let note_hold = (base_step * hold_mult * rng.gen_range(0.7..=1.05)).min(step * 0.85);

        step_idx += 1;
        events.push(PlaybackEvent {
            beat,
            is_down: true,
            notes: notes.clone(),
            token_index: step_idx,
        });
        events.push(PlaybackEvent {
            beat: beat + note_hold,
            is_down: false,
            notes,
            token_index: step_idx,
        });
        beat += step;
    }

    events.sort_by(|a, b| a.beat.partial_cmp(&b.beat).unwrap_or(std::cmp::Ordering::Equal));
    (events, total_beats)
}
