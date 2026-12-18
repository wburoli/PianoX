//! Constants and preset sheets for PianoX.

pub const APP_VERSION: &str = "1.3.9";
pub const KEY_SCALE_61: &str = "1!2@34$5%6^78*9(0qQwWeErtTyYuiIoOpPasSdDfgGhHjJklLzZxcCvVbBnm";

pub const FUNCTION_KEYS: &[&str] = &[
    "CTRL+0",
    "CTRL+9",
    "CTRL+8",
    "CTRL+7",
    "MOUSE4",
    "MOUSE5",
    "MOUSE3",
    "CTRL+MOUSE4",
    "CTRL+MOUSE5",
    "ALT+0",
    "ALT+9",
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "F12",
];

pub const ACCENT_COLORS: &[&str] = &[
    "#FFFFFF", "#E4E4E7", "#38BDF8", "#34D399", "#F43F5E", "#F59E0B",
];

pub const BG_COLORS: &[&str] = &["#050506", "#000000", "#090B10", "#111114"];

pub const HUD_POSITIONS: &[&str] = &["Left-Middle", "Top-Left", "Top-Right", "Bottom-Left"];

pub struct PresetSongDef {
    pub id: &'static str,
    pub title: &'static str,
    pub artist: &'static str,
    pub bpm: u32,
    pub transpose: i32,
    pub sheet: &'static str,
}

pub const PRESET_SONGS: &[PresetSongDef] = &[
    PresetSongDef {
        id: "preset-fur-elise",
        title: "Für Elise",
        artist: "Beethoven · Classical",
        bpm: 195,
        transpose: 0,
        sheet: "f D f D f a d s [6p] - 0 e t u [8a] - w t [9p] - q e [6p] - 0 e t u [8a] - w t [9p] - f D f D f a d s [6p]",
    },
    PresetSongDef {
        id: "preset-river-flows",
        title: "River Flows in You",
        artist: "Yiruma · Modern",
        bpm: 172,
        transpose: 0,
        sheet: "[6a] p a p a s a [5o] - [4p] a s d f d s a [8o] - [6a] p a p a s a [5o] - [4p] a s d f g h j [8f]",
    },
    PresetSongDef {
        id: "preset-interstellar",
        title: "Cornfield Chase",
        artist: "Hans Zimmer · Soundtrack",
        bpm: 216,
        transpose: 0,
        sheet: "[6a] u p a u p [5a] u o a u o [4a] i p a i p [3a] u o a u o | [6f] a p [6f] a p [5d] a o [5d] a o [4s] p i [4s] p i [3a] o u",
    },
    PresetSongDef {
        id: "preset-sweden",
        title: "Sweden (Minecraft)",
        artist: "C418 · Ambient",
        bpm: 112,
        transpose: 0,
        sheet: "[6u] - 0 - [8e] - w - [4t] - 8 - [5r] - 9 - | [6a] - [0s] - [8d] - [wf] - [4d] - [8s] - [5a] - [9p]",
    },
    PresetSongDef {
        id: "preset-rush-e",
        title: "Rush E (Intro)",
        artist: "Sheet Music Boss · Fast",
        bpm: 320,
        transpose: 0,
        sheet: "[6p] p p p p p p p [5o] p a s [4d] f g h [3j] k l z | [6x] z l k [5j] h g f [4d] s a p [3o] i u y [6t]",
    },
];
