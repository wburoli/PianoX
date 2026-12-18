//! Online VirtualPiano sheets client (virtualpiano.net / GitHub sheet library + built-in fallback catalog).

use std::collections::HashSet;
use std::time::Duration;

use serde::Deserialize;

use crate::constants::PRESET_SONGS;

const REPO: &str = "sanguine6660/VirtualPianoRobloxPlayer";
const BRANCH: &str = "main";

#[derive(Debug, Clone)]
pub struct OnlineSheetEntry {
    pub title: String,
    pub path: String,
    pub category: String,
    pub difficulty: String,
    pub fallback_sheet: Option<(String, u32, i32)>,
}

#[derive(Debug, Clone)]
pub struct OnlineSheetData {
    pub sheet: String,
    pub bpm: u32,
    pub transpose: i32,
    pub difficulty: String,
}

pub fn classify_title(title: &str) -> &'static str {
    let low = title.to_ascii_lowercase();
    let check = |kws: &[&str]| kws.iter().any(|k| low.contains(k));

    if check(&[
        "easy",
        "simple",
        "beginner",
        "lullaby",
        "happy birthday",
        "twinkle",
        "ode to joy",
        "mary",
    ]) {
        return "Easy";
    }
    if check(&[
        "minecraft",
        "undertale",
        "sans",
        "megalovania",
        "zelda",
        "mario",
        "skyrim",
        "hollow knight",
        "genshin",
        "fnaf",
        "roblox",
        "tetris",
        "pokemon",
        "doom",
        "halo",
        "portal",
        "omori",
        "deltarune",
        "queen",
    ]) {
        return "Gaming";
    }
    if check(&[
        "anime",
        "naruto",
        "aot",
        "attack on titan",
        "demon slayer",
        "ghibli",
        "spirited away",
        "your name",
        "kimi no",
        "evangelion",
        "tokyo ghoul",
        "unravel",
        "one piece",
        "jojo",
        "bleach",
        "jujutsu",
        "death note",
    ]) {
        return "Anime";
    }
    if check(&[
        "beethoven",
        "mozart",
        "chopin",
        "bach",
        "debussy",
        "clair de lune",
        "nocturne",
        "sonata",
        "fur elise",
        "passacaglia",
        "vivaldi",
        "canon",
        "waltz",
        "valse",
        "etude",
        "prelude",
    ]) {
        return "Classical";
    }
    if check(&[
        "interstellar",
        "hans zimmer",
        "pirates",
        "harry potter",
        "star wars",
        "avatar",
        "titanic",
        "inception",
        "up ",
        "married life",
        "theme",
    ]) {
        return "Soundtrack";
    }
    "Pop / Other"
}

pub fn infer_difficulty_from_title(title: &str) -> &'static str {
    let low = title.to_ascii_lowercase();
    if low.contains("easy") || low.contains("simple") || low.contains("beginner") || low.contains("twinkle") {
        "Easy"
    } else if low.contains("rush") || low.contains("impossible") || low.contains("expert") || low.contains("fantaisie") {
        "Hard"
    } else {
        "Medium"
    }
}

pub fn fallback_catalog() -> Vec<OnlineSheetEntry> {
    let mut list = vec![
        OnlineSheetEntry {
            title: "Twinkle Twinkle Little Star (Easy)".to_string(),
            path: "fallback:twinkle".to_string(),
            category: "Easy".to_string(),
            difficulty: "Easy".to_string(),
            fallback_sheet: Some((
                "1 1 5 5 6 6 5 - 4 4 3 3 2 2 1 - 5 5 4 4 3 3 2 - 5 5 4 4 3 3 2 - 1 1 5 5 6 6 5 - 4 4 3 3 2 2 1".to_string(),
                110,
                0,
            )),
        },
        OnlineSheetEntry {
            title: "Ode to Joy (Beethoven Easy)".to_string(),
            path: "fallback:ode-to-joy".to_string(),
            category: "Classical".to_string(),
            difficulty: "Easy".to_string(),
            fallback_sheet: Some((
                "e e r t t r e w q q w e e - w w - e e r t t r e w q q w e w - q q".to_string(),
                120,
                0,
            )),
        },
        OnlineSheetEntry {
            title: "Canon in D (Pachelbel)".to_string(),
            path: "fallback:canon-in-d".to_string(),
            category: "Classical".to_string(),
            difficulty: "Medium".to_string(),
            fallback_sheet: Some((
                "[8f] w t u [5d] 9 w r [6s] 0 e t [3a] 7 0 w [4p] 8 q e [1o] 5 8 0 [4p] 8 q e [5a] 9 w r".to_string(),
                128,
                0,
            )),
        },
        OnlineSheetEntry {
            title: "Megalovania (Undertale)".to_string(),
            path: "fallback:megalovania".to_string(),
            category: "Gaming".to_string(),
            difficulty: "Hard".to_string(),
            fallback_sheet: Some((
                "d d [Pd] a - p o i o p d d [sd] a - p o i o p d d [ad] a - p o i o p".to_string(),
                240,
                0,
            )),
        },
        OnlineSheetEntry {
            title: "Unravel (Tokyo Ghoul)".to_string(),
            path: "fallback:unravel".to_string(),
            category: "Anime".to_string(),
            difficulty: "Hard".to_string(),
            fallback_sheet: Some((
                "o [6p] o i u [4y] u i o p - a s [5d] s a p [3o] p a s [6p]".to_string(),
                168,
                0,
            )),
        },
        OnlineSheetEntry {
            title: "Married Life (Up Theme)".to_string(),
            path: "fallback:married-life".to_string(),
            category: "Soundtrack".to_string(),
            difficulty: "Medium".to_string(),
            fallback_sheet: Some((
                "[4p] s f s [4p] s f s [5a] d g d [5a] d g d [6s] f h f [5a] d g d [4p]".to_string(),
                156,
                0,
            )),
        },
    ];

    for p in PRESET_SONGS {
        list.push(OnlineSheetEntry {
            title: format!("{} (VirtualPiano Classic)", p.title),
            path: format!("fallback:{}", p.id),
            category: classify_title(p.title).to_string(),
            difficulty: if p.bpm > 240 { "Hard" } else { "Medium" }.to_string(),
            fallback_sheet: Some((p.sheet.to_string(), p.bpm, p.transpose)),
        });
    }
    list.sort_by(|a, b| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()));
    list
}

#[derive(Deserialize)]
struct GitTreeResp {
    tree: Vec<GitTreeItem>,
}

#[derive(Deserialize)]
struct GitTreeItem {
    path: String,
}

fn decode_html_entities_basic(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

/// Fetch live online catalog from GitHub VirtualPiano library + virtualpiano.net fallback.
/// Returns `(entries, is_live_source, source_note)`.
pub fn fetch_online_catalog() -> (Vec<OnlineSheetEntry>, bool, String) {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(6))
        .timeout_read(Duration::from_secs(10))
        .build();

    let url = format!("https://api.github.com/repos/{REPO}/git/trees/{BRANCH}?recursive=1");
    if let Ok(resp) = agent.get(&url).set("User-Agent", "PianoX-App").call() {
        if let Ok(data) = resp.into_json::<GitTreeResp>() {
            let mut items = Vec::new();
            let mut seen = HashSet::new();
            for entry in data.tree {
                if !entry.path.starts_with("SHEETS/") || !entry.path.to_ascii_lowercase().ends_with(".txt") {
                    continue;
                }
                let raw_name = &entry.path["SHEETS/".len()..entry.path.len() - 4];
                let clean_title = decode_html_entities_basic(raw_name).trim().to_string();
                if clean_title.is_empty() || !seen.insert(clean_title.to_ascii_lowercase()) {
                    continue;
                }
                items.push(OnlineSheetEntry {
                    category: classify_title(&clean_title).to_string(),
                    difficulty: infer_difficulty_from_title(&clean_title).to_string(),
                    title: clean_title,
                    path: entry.path,
                    fallback_sheet: None,
                });
            }
            if !items.is_empty() {
                items.sort_by(|a, b| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()));
                let count = items.len();
                return (items, true, format!("Live VirtualPiano catalog ({count} sheets)"));
            }
        }
    }

    // Also probe virtualpiano.net sitemap/music-sheet titles as secondary online check
    if let Ok(resp) = agent
        .get("https://virtualpiano.net/music-sheet/")
        .set("User-Agent", "PianoX-App/1.3.8")
        .call()
    {
        if let Ok(html_body) = resp.into_string() {
            let mut vp_items = extract_vp_net_titles(&html_body);
            if !vp_items.is_empty() {
                vp_items.extend(fallback_catalog());
                vp_items.sort_by(|a, b| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()));
                let count = vp_items.len();
                return (vp_items, true, format!("virtualpiano.net + fallback ({count} sheets)"));
            }
        }
    }

    let fb = fallback_catalog();
    let count = fb.len();
    (fb, false, format!("Offline fallback catalog ({count} built-in sheets)"))
}

fn extract_vp_net_titles(html: &str) -> Vec<OnlineSheetEntry> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let needle = "https://virtualpiano.net/music-sheet/";
    let mut idx = 0;
    while let Some(pos) = html[idx..].find(needle) {
        let abs = idx + pos + needle.len();
        if let Some(end_q) = html[abs..].find('"') {
            let slug = html[abs..abs + end_q].trim_end_matches('/');
            if !slug.is_empty() && !slug.contains('/') && !slug.contains('?') && !slug.contains('#') {
                let title = slug
                    .split('-')
                    .filter(|w| !w.is_empty())
                    .map(|w| {
                        let mut c = w.chars();
                        match c.next() {
                            None => String::new(),
                            Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                if !title.is_empty() && seen.insert(title.to_ascii_lowercase()) {
                    out.push(OnlineSheetEntry {
                        category: classify_title(&title).to_string(),
                        difficulty: infer_difficulty_from_title(&title).to_string(),
                        title,
                        path: format!("vpnet:{slug}"),
                        fallback_sheet: None,
                    });
                }
            }
            idx = abs + end_q;
        } else {
            break;
        }
        if out.len() >= 120 {
            break;
        }
    }
    out
}

fn percent_encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 16);
    for b in path.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(*b as char);
            }
            _ => {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

pub fn fetch_online_sheet(entry: &OnlineSheetEntry) -> Result<OnlineSheetData, String> {
    if let Some((sheet, bpm, tr)) = &entry.fallback_sheet {
        return Ok(OnlineSheetData {
            sheet: sheet.clone(),
            bpm: *bpm,
            transpose: *tr,
            difficulty: entry.difficulty.clone(),
        });
    }

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(6))
        .timeout_read(Duration::from_secs(10))
        .build();

    if let Some(slug) = entry.path.strip_prefix("vpnet:") {
        let url = format!("https://virtualpiano.net/music-sheet/{slug}/");
        let resp = agent
            .get(&url)
            .set("User-Agent", "PianoX-App/1.3.8")
            .call()
            .map_err(|e| format!("Request failed: {e}"))?;
        let html = resp.into_string().map_err(|e| format!("Read failed: {e}"))?;
        if let Some(sheet) = extract_vp_net_sheet_body(&html) {
            return Ok(OnlineSheetData {
                sheet,
                bpm: 120,
                transpose: 0,
                difficulty: entry.difficulty.clone(),
            });
        }
        return Err("Sheet notes not directly embedded on virtualpiano.net page".to_string());
    }

    let encoded = percent_encode_path(&entry.path);
    let url = format!("https://raw.githubusercontent.com/{REPO}/{BRANCH}/{encoded}");
    let resp = agent
        .get(&url)
        .set("User-Agent", "PianoX-App")
        .call()
        .map_err(|e| format!("HTTP error: {e}"))?;
    let raw = resp
        .into_string()
        .map_err(|e| format!("Read error: {e}"))?;
    Ok(parse_online_sheet_raw(&raw))
}

fn extract_vp_net_sheet_body(html: &str) -> Option<String> {
    for marker in ["class=\"sheet-content", "class=\"music-sheet-text", "id=\"sheet-notes"] {
        if let Some(pos) = html.find(marker) {
            if let Some(gt) = html[pos..].find('>') {
                let start = pos + gt + 1;
                if let Some(end) = html[start..].find('<') {
                    let text = decode_html_entities_basic(&html[start..start + end]).trim().to_string();
                    if !text.is_empty() {
                        return Some(text);
                    }
                }
            }
        }
    }
    None
}

pub fn parse_online_sheet_raw(raw: &str) -> OnlineSheetData {
    let raw = raw.trim_start_matches('\u{feff}');
    let mut bpm: u32 = 120;
    let mut transpose: i32 = 0;
    let mut difficulty = String::new();
    let mut body_lines = Vec::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with(';') {
            if let Some(val) = extract_header_i32(&lower, "tempo:")
                .or_else(|| extract_header_i32(&lower, "bpm:"))
            {
                bpm = (val as u32).clamp(30, 500);
            } else if let Some(val) = extract_header_i32(&lower, "transpose:") {
                transpose = val.clamp(-12, 12);
            } else if let Some(pos) = lower.find("difficulty:") {
                let val = trimmed[pos + "difficulty:".len()..].trim();
                if !val.is_empty() {
                    difficulty = title_case_word(val);
                }
            }
            continue;
        }
        body_lines.push(line);
    }

    let body = body_lines.join("\n").trim().to_string();
    if difficulty.is_empty() {
        let chord_count = count_multi_char_chords(&body);
        difficulty = if chord_count < 8 {
            "Easy".to_string()
        } else if chord_count < 35 {
            "Medium".to_string()
        } else {
            "Hard".to_string()
        };
    }

    OnlineSheetData {
        sheet: body,
        bpm,
        transpose,
        difficulty,
    }
}

fn extract_header_i32(lower: &str, key: &str) -> Option<i32> {
    let pos = lower.find(key)?;
    let after = lower[pos + key.len()..].trim_start();
    let num_str: String = after
        .chars()
        .enumerate()
        .take_while(|&(i, c)| c.is_ascii_digit() || (i == 0 && (c == '+' || c == '-')))
        .map(|(_, c)| c)
        .collect();
    num_str.parse::<i32>().ok()
}

fn title_case_word(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        None => String::new(),
        Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_ascii_lowercase(),
    }
}

fn count_multi_char_chords(body: &str) -> usize {
    let mut count = 0;
    let mut in_bracket = false;
    let mut len = 0;
    for ch in body.chars() {
        if ch == '[' {
            in_bracket = true;
            len = 0;
        } else if ch == ']' {
            if in_bracket && len >= 2 {
                count += 1;
            }
            in_bracket = false;
        } else if in_bracket {
            len += 1;
        }
    }
    count
}
