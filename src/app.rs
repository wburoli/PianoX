//! Main PianoX glossy black-and-white studio UI (eframe / egui).

use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Button, Color32, ComboBox, CornerRadius, FontId, Frame, Layout, RichText,
    ScrollArea, Slider, Stroke, TextEdit, Vec2, ViewportCommand,
};

use crate::config::{
    delete_sheet_file, get_sheets_dir, load_all_songs, save_config, save_sheet_file, PianoConfig,
    SongItem,
};
use crate::constants::{
    ACCENT_COLORS, APP_VERSION, BG_COLORS, FUNCTION_KEYS, HUD_POSITIONS,
};
use crate::hotkeys::{GlobalHotkeyWatcher, HotkeyAction};
use crate::hud::{fmt_sec, parse_hex_color, HudSnapshot, PianoHudOverlay};
use crate::key_sender::{list_open_windows, WindowEntry};
use crate::online_sheets::{
    fallback_catalog, fetch_online_catalog, fetch_online_sheet, OnlineSheetData, OnlineSheetEntry,
};
use crate::parser::is_allowed_note_char;
use crate::player::{PianoPlayer, PlayerStatus};
use crate::win32_stealth::{
    apply_stealth_to_process_windows, is_admin, open_folder_in_explorer, open_url_in_browser,
    relaunch_as_admin,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActivePage {
    Studio,
    Online,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LibFilter {
    All,
    Presets,
    Sheets,
    Favs,
}

enum BgEvent {
    Hotkey(HotkeyAction),
    OnlineCatalog {
        items: Vec<OnlineSheetEntry>,
        note: String,
    },
    OnlineLoaded {
        entry: OnlineSheetEntry,
        data: OnlineSheetData,
        save_to_disk: bool,
        auto_play: bool,
    },
    OnlineError(String),
}

pub struct PianoXApp {
    cfg: PianoConfig,
    draft_cfg: PianoConfig,
    songs: Vec<SongItem>,
    selected_song_id: Option<String>,

    active_page: ActivePage,
    lib_filter: LibFilter,
    search_query: String,

    // Editor state
    editor_title: String,
    editor_sheet: String,
    bpm: u32,
    humanize_percent: i32,
    hold_percent: i32,
    transpose_val: i32,
    loop_enabled: bool,
    status_message: String,

    // Live Record state
    is_recording: bool,
    last_record_time: Instant,

    // Target window state
    open_windows: Vec<WindowEntry>,
    selected_window_hwnd: Option<isize>,
    selected_window_label: String,

    // Online browser state
    online_catalog: Vec<OnlineSheetEntry>,
    online_fetched_live: bool,
    online_loading: bool,
    online_search: String,
    online_category: String,
    online_difficulty: String,
    online_status: String,

    // Engine + HUD + Hotkeys
    player: PianoPlayer,
    _hotkeys: GlobalHotkeyWatcher,
    hud: PianoHudOverlay,
    rx: Receiver<BgEvent>,
    tx: Sender<BgEvent>,

    // Win32 stealth tracking
    last_stealth_applied: Option<bool>,
    last_topmost_applied: Option<bool>,
    startup_frames: u8,
    is_admin_proc: bool,
}

impl PianoXApp {
    pub fn new(cc: &eframe::CreationContext<'_>, cfg: PianoConfig) -> Self {
        Self::configure_style(&cc.egui_ctx, &cfg);

        let songs = load_all_songs(&cfg);
        let first_song = songs.first().cloned();
        let (editor_title, editor_sheet, bpm, selected_song_id) = if let Some(s) = &first_song {
            (
                s.title.clone(),
                s.sheet.clone(),
                s.bpm,
                Some(s.id.clone()),
            )
        } else {
            (
                "Untitled".to_string(),
                String::new(),
                cfg.bpm.clamp(30, 500),
                None,
            )
        };

        let (tx, rx) = mpsc::channel();
        let tx_hk = tx.clone();
        let egui_ctx = cc.egui_ctx.clone();
        let hotkeys = GlobalHotkeyWatcher::new(
            &cfg.play_pause_key,
            &cfg.stop_key,
            Arc::new(move |act| {
                let _ = tx_hk.send(BgEvent::Hotkey(act));
                egui_ctx.request_repaint();
            }),
        );

        let hud = PianoHudOverlay::new(HudSnapshot {
            visible: cfg.show_hud,
            hide_from_capture: cfg.hide_from_capture,
            position_preset: cfg.hud_position.clone(),
            accent_hex: cfg.accent_color.clone(),
            play_key: cfg.play_pause_key.clone(),
            stop_key: cfg.stop_key.clone(),
            song_title: editor_title.clone(),
            ..Default::default()
        });

        let mut app = Self {
            draft_cfg: cfg.clone(),
            bpm,
            humanize_percent: cfg.humanize_percent,
            hold_percent: cfg.hold_percent,
            transpose_val: cfg.transpose,
            loop_enabled: cfg.loop_enabled,
            status_message: format!(
                "Ready · Mode: {} · Press {} in game",
                cfg.key_send_mode, cfg.play_pause_key
            ),
            cfg,
            songs,
            selected_song_id,
            active_page: ActivePage::Studio,
            lib_filter: LibFilter::All,
            search_query: String::new(),
            editor_title,
            editor_sheet,
            is_recording: false,
            last_record_time: Instant::now(),
            open_windows: Vec::new(),
            selected_window_hwnd: None,
            selected_window_label: "Select Window...".to_string(),
            online_catalog: fallback_catalog(),
            online_fetched_live: false,
            online_loading: false,
            online_search: String::new(),
            online_category: "All".to_string(),
            online_difficulty: "All".to_string(),
            online_status: "Showing built-in sheets · Click Refresh for live catalog".to_string(),
            player: PianoPlayer::new(),
            _hotkeys: hotkeys,
            hud,
            rx,
            tx,
            last_stealth_applied: None,
            last_topmost_applied: None,
            startup_frames: 0,
            is_admin_proc: is_admin(),
        };
        app.refresh_target_windows();
        app.apply_target_mode();
        app
    }

    fn configure_style(ctx: &egui::Context, cfg: &PianoConfig) {
        let mut style = (*ctx.style()).clone();
        let bg = parse_hex_color(&cfg.bg_color, Color32::from_rgb(5, 5, 6));
        let card = parse_hex_color(&cfg.card_color, Color32::from_rgb(11, 11, 14));
        style.visuals = egui::Visuals::dark();
        style.visuals.window_fill = bg;
        style.visuals.panel_fill = bg;
        style.visuals.extreme_bg_color = Color32::from_rgb(6, 6, 8);
        style.visuals.faint_bg_color = card;
        style.visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(18, 18, 22);
        style.visuals.widgets.noninteractive.bg_stroke =
            Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42));
        style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(24, 24, 27);
        style.visuals.widgets.inactive.bg_stroke =
            Stroke::new(1.0_f32, Color32::from_rgb(46, 46, 54));
        style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(39, 39, 42);
        style.visuals.widgets.hovered.bg_stroke =
            Stroke::new(1.0_f32, Color32::from_rgb(82, 82, 91));
        style.visuals.widgets.active.bg_fill = Color32::from_rgb(63, 63, 70);
        style.visuals.selection.bg_fill =
            parse_hex_color(&cfg.accent_color, Color32::WHITE).linear_multiply(0.3);
        style.spacing.item_spacing = egui::vec2(6.0, 6.0);
        style.spacing.button_padding = egui::vec2(8.0, 4.0);
        ctx.set_style(style);
    }

    fn accent(&self) -> Color32 {
        parse_hex_color(&self.cfg.accent_color, Color32::WHITE)
    }

    fn bg_color(&self) -> Color32 {
        parse_hex_color(&self.cfg.bg_color, Color32::from_rgb(5, 5, 6))
    }

    fn card_color(&self) -> Color32 {
        parse_hex_color(&self.cfg.card_color, Color32::from_rgb(11, 11, 14))
    }

    fn sync_sheets(&mut self) {
        self.songs = load_all_songs(&self.cfg);
    }

    fn load_song_into_editor(&mut self, song: &SongItem) {
        self.selected_song_id = Some(song.id.clone());
        self.editor_title = song.title.clone();
        self.editor_sheet = song.sheet.clone();
        self.bpm = song.bpm.clamp(30, 500);
        self.transpose_val = song.transpose.clamp(-12, 12);
        self.cfg.bpm = self.bpm;
        self.player
            .update_live(self.bpm, self.loop_enabled, &self.cfg);
        self.active_page = ActivePage::Studio;
    }

    fn toggle_favorite(&mut self, song_id: &str) {
        if let Some(pos) = self.cfg.favorites.iter().position(|f| f == song_id) {
            self.cfg.favorites.remove(pos);
        } else {
            self.cfg.favorites.push(song_id.to_string());
        }
        let _ = save_config(&self.cfg);
        self.sync_sheets();
    }

    fn toggle_play_pause(&mut self) {
        if self.player.is_playing() {
            self.player.toggle_pause();
            return;
        }
        let sheet = self.editor_sheet.trim().to_string();
        if sheet.is_empty() {
            self.status_message = "Paste or select a sheet first!".to_string();
            return;
        }
        self.player.start(
            &sheet,
            self.bpm,
            self.humanize_percent,
            self.hold_percent,
            self.transpose_val,
            self.loop_enabled,
            &self.cfg,
        );
    }

    fn refresh_target_windows(&mut self) {
        self.open_windows = list_open_windows();
        let saved = self.cfg.target_window_title.trim().to_ascii_lowercase();
        let mut matched: Option<&WindowEntry> = None;

        if !saved.is_empty() {
            matched = self.open_windows.iter().find(|w| {
                let t = w.title.to_ascii_lowercase();
                t == saved || t.contains(&saved)
            });
        }
        if matched.is_none() {
            if let Some(prev_hwnd) = self.selected_window_hwnd {
                matched = self.open_windows.iter().find(|w| w.hwnd == prev_hwnd);
            }
        }
        if matched.is_none() {
            matched = self.open_windows.first();
        }

        if let Some(win) = matched {
            self.selected_window_hwnd = Some(win.hwnd);
            self.selected_window_label = format_window_label(win);
        } else {
            self.selected_window_hwnd = None;
            self.selected_window_label = "No open windows found".to_string();
        }
        self.apply_target_mode();
    }

    fn apply_target_mode(&mut self) {
        if self.cfg.target_mode == "Application Choose" {
            self.player
                .set_target("Application Choose", self.selected_window_hwnd);
        } else {
            self.player.set_target("All Applications", None);
        }
    }

    fn start_online_catalog_fetch(&mut self, ctx: &egui::Context) {
        if self.online_loading {
            return;
        }
        self.online_loading = true;
        self.online_status = "Fetching online sheets catalog...".to_string();
        let tx = self.tx.clone();
        let egui_ctx = ctx.clone();
        thread::spawn(move || {
            let (items, _live, note) = fetch_online_catalog();
            let _ = tx.send(BgEvent::OnlineCatalog { items, note });
            egui_ctx.request_repaint();
        });
    }

    fn download_online_sheet(
        &mut self,
        ctx: &egui::Context,
        entry: OnlineSheetEntry,
        save_to_disk: bool,
        auto_play: bool,
    ) {
        self.online_status = format!("Downloading {}...", entry.title);
        let tx = self.tx.clone();
        let egui_ctx = ctx.clone();
        thread::spawn(move || {
            match fetch_online_sheet(&entry) {
                Ok(data) => {
                    let _ = tx.send(BgEvent::OnlineLoaded {
                        entry,
                        data,
                        save_to_disk,
                        auto_play,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgEvent::OnlineError(e));
                }
            }
            egui_ctx.request_repaint();
        });
    }

    fn process_bg_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                BgEvent::Hotkey(HotkeyAction::PlayPause) => {
                    self.toggle_play_pause();
                }
                BgEvent::Hotkey(HotkeyAction::Stop) => {
                    self.player.stop();
                }
                BgEvent::OnlineCatalog { items, note } => {
                    self.online_loading = false;
                    self.online_fetched_live = true;
                    self.online_catalog = items;
                    self.online_status = note;
                }
                BgEvent::OnlineError(err) => {
                    self.online_loading = false;
                    self.online_status = format!("Online error: {err}");
                }
                BgEvent::OnlineLoaded {
                    entry,
                    data,
                    save_to_disk,
                    auto_play,
                } => {
                    if save_to_disk {
                        let _ = save_sheet_file(
                            &self.cfg,
                            &entry.title,
                            &data.sheet,
                            Some(data.bpm),
                        );
                        self.sync_sheets();
                    }
                    self.selected_song_id = None;
                    self.editor_title = entry.title.clone();
                    self.editor_sheet = data.sheet;
                    self.bpm = data.bpm.clamp(30, 500);
                    self.transpose_val = data.transpose.clamp(-12, 12);
                    self.cfg.bpm = self.bpm;
                    self.player
                        .update_live(self.bpm, self.loop_enabled, &self.cfg);
                    self.status_message = format!(
                        "Loaded {} ({} · {} BPM)",
                        entry.title, data.difficulty, data.bpm
                    );
                    self.online_status = self.status_message.clone();
                    self.active_page = ActivePage::Studio;
                    if auto_play {
                        self.toggle_play_pause();
                    }
                }
            }
        }
    }

    fn save_settings(&mut self, ctx: &egui::Context) {
        self.cfg = self.draft_cfg.clone();
        self.cfg.bpm = self.cfg.bpm.clamp(30, 500);
        self.cfg.humanize_percent = self.cfg.humanize_percent.clamp(0, 100);
        self.cfg.hold_percent = self.cfg.hold_percent.clamp(20, 140);
        self.cfg.shift_pre_delay_ms = self.cfg.shift_pre_delay_ms.clamp(0, 20);
        self.cfg.chord_spread_ms = self.cfg.chord_spread_ms.clamp(0, 25);
        self.cfg.countdown_seconds = self.cfg.countdown_seconds.clamp(0, 10);

        let _ = save_config(&self.cfg);
        Self::configure_style(ctx, &self.cfg);

        self.bpm = self.cfg.bpm;
        self.humanize_percent = self.cfg.humanize_percent;
        self.hold_percent = self.cfg.hold_percent;
        self.loop_enabled = self.cfg.loop_enabled;
        self.player
            .update_live(self.bpm, self.loop_enabled, &self.cfg);

        self._hotkeys
            .set_keys(&self.cfg.play_pause_key, &self.cfg.stop_key);
        self.hud.request_reposition();
        self.last_stealth_applied = None;
        self.last_topmost_applied = None;
        self.sync_sheets();

        self.status_message = format!(
            "Settings saved · Mode: {} · {}",
            self.cfg.key_send_mode,
            if self.cfg.hide_from_capture {
                "Stealth"
            } else {
                "Visible"
            }
        );
    }

    fn reset_settings_defaults(&mut self) {
        let mut def = PianoConfig::default();
        def.favorites = self.draft_cfg.favorites.clone();
        def.target_mode = self.draft_cfg.target_mode.clone();
        def.target_window_title = self.draft_cfg.target_window_title.clone();
        self.draft_cfg = def;
    }

    fn import_txt(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Import VirtualPiano Sheet (.txt)")
            .add_filter("Text Sheets", &["txt"])
            .add_filter("All Files", &["*"])
            .pick_file()
        {
            if let Ok(bytes) = fs::read(&path) {
                let raw = String::from_utf8_lossy(&bytes).to_string();
                let title = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Imported Sheet")
                    .to_string();
                let _ = save_sheet_file(&self.cfg, &title, &raw, None);
                self.sync_sheets();
                if let Some(found) = self
                    .songs
                    .iter()
                    .find(|s| !s.is_preset && s.title.eq_ignore_ascii_case(&title))
                    .cloned()
                {
                    self.load_song_into_editor(&found);
                } else {
                    self.selected_song_id = None;
                    self.editor_title = title.clone();
                    self.editor_sheet = raw;
                    self.active_page = ActivePage::Studio;
                }
                self.status_message = format!("Imported {}", path.display());
            }
        }
    }

    fn save_current_song(&mut self) {
        let title = if self.editor_title.trim().is_empty() {
            "Untitled".to_string()
        } else {
            self.editor_title.trim().to_string()
        };
        let sheet = self.editor_sheet.trim().to_string();
        if sheet.is_empty() {
            self.status_message = "Sheet is empty — nothing saved!".to_string();
            return;
        }
        match save_sheet_file(&self.cfg, &title, &sheet, Some(self.bpm)) {
            Ok(dest) => {
                self.sync_sheets();
                if let Some(fname) = dest.file_name().and_then(|s| s.to_str()) {
                    self.selected_song_id = Some(format!("file:{fname}"));
                }
                self.status_message = format!(
                    "Saved {} ({} BPM)",
                    dest.file_name().and_then(|s| s.to_str()).unwrap_or("sheet"),
                    self.bpm
                );
            }
            Err(e) => {
                self.status_message = format!("Save failed: {e}");
            }
        }
    }

    fn handle_live_recording(&mut self, ctx: &egui::Context, title_has_focus: bool) {
        if !self.is_recording || title_has_focus {
            return;
        }
        let mut captured = Vec::new();
        ctx.input(|i| {
            for ev in &i.events {
                if let egui::Event::Text(txt) = ev {
                    for ch in txt.chars() {
                        if is_allowed_note_char(ch) {
                            captured.push(ch);
                        }
                    }
                }
            }
        });
        for ch in captured {
            let now = Instant::now();
            let gap = now.duration_since(self.last_record_time).as_secs_f64();
            self.last_record_time = now;
            if gap > 0.65 {
                self.editor_sheet.push_str(" - ");
            } else if gap > 0.25 {
                self.editor_sheet.push(' ');
            }
            self.editor_sheet.push(ch);
        }
    }

    fn render_sidebar(&mut self, ctx: &egui::Context, st: &PlayerStatus) {
        let panel_w = (ctx.screen_rect().width() * 0.26).clamp(242.0, 286.0);
        egui::SidePanel::left("pianox_sidebar")
            .exact_width(panel_w)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(Color32::from_rgb(10, 10, 13))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42)))
                    .inner_margin(egui::Margin::symmetric(12, 12)),
            )
            .show(ctx, |ui| {
                // Brand + Badges
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("PianoX")
                            .font(FontId::proportional(19.0))
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.label(
                        RichText::new(format!("v{APP_VERSION}"))
                            .font(FontId::proportional(10.0))
                            .color(Color32::from_rgb(113, 113, 122)),
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let admin_txt = if self.is_admin_proc { "ADMIN" } else { "USER" };
                        let admin_btn = Button::new(
                            RichText::new(admin_txt)
                                .font(FontId::proportional(8.5))
                                .strong()
                                .color(if self.is_admin_proc {
                                    Color32::from_rgb(9, 9, 11)
                                } else {
                                    Color32::from_rgb(161, 161, 170)
                                }),
                        )
                        .fill(if self.is_admin_proc {
                            Color32::WHITE
                        } else {
                            Color32::from_rgb(24, 24, 27)
                        })
                        .corner_radius(CornerRadius::same(5))
                        .min_size(Vec2::ZERO);

                        let resp = ui.add(admin_btn);
                        if !self.is_admin_proc
                            && resp
                                .on_hover_text("Click to relaunch as Administrator (UAC)")
                                .clicked()
                        {
                            if relaunch_as_admin() {
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                        }

                        let stealth_on = self.cfg.hide_from_capture;
                        let stealth_btn = Button::new(
                            RichText::new(if stealth_on { "STEALTH" } else { "VISIBLE" })
                                .font(FontId::proportional(8.5))
                                .strong()
                                .color(if stealth_on {
                                    Color32::from_rgb(9, 9, 11)
                                } else {
                                    Color32::from_rgb(161, 161, 170)
                                }),
                        )
                        .fill(if stealth_on {
                            Color32::from_rgb(52, 211, 153)
                        } else {
                            Color32::from_rgb(24, 24, 27)
                        })
                        .corner_radius(CornerRadius::same(5))
                        .min_size(Vec2::ZERO);
                        if ui
                            .add(stealth_btn)
                            .on_hover_text("Toggle capture exclusion (WDA_EXCLUDEFROMCAPTURE)")
                            .clicked()
                        {
                            self.cfg.hide_from_capture = !self.cfg.hide_from_capture;
                            self.draft_cfg.hide_from_capture = self.cfg.hide_from_capture;
                            self.last_stealth_applied = None;
                            let _ = save_config(&self.cfg);
                        }
                    });
                });

                ui.add_space(6.0);

                // Tab Switcher: Studio | Online | Settings (never interrupts playback)
                Frame::new()
                    .fill(Color32::from_rgb(17, 17, 21))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42)))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(3, 3))
                    .show(ui, |ui| {
                        ui.columns(3, |cols| {
                            let tabs = [
                                (ActivePage::Studio, "Studio"),
                                (ActivePage::Online, "Online"),
                                (ActivePage::Settings, "Settings"),
                            ];
                            for (i, (page, label)) in tabs.into_iter().enumerate() {
                                let active = self.active_page == page;
                                let btn = Button::new(
                                    RichText::new(label)
                                        .font(FontId::proportional(11.0))
                                        .strong()
                                        .color(if active {
                                            Color32::from_rgb(9, 9, 11)
                                        } else {
                                            Color32::from_rgb(161, 161, 170)
                                        }),
                                )
                                .fill(if active {
                                    Color32::WHITE
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .corner_radius(CornerRadius::same(6));
                                if cols[i].add_sized([cols[i].available_width(), 26.0], btn).clicked() {
                                    if self.active_page != ActivePage::Settings && page == ActivePage::Settings {
                                        self.draft_cfg = self.cfg.clone();
                                    }
                                    self.active_page = page;
                                    if page == ActivePage::Online && !self.online_fetched_live {
                                        self.start_online_catalog_fetch(ctx);
                                    }
                                }
                            }
                        });
                    });

                ui.add_space(6.0);

                // Search
                ui.add(
                    TextEdit::singleline(&mut self.search_query)
                        .hint_text("Search sheets or artist...")
                        .desired_width(f32::INFINITY)
                        .margin(egui::Margin::symmetric(8, 6)),
                );

                // + New / Import / Sync
                ui.columns(3, |cols| {
                    if cols[0]
                        .add_sized(
                            [cols[0].available_width(), 25.0],
                            Button::new(RichText::new("+ New").size(10.5).strong()),
                        )
                        .clicked()
                    {
                        self.selected_song_id = None;
                        self.editor_title = "New Sheet".to_string();
                        self.editor_sheet.clear();
                        self.active_page = ActivePage::Studio;
                    }
                    if cols[1]
                        .add_sized(
                            [cols[1].available_width(), 25.0],
                            Button::new(RichText::new("Import").size(10.5).strong()),
                        )
                        .clicked()
                    {
                        self.import_txt();
                    }
                    if cols[2]
                        .add_sized(
                            [cols[2].available_width(), 25.0],
                            Button::new(RichText::new("Sync").size(10.5).strong()),
                        )
                        .clicked()
                    {
                        self.sync_sheets();
                    }
                });

                // Filter Pills: All | Presets | Sheets | Favs
                Frame::new()
                    .fill(Color32::from_rgb(17, 17, 21))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42)))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(egui::Margin::symmetric(2, 2))
                    .show(ui, |ui| {
                        ui.columns(4, |cols| {
                            let filters = [
                                (LibFilter::All, "All"),
                                (LibFilter::Presets, "Presets"),
                                (LibFilter::Sheets, "Sheets"),
                                (LibFilter::Favs, "Favs"),
                            ];
                            for (i, (fk, fl)) in filters.into_iter().enumerate() {
                                let active = self.lib_filter == fk;
                                let btn = Button::new(
                                    RichText::new(fl)
                                        .font(FontId::proportional(10.0))
                                        .strong()
                                        .color(if active {
                                            Color32::from_rgb(9, 9, 11)
                                        } else {
                                            Color32::from_rgb(161, 161, 170)
                                        }),
                                )
                                .fill(if active {
                                    Color32::WHITE
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .corner_radius(CornerRadius::same(5));
                                if cols[i].add_sized([cols[i].available_width(), 22.0], btn).clicked() {
                                    self.lib_filter = fk;
                                }
                            }
                        });
                    });

                // Filter songs
                let q = self.search_query.trim().to_ascii_lowercase();
                let filtered: Vec<SongItem> = self
                    .songs
                    .iter()
                    .filter(|s| match self.lib_filter {
                        LibFilter::All => true,
                        LibFilter::Presets => s.is_preset,
                        LibFilter::Sheets => !s.is_preset,
                        LibFilter::Favs => s.is_favorite,
                    })
                    .filter(|s| {
                        q.is_empty()
                            || s.title.to_ascii_lowercase().contains(&q)
                            || s.artist.to_ascii_lowercase().contains(&q)
                    })
                    .cloned()
                    .collect();

                let total_p = self.songs.iter().filter(|s| s.is_preset).count();
                let total_c = self.songs.len().saturating_sub(total_p);
                let total_f = self.songs.iter().filter(|s| s.is_favorite).count();
                ui.label(
                    RichText::new(format!(
                        "{} shown · {} presets · {} sheets · {} ★",
                        filtered.len(),
                        total_p,
                        total_c,
                        total_f
                    ))
                    .font(FontId::proportional(9.5))
                    .color(Color32::from_rgb(113, 113, 122)),
                );

                // Reserve bottom height cleanly so Now Playing card never clips or overlaps song list
                let scroll_h = (ui.available_height() - 156.0).max(80.0);

                let mut load_clicked: Option<SongItem> = None;
                let mut fav_clicked: Option<String> = None;
                let mut del_clicked: Option<PathBuf> = None;

                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), scroll_h),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        ScrollArea::vertical()
                            .id_salt("sidebar_song_list")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                        let presets: Vec<&SongItem> =
                            filtered.iter().filter(|s| s.is_preset).collect();
                        let sheets: Vec<&SongItem> =
                            filtered.iter().filter(|s| !s.is_preset).collect();

                        for (hdr, group) in [("PRESETS", presets), ("SHEETS FOLDER", sheets)] {
                            if group.is_empty() {
                                continue;
                            }
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!("{hdr} ({})", group.len()))
                                    .font(FontId::proportional(9.5))
                                    .strong()
                                    .color(Color32::from_rgb(113, 113, 122)),
                            );
                            for song in group {
                                let is_sel = self
                                    .selected_song_id
                                    .as_deref()
                                    .map(|id| id == song.id)
                                    .unwrap_or(false);
                                let bg = if is_sel {
                                    Color32::from_rgb(29, 29, 36)
                                } else if song.is_preset {
                                    Color32::from_rgb(18, 18, 22)
                                } else {
                                    Color32::from_rgb(13, 16, 23)
                                };
                                let border = if is_sel {
                                    Color32::WHITE
                                } else if song.is_preset {
                                    Color32::from_rgb(46, 46, 54)
                                } else {
                                    Color32::from_rgb(30, 41, 59)
                                };
                                Frame::new()
                                    .fill(bg)
                                    .stroke(Stroke::new(1.0_f32, border))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(egui::Margin::symmetric(8, 6))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            let badge =
                                                if song.is_preset { "PRESET" } else { "SHEET" };
                                            let sub = format!(
                                                "[{}] {} BPM · {}n",
                                                badge, song.bpm, song.note_count
                                            );
                                            let reserve_right =
                                                if song.is_preset { 26.0 } else { 48.0 };
                                            let btn_w = (ui.available_width() - reserve_right)
                                                .max(90.0);

                                            let label_text =
                                                format!("{}\n{}", song.title, sub);
                                            let song_btn = Button::new(
                                                RichText::new(label_text)
                                                    .font(FontId::proportional(11.0))
                                                    .color(if is_sel {
                                                        Color32::WHITE
                                                    } else {
                                                        Color32::from_rgb(228, 228, 231)
                                                    }),
                                            )
                                            .fill(Color32::TRANSPARENT)
                                            .stroke(Stroke::NONE);
                                            if ui
                                                .add_sized([btn_w, 32.0], song_btn)
                                                .clicked()
                                            {
                                                load_clicked = Some((*song).clone());
                                            }

                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if !song.is_preset {
                                                        if let Some(fp) = &song.file_path {
                                                            let del_btn = Button::new(
                                                                RichText::new("×")
                                                                    .size(13.0)
                                                                    .color(Color32::from_rgb(
                                                                        248, 113, 113,
                                                                    )),
                                                            )
                                                            .fill(Color32::TRANSPARENT)
                                                            .stroke(Stroke::NONE)
                                                            .min_size(Vec2::splat(20.0));
                                                            if ui.add(del_btn).clicked() {
                                                                del_clicked = Some(fp.clone());
                                                            }
                                                        }
                                                    }
                                                    let star = if song.is_favorite {
                                                        "★"
                                                    } else {
                                                        "☆"
                                                    };
                                                    let star_btn = Button::new(
                                                        RichText::new(star).size(12.0).color(
                                                            if song.is_favorite {
                                                                Color32::from_rgb(251, 191, 36)
                                                            } else {
                                                                Color32::from_rgb(113, 113, 122)
                                                            },
                                                        ),
                                                    )
                                                    .fill(Color32::TRANSPARENT)
                                                    .stroke(Stroke::NONE)
                                                    .min_size(Vec2::splat(20.0));
                                                    if ui.add(star_btn).clicked() {
                                                        fav_clicked = Some(song.id.clone());
                                                    }
                                                },
                                            );
                                        });
                                    });
                            }
                        }
                        if filtered.is_empty() {
                            ui.add_space(16.0);
                            ui.label(
                                RichText::new("No sheets match filter")
                                    .size(11.0)
                                    .color(Color32::from_rgb(113, 113, 122)),
                            );
                        }
                            });
                    },
                );

                if let Some(song) = load_clicked {
                    self.load_song_into_editor(&song);
                }
                if let Some(sid) = fav_clicked {
                    self.toggle_favorite(&sid);
                }
                if let Some(path) = del_clicked {
                    if delete_sheet_file(&path) {
                        self.sync_sheets();
                    }
                }

                // Bottom Now Playing Mini-Card (always live across all tabs)
                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    if ui
                        .add_sized(
                            [ui.available_width(), 26.0],
                            Button::new(RichText::new("Open Sheets Folder").size(10.5)),
                        )
                        .clicked()
                    {
                        let dir = get_sheets_dir(&self.cfg);
                        open_folder_in_explorer(&dir);
                    }

                    ui.add_space(4.0);

                    Frame::new()
                        .fill(Color32::from_rgb(17, 17, 21))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42)))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            let np_title = if self.editor_title.trim().is_empty() {
                                "Ready"
                            } else {
                                self.editor_title.trim()
                            };
                            ui.label(
                                RichText::new(np_title)
                                    .font(FontId::proportional(11.5))
                                    .strong()
                                    .color(Color32::WHITE),
                            );
                            let np_status = if st.is_playing && st.total_sec > 0.0 {
                                format!(
                                    "{} · {} / {} left",
                                    st.status_text,
                                    fmt_sec(st.elapsed_sec),
                                    fmt_sec(st.remaining_sec)
                                )
                            } else if st.is_playing {
                                st.status_text.clone()
                            } else {
                                format!("{} · Tab-safe", st.status_text)
                            };
                            ui.label(
                                RichText::new(np_status)
                                    .font(FontId::proportional(9.5))
                                    .color(Color32::from_rgb(161, 161, 170)),
                            );

                            let frac = if st.is_playing {
                                (st.progress_pct / 100.0).clamp(0.0, 1.0)
                            } else if st.status_text == "COMPLETED" {
                                1.0
                            } else {
                                0.0
                            };
                            let (bar_rect, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 4.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(
                                bar_rect,
                                CornerRadius::same(2),
                                Color32::from_rgb(39, 39, 42),
                            );
                            if frac > 0.0 {
                                let mut fill = bar_rect;
                                fill.set_width(bar_rect.width() * frac);
                                ui.painter().rect_filled(
                                    fill,
                                    CornerRadius::same(2),
                                    self.accent(),
                                );
                            }

                            ui.add_space(4.0);
                            ui.columns(2, |cols| {
                                let play_txt = if st.is_playing {
                                    if st.is_paused {
                                        "Resume"
                                    } else {
                                        "Pause"
                                    }
                                } else {
                                    "Play"
                                };
                                let play_btn = Button::new(
                                    RichText::new(play_txt)
                                        .font(FontId::proportional(10.5))
                                        .strong()
                                        .color(Color32::from_rgb(9, 9, 11)),
                                )
                                .fill(Color32::WHITE)
                                .corner_radius(CornerRadius::same(6));
                                if cols[0]
                                    .add_sized([cols[0].available_width(), 24.0], play_btn)
                                    .clicked()
                                {
                                    self.toggle_play_pause();
                                }

                                let stop_btn = Button::new(
                                    RichText::new("Stop")
                                        .font(FontId::proportional(10.5))
                                        .strong(),
                                )
                                .fill(Color32::from_rgb(24, 24, 27))
                                .corner_radius(CornerRadius::same(6));
                                if cols[1]
                                    .add_sized([cols[1].available_width(), 24.0], stop_btn)
                                    .clicked()
                                {
                                    self.player.stop();
                                }
                            });
                        });
                });
            });
    }

    fn render_studio_page(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, st: &PlayerStatus) {
        let card = self.card_color();
        let accent = self.accent();
        let mut title_focused = false;

        // Top Control Card
        Frame::new()
            .fill(card)
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                // Top Bar: Title + Save | Record + Play + Stop
                ui.horizontal(|ui| {
                    let title_resp = ui.add_sized(
                        [210.0, 30.0],
                        TextEdit::singleline(&mut self.editor_title)
                            .hint_text("Song Title")
                            .font(FontId::proportional(13.0)),
                    );
                    title_focused = title_resp.has_focus();

                    if ui
                        .add_sized(
                            [112.0, 30.0],
                            Button::new(RichText::new("Save to sheets/").size(11.0).strong()),
                        )
                        .clicked()
                    {
                        self.save_current_song();
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let stop_lbl = format!("Stop ({})", self.cfg.stop_key);
                        if ui
                            .add_sized([96.0, 30.0], Button::new(RichText::new(stop_lbl).size(11.0).strong()))
                            .clicked()
                        {
                            self.player.stop();
                        }

                        let play_lbl = if st.is_playing {
                            if st.is_paused {
                                "Resume".to_string()
                            } else {
                                "Pause".to_string()
                            }
                        } else {
                            format!("Play ({})", self.cfg.play_pause_key)
                        };
                        let play_btn = Button::new(
                            RichText::new(play_lbl)
                                .size(11.0)
                                .strong()
                                .color(Color32::from_rgb(9, 9, 11)),
                        )
                        .fill(Color32::WHITE)
                        .corner_radius(CornerRadius::same(6));
                        if ui.add_sized([122.0, 30.0], play_btn).clicked() {
                            self.toggle_play_pause();
                        }

                        let rec_btn = Button::new(
                            RichText::new(if self.is_recording { "Stop Rec" } else { "Record" })
                                .size(11.0)
                                .strong(),
                        )
                        .fill(if self.is_recording {
                            Color32::from_rgb(153, 27, 27)
                        } else {
                            Color32::from_rgb(24, 24, 27)
                        });
                        if ui.add_sized([78.0, 30.0], rec_btn).clicked() {
                            self.is_recording = !self.is_recording;
                            self.last_record_time = Instant::now();
                        }
                    });
                });

                ui.add_space(6.0);

                // 4-Column Controls Grid: Tempo | Humanize | Hold | Transpose + Loop
                ui.columns(4, |cols| {
                    let sub_frame = Frame::new()
                        .fill(Color32::from_rgb(17, 17, 20))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(10, 8));

                    // Col 0: Tempo
                    sub_frame.show(&mut cols[0], |ui| {
                        ui.label(
                            RichText::new(format!("Tempo: {} BPM", self.bpm))
                                .size(11.5)
                                .strong(),
                        );
                        let mut bpm_f = self.bpm as f32;
                        if ui
                            .add(Slider::new(&mut bpm_f, 30.0..=500.0).show_value(false))
                            .changed()
                        {
                            self.bpm = bpm_f.round() as u32;
                            self.cfg.bpm = self.bpm;
                            self.player
                                .update_live(self.bpm, self.loop_enabled, &self.cfg);
                        }
                        ui.horizontal(|ui| {
                            for preset in [80u32, 120, 150, 180] {
                                if ui
                                    .add_sized(
                                        [34.0, 20.0],
                                        Button::new(RichText::new(preset.to_string()).size(10.0)),
                                    )
                                    .clicked()
                                {
                                    self.bpm = preset;
                                    self.cfg.bpm = preset;
                                    self.player
                                        .update_live(self.bpm, self.loop_enabled, &self.cfg);
                                }
                            }
                        });
                    });

                    // Col 1: Humanize
                    sub_frame.show(&mut cols[1], |ui| {
                        ui.label(
                            RichText::new(format!("Humanize: {}%", self.humanize_percent))
                                .size(11.5)
                                .strong(),
                        );
                        if ui
                            .add(
                                Slider::new(&mut self.humanize_percent, 0..=100)
                                    .show_value(false),
                            )
                            .changed()
                        {
                            self.cfg.humanize_percent = self.humanize_percent;
                        }
                        ui.label(
                            RichText::new("Slight natural timing jitter")
                                .size(10.0)
                                .color(Color32::from_rgb(113, 113, 122)),
                        );
                    });

                    // Col 2: Hold
                    sub_frame.show(&mut cols[2], |ui| {
                        ui.label(
                            RichText::new(format!("Hold: {}%", self.hold_percent))
                                .size(11.5)
                                .strong(),
                        );
                        if ui
                            .add(Slider::new(&mut self.hold_percent, 20..=140).show_value(false))
                            .changed()
                        {
                            self.cfg.hold_percent = self.hold_percent;
                        }
                        ui.label(
                            RichText::new("Key press duration")
                                .size(10.0)
                                .color(Color32::from_rgb(113, 113, 122)),
                        );
                    });

                    // Col 3: Transpose + Loop
                    sub_frame.show(&mut cols[3], |ui| {
                        let tr_label = if self.transpose_val != 0 {
                            format!("Transpose: {:+}", self.transpose_val)
                        } else {
                            "Transpose: 0  |  Loop".to_string()
                        };
                        ui.label(RichText::new(tr_label).size(11.5).strong());
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.add_sized([32.0, 24.0], Button::new("-1")).clicked() {
                                self.transpose_val = (self.transpose_val - 1).clamp(-12, 12);
                            }
                            if ui.add_sized([28.0, 24.0], Button::new("0")).clicked() {
                                self.transpose_val = 0;
                            }
                            if ui.add_sized([32.0, 24.0], Button::new("+1")).clicked() {
                                self.transpose_val = (self.transpose_val + 1).clamp(-12, 12);
                            }
                            if ui.checkbox(&mut self.loop_enabled, "Loop").changed() {
                                self.cfg.loop_enabled = self.loop_enabled;
                                self.player
                                    .update_live(self.bpm, self.loop_enabled, &self.cfg);
                            }
                        });
                    });
                });

                ui.add_space(6.0);

                // Target Mode Bar: All Applications vs Application Choose (wrapped cleanly at any width)
                Frame::new()
                    .fill(Color32::from_rgb(17, 17, 20))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42)))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("Target Mode:")
                                    .size(11.0)
                                    .strong()
                                    .color(Color32::from_rgb(228, 228, 231)),
                            );
                            for mode in ["All Applications", "Application Choose"] {
                                let active = self.cfg.target_mode == mode;
                                let btn = Button::new(
                                    RichText::new(mode)
                                        .size(10.5)
                                        .strong()
                                        .color(if active {
                                            Color32::WHITE
                                        } else {
                                            Color32::from_rgb(161, 161, 170)
                                        }),
                                )
                                .fill(if active {
                                    Color32::from_rgb(63, 63, 70)
                                } else {
                                    Color32::from_rgb(20, 20, 24)
                                });
                                if ui.add(btn).clicked() {
                                    self.cfg.target_mode = mode.to_string();
                                    let _ = save_config(&self.cfg);
                                    if mode == "Application Choose" && self.open_windows.is_empty() {
                                        self.refresh_target_windows();
                                    } else {
                                        self.apply_target_mode();
                                    }
                                }
                            }

                            let is_choose = self.cfg.target_mode == "Application Choose";
                            ui.add_enabled_ui(is_choose, |ui| {
                                let mut picked: Option<WindowEntry> = None;
                                ComboBox::from_id_salt("target_window_combo")
                                    .selected_text(&self.selected_window_label)
                                    .width(190.0)
                                    .show_ui(ui, |ui| {
                                        if self.open_windows.is_empty() {
                                            ui.label("No open windows found");
                                        } else {
                                            for win in &self.open_windows {
                                                let lbl = format_window_label(win);
                                                if ui
                                                    .selectable_label(
                                                        self.selected_window_hwnd == Some(win.hwnd),
                                                        &lbl,
                                                    )
                                                    .clicked()
                                                {
                                                    picked = Some(win.clone());
                                                }
                                            }
                                        }
                                    });
                                if let Some(win) = picked {
                                    self.selected_window_hwnd = Some(win.hwnd);
                                    self.selected_window_label = format_window_label(&win);
                                    self.cfg.target_window_title = win.title;
                                    let _ = save_config(&self.cfg);
                                    self.apply_target_mode();
                                }

                                if ui
                                    .add_sized([64.0, 24.0], Button::new(RichText::new("Refresh").size(10.5).strong()))
                                    .clicked()
                                {
                                    self.refresh_target_windows();
                                }
                            });

                            let (badge_txt, badge_col) = if is_choose {
                                if self.selected_window_hwnd.is_some() {
                                    ("BG Bound", Color32::from_rgb(56, 189, 248))
                                } else {
                                    ("Pick Window", Color32::from_rgb(245, 158, 11))
                                }
                            } else {
                                ("Global", Color32::from_rgb(52, 211, 153))
                            };
                            ui.label(RichText::new(badge_txt).size(10.5).strong().color(badge_col));
                        });
                    });

                ui.add_space(6.0);

                // Progress bar + status
                let frac = if st.is_playing {
                    (st.progress_pct / 100.0).clamp(0.0, 1.0)
                } else if st.status_text == "COMPLETED" {
                    1.0
                } else {
                    0.0
                };
                let (bar_rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 6.0),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(
                    bar_rect,
                    CornerRadius::same(3),
                    Color32::from_rgb(24, 24, 27),
                );
                if frac > 0.0 {
                    let mut fill = bar_rect;
                    fill.set_width(bar_rect.width() * frac);
                    ui.painter().rect_filled(fill, CornerRadius::same(3), accent);
                }

                ui.add_space(4.0);
                let live_status = if st.is_playing {
                    let keys_txt = if st.active_keys.is_empty() {
                        String::new()
                    } else {
                        let k: String = st
                            .active_keys
                            .iter()
                            .map(|c| c.to_string())
                            .collect::<Vec<_>>()
                            .join(" ");
                        format!(" · Firing: {k}")
                    };
                    let time_txt = if st.total_sec > 0.0 {
                        format!(
                            " · {} elapsed / {} left",
                            fmt_sec(st.elapsed_sec),
                            fmt_sec(st.remaining_sec)
                        )
                    } else {
                        String::new()
                    };
                    format!("{}{}{}", st.status_text, time_txt, keys_txt)
                } else {
                    self.status_message.clone()
                };
                ui.label(
                    RichText::new(live_status)
                        .size(11.0)
                        .color(Color32::from_rgb(161, 161, 170)),
                );
            });

        ui.add_space(10.0);

        // Sheet Editor Card
        Frame::new()
            .fill(card)
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Macro Sheet Editor")
                            .size(12.5)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new("Supports [chords], - / | rests, ~annotations~")
                                .size(11.0)
                                .color(Color32::from_rgb(113, 113, 122)),
                        );
                    });
                });
                ui.add_space(6.0);

                let avail = ui.available_size();
                ScrollArea::vertical()
                    .id_salt("sheet_editor_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_sized(
                            [avail.x, avail.y.max(180.0)],
                            TextEdit::multiline(&mut self.editor_sheet)
                                .font(FontId::monospace(13.5))
                                .text_color(Color32::from_rgb(244, 244, 245))
                                .margin(egui::Margin::symmetric(10, 8)),
                        );
                    });
            });

        self.handle_live_recording(ctx, title_focused);
    }

    fn render_online_page(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let card = self.card_color();

        Frame::new()
            .fill(card)
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Online Sheets Library")
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_sized([124.0, 28.0], Button::new("virtualpiano.net ↗"))
                            .clicked()
                        {
                            open_url_in_browser("https://virtualpiano.net/music-sheet/");
                        }
                        let ref_btn = Button::new(
                            RichText::new(if self.online_loading {
                                "Loading..."
                            } else {
                                "Refresh"
                            })
                            .strong()
                            .color(Color32::from_rgb(9, 9, 11)),
                        )
                        .fill(Color32::WHITE);
                        if ui.add_sized([82.0, 28.0], ref_btn).clicked() {
                            self.start_online_catalog_fetch(ctx);
                        }
                    });
                });

                ui.add_space(6.0);
                ui.add(
                    TextEdit::singleline(&mut self.online_search)
                        .hint_text("Search online sheets by name (e.g. Skyrim, Easy, Beethoven, Sans)...")
                        .desired_width(f32::INFINITY)
                        .margin(egui::Margin::symmetric(8, 6)),
                );

                // Category filter
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Category:")
                            .size(10.5)
                            .color(Color32::from_rgb(161, 161, 170)),
                    );
                    for cat in [
                        "All",
                        "Easy",
                        "Gaming",
                        "Anime",
                        "Classical",
                        "Soundtrack",
                        "Pop / Other",
                    ] {
                        let active = self.online_category == cat;
                        let btn = Button::new(
                            RichText::new(cat)
                                .size(10.5)
                                .strong()
                                .color(if active {
                                    Color32::from_rgb(9, 9, 11)
                                } else {
                                    Color32::from_rgb(212, 212, 216)
                                }),
                        )
                        .fill(if active {
                            Color32::WHITE
                        } else {
                            Color32::from_rgb(24, 24, 27)
                        });
                        if ui.add(btn).clicked() {
                            self.online_category = cat.to_string();
                        }
                    }
                });

                // Difficulty filter
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Difficulty:")
                            .size(10.5)
                            .color(Color32::from_rgb(161, 161, 170)),
                    );
                    for diff in ["All", "Easy", "Medium", "Hard"] {
                        let active = self.online_difficulty == diff;
                        let btn = Button::new(
                            RichText::new(diff)
                                .size(10.5)
                                .strong()
                                .color(if active {
                                    Color32::from_rgb(9, 9, 11)
                                } else {
                                    Color32::from_rgb(212, 212, 216)
                                }),
                        )
                        .fill(if active {
                            Color32::WHITE
                        } else {
                            Color32::from_rgb(24, 24, 27)
                        });
                        if ui.add(btn).clicked() {
                            self.online_difficulty = diff.to_string();
                        }
                    }
                });

                ui.add_space(2.0);
                ui.label(
                    RichText::new(&self.online_status)
                        .size(10.5)
                        .color(Color32::from_rgb(113, 113, 122)),
                );
            });

        ui.add_space(10.0);

        let q = self.online_search.trim().to_ascii_lowercase();
        let matches: Vec<OnlineSheetEntry> = self
            .online_catalog
            .iter()
            .filter(|it| self.online_category == "All" || it.category == self.online_category)
            .filter(|it| {
                self.online_difficulty == "All" || it.difficulty == self.online_difficulty
            })
            .filter(|it| q.is_empty() || it.title.to_ascii_lowercase().contains(&q))
            .take(80)
            .cloned()
            .collect();

        let mut action_item: Option<(OnlineSheetEntry, bool, bool)> = None;

        Frame::new()
            .fill(card)
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(10, 10))
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("online_catalog_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for item in &matches {
                            Frame::new()
                                .fill(Color32::from_rgb(18, 18, 22))
                                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42)))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(egui::Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&item.title)
                                                .size(11.5)
                                                .strong()
                                                .color(Color32::from_rgb(244, 244, 245)),
                                        );
                                        ui.label(
                                            RichText::new(format!(
                                                "[{} · {}]",
                                                item.category, item.difficulty
                                            ))
                                            .size(10.0)
                                            .color(Color32::from_rgb(161, 161, 170)),
                                        );

                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if ui
                                                    .add_sized([54.0, 24.0], Button::new("Save"))
                                                    .clicked()
                                                {
                                                    action_item = Some((item.clone(), true, false));
                                                }
                                                if ui
                                                    .add_sized([54.0, 24.0], Button::new("Load"))
                                                    .clicked()
                                                {
                                                    action_item = Some((item.clone(), false, false));
                                                }
                                                let play_btn = Button::new(
                                                    RichText::new("Play")
                                                        .size(10.5)
                                                        .strong()
                                                        .color(Color32::from_rgb(9, 9, 11)),
                                                )
                                                .fill(Color32::WHITE);
                                                if ui.add_sized([54.0, 24.0], play_btn).clicked() {
                                                    action_item = Some((item.clone(), false, true));
                                                }
                                            },
                                        );
                                    });
                                });
                        }
                        if matches.is_empty() {
                            ui.label(
                                RichText::new("No matching online sheets.")
                                    .size(11.0)
                                    .color(Color32::from_rgb(113, 113, 122)),
                            );
                        }
                    });
            });

        if let Some((entry, save_to_disk, auto_play)) = action_item {
            self.download_online_sheet(ctx, entry, save_to_disk, auto_play);
        }
    }

    fn render_settings_page(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let card = self.card_color();

        Frame::new()
            .fill(card)
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Settings — Controls, Macro & Appearance")
                            .size(15.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let save_btn = Button::new(
                            RichText::new("Save Settings")
                                .size(11.0)
                                .strong()
                                .color(Color32::from_rgb(9, 9, 11)),
                        )
                        .fill(Color32::WHITE);
                        if ui.add_sized([114.0, 28.0], save_btn).clicked() {
                            self.save_settings(ctx);
                        }
                        if ui
                            .add_sized([106.0, 28.0], Button::new("Reset Defaults"))
                            .clicked()
                        {
                            self.reset_settings_defaults();
                        }
                    });
                });
            });

        ui.add_space(10.0);

        Frame::new()
            .fill(card)
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                let scroll_h = ui.available_height().max(220.0);
                ScrollArea::vertical()
                    .id_salt("settings_scroll")
                    .max_height(scroll_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        let sec_box = Frame::new()
                            .fill(Color32::from_rgb(18, 18, 22))
                            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42)))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(egui::Margin::symmetric(12, 10));

                        // Section 1: Keybinds
                        ui.label(
                            RichText::new("KEYBINDS (KEYBOARD & MOUSE)")
                                .size(10.0)
                                .strong()
                                .color(Color32::from_rgb(113, 113, 122)),
                        );
                        sec_box.show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new("Play / Pause Key or Mouse")
                                            .size(11.0)
                                            .strong(),
                                    );
                                    ComboBox::from_id_salt("set_play_key")
                                        .selected_text(&self.draft_cfg.play_pause_key)
                                        .width(210.0)
                                        .show_ui(ui, |ui| {
                                            for &k in FUNCTION_KEYS {
                                                ui.selectable_value(
                                                    &mut self.draft_cfg.play_pause_key,
                                                    k.to_string(),
                                                    k,
                                                );
                                            }
                                        });
                                });
                                ui.add_space(18.0);
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new("Stop Key or Mouse")
                                            .size(11.0)
                                            .strong(),
                                    );
                                    ComboBox::from_id_salt("set_stop_key")
                                        .selected_text(&self.draft_cfg.stop_key)
                                        .width(210.0)
                                        .show_ui(ui, |ui| {
                                            for &k in FUNCTION_KEYS {
                                                ui.selectable_value(
                                                    &mut self.draft_cfg.stop_key,
                                                    k.to_string(),
                                                    k,
                                                );
                                            }
                                        });
                                });
                            });
                        });

                        ui.add_space(8.0);

                        // Section 2: Macro, Humanization & Timing
                        ui.label(
                            RichText::new("MACRO, HUMANIZATION & TIMING")
                                .size(10.0)
                                .strong()
                                .color(Color32::from_rgb(113, 113, 122)),
                        );
                        sec_box.show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(
                                RichText::new("Win32 Key Injection Mode")
                                    .size(11.0)
                                    .strong(),
                            );
                            ComboBox::from_id_salt("set_send_mode")
                                .selected_text(&self.draft_cfg.key_send_mode)
                                .width(220.0)
                                .show_ui(ui, |ui| {
                                    for m in ["ScanCode", "VirtualKey"] {
                                        ui.selectable_value(
                                            &mut self.draft_cfg.key_send_mode,
                                            m.to_string(),
                                            m,
                                        );
                                    }
                                });

                            ui.add_space(6.0);
                            ui.add(
                                Slider::new(&mut self.draft_cfg.bpm, 30..=500)
                                    .text("Default Tempo (BPM)"),
                            );
                            ui.add(
                                Slider::new(&mut self.draft_cfg.humanize_percent, 0..=100)
                                    .text("Humanization (%)"),
                            );
                            ui.add(
                                Slider::new(&mut self.draft_cfg.hold_percent, 20..=140)
                                    .text("Note Hold Duration (%)"),
                            );
                            ui.add(
                                Slider::new(&mut self.draft_cfg.shift_pre_delay_ms, 0..=20)
                                    .text("Shift Pre-Delay (ms)"),
                            );
                            ui.add(
                                Slider::new(&mut self.draft_cfg.chord_spread_ms, 0..=25)
                                    .text("Chord Spread / Finger Roll (ms)"),
                            );
                            ui.add(
                                Slider::new(&mut self.draft_cfg.countdown_seconds, 0..=10)
                                    .text("Pre-Play Countdown (s)"),
                            );

                            ui.add_space(4.0);
                            ui.checkbox(
                                &mut self.draft_cfg.loop_enabled,
                                "Loop playback by default",
                            );
                            ui.checkbox(
                                &mut self.draft_cfg.warmup_enabled,
                                "Human-like Warmup Intro (1–5s using top 3–5 keys)",
                            );
                        });

                        ui.add_space(8.0);

                        // Section 3: UI & Appearance
                        ui.label(
                            RichText::new("UI & APPEARANCE")
                                .size(10.0)
                                .strong()
                                .color(Color32::from_rgb(113, 113, 122)),
                        );
                        sec_box.show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(RichText::new("Accent Color").size(11.0).strong());
                                    ComboBox::from_id_salt("set_accent_col")
                                        .selected_text(&self.draft_cfg.accent_color)
                                        .width(150.0)
                                        .show_ui(ui, |ui| {
                                            for &c in ACCENT_COLORS {
                                                ui.selectable_value(
                                                    &mut self.draft_cfg.accent_color,
                                                    c.to_string(),
                                                    c,
                                                );
                                            }
                                        });
                                });
                                ui.add_space(12.0);
                                ui.vertical(|ui| {
                                    ui.label(RichText::new("Background Theme").size(11.0).strong());
                                    ComboBox::from_id_salt("set_bg_col")
                                        .selected_text(&self.draft_cfg.bg_color)
                                        .width(150.0)
                                        .show_ui(ui, |ui| {
                                            for &c in BG_COLORS {
                                                ui.selectable_value(
                                                    &mut self.draft_cfg.bg_color,
                                                    c.to_string(),
                                                    c,
                                                );
                                            }
                                        });
                                });
                                ui.add_space(12.0);
                                ui.vertical(|ui| {
                                    ui.label(RichText::new("HUD Position").size(11.0).strong());
                                    ComboBox::from_id_salt("set_hud_pos")
                                        .selected_text(&self.draft_cfg.hud_position)
                                        .width(150.0)
                                        .show_ui(ui, |ui| {
                                            for &p in HUD_POSITIONS {
                                                ui.selectable_value(
                                                    &mut self.draft_cfg.hud_position,
                                                    p.to_string(),
                                                    p,
                                                );
                                            }
                                        });
                                });
                            });

                            ui.add_space(6.0);
                            ui.checkbox(
                                &mut self.draft_cfg.show_hud,
                                "Show Draggable Topmost HUD Overlay",
                            );
                            ui.checkbox(
                                &mut self.draft_cfg.always_on_top,
                                "Keep Main PianoX Window Always on Top",
                            );
                            ui.checkbox(
                                &mut self.draft_cfg.hide_from_capture,
                                "Hide UI from Screenshare / Capture (Discord, OBS, Zoom)",
                            );
                            ui.horizontal(|ui| {
                                ui.checkbox(
                                    &mut self.draft_cfg.auto_elevate,
                                    "Auto-Elevate to Administrator on Startup (UAC)",
                                );
                                if !self.is_admin_proc
                                    && ui.button("Relaunch as Admin").clicked()
                                {
                                    if relaunch_as_admin() {
                                        ctx.send_viewport_cmd(ViewportCommand::Close);
                                    }
                                }
                            });
                        });

                        ui.add_space(8.0);

                        // Section 4: Sheets Folder
                        ui.label(
                            RichText::new("SHEETS FOLDER")
                                .size(10.0)
                                .strong()
                                .color(Color32::from_rgb(113, 113, 122)),
                        );
                        sec_box.show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let w = (ui.available_width() - 88.0).max(160.0);
                                ui.add_sized(
                                    [w, 26.0],
                                    TextEdit::singleline(&mut self.draft_cfg.sheets_folder)
                                        .hint_text(
                                            get_sheets_dir(&PianoConfig::default())
                                                .to_string_lossy()
                                                .to_string(),
                                        ),
                                );
                                if ui.add_sized([78.0, 26.0], Button::new("Browse")).clicked() {
                                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                        self.draft_cfg.sheets_folder =
                                            dir.to_string_lossy().to_string();
                                    }
                                }
                            });
                        });
                    });
            });
    }
}

impl eframe::App for PianoXApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.process_bg_events();

        let status = self.player.snapshot();

        // Sync always-on-top for main window
        if self.last_topmost_applied != Some(self.cfg.always_on_top) {
            self.last_topmost_applied = Some(self.cfg.always_on_top);
            let level = if self.cfg.always_on_top {
                egui::WindowLevel::AlwaysOnTop
            } else {
                egui::WindowLevel::Normal
            };
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
        }

        // Sync native Win32 HUD Overlay without disturbing main OpenGL context
        self.hud.sync(
            self.cfg.show_hud,
            self.cfg.hide_from_capture,
            &self.cfg.hud_position,
            &self.cfg.accent_color,
            &self.cfg.play_pause_key,
            &self.cfg.stop_key,
            &self.editor_title,
            &status,
        );

        // Apply Win32 Stealth (WDA_EXCLUDEFROMCAPTURE + DWMWA_USE_IMMERSIVE_DARK_MODE) to Main window
        if self.startup_frames < 5 {
            self.startup_frames += 1;
        }
        if self.last_stealth_applied != Some(self.cfg.hide_from_capture)
            || self.startup_frames == 2
            || self.startup_frames == 5
        {
            apply_stealth_to_process_windows(self.cfg.hide_from_capture);
            self.last_stealth_applied = Some(self.cfg.hide_from_capture);
        }

        // Sidebar + Main Content
        self.render_sidebar(ctx, &status);

        let bg = self.bg_color();
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(bg)
                    .inner_margin(egui::Margin::symmetric(14, 14)),
            )
            .show(ctx, |ui| match self.active_page {
                ActivePage::Studio => self.render_studio_page(ctx, ui, &status),
                ActivePage::Online => self.render_online_page(ctx, ui),
                ActivePage::Settings => self.render_settings_page(ctx, ui),
            });

        // Keep live HUD, progress bars, and active keys smoothly updated even when unfocused
        if status.is_playing || self.online_loading {
            ctx.request_repaint_after(Duration::from_millis(45));
        } else {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = save_config(&self.cfg);
        self.hud.close();
        self._hotkeys.stop();
        self.player.stop();
    }
}

fn format_window_label(win: &WindowEntry) -> String {
    let short: String = if win.title.chars().count() > 42 {
        let mut s: String = win.title.chars().take(39).collect();
        s.push_str("...");
        s
    } else {
        win.title.clone()
    };
    format!("{short}  [{}]", win.hwnd)
}
