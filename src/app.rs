use crate::config::{
    load_library, save_library, AppConfig, CookieBrowser, LibraryEntry, MediaFormat,
};
use crate::downloader::{
    check_dependencies, spawn_inspect, spawn_playlist_download, spawn_single_download,
    DependencyStatus, DownloadRequest, EngineEvent, MediaInfo, PlaylistVideo,
};
use crate::icon;
use eframe::egui::{self, Color32, CornerRadius, Margin, Pos2, RichText, Shape, Stroke, Vec2};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

const BG_DARK: Color32 = Color32::from_rgb(0x14, 0x1a, 0x22);
const SURFACE_DARK: Color32 = Color32::from_rgb(0x23, 0x2d, 0x3a);
const BRAND_GREEN: Color32 = Color32::from_rgb(0x3d, 0xdc, 0x97);
const WHITE: Color32 = Color32::WHITE;
const MUTED_LIGHT: Color32 = Color32::from_rgb(0xb4, 0xc0, 0xd0);
const TRACK_ON_WHITE: Color32 = Color32::from_rgb(0xe2, 0xe8, 0xf0);
const STATUS_WARN: Color32 = Color32::from_rgb(0xf5, 0xb9, 0x4c);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MainTab {
    Downloads,
    Library,
    Settings,
}

impl MainTab {
    fn title(self) -> &'static str {
        match self {
            MainTab::Downloads => "Downloads",
            MainTab::Library => "Library",
            MainTab::Settings => "Settings",
        }
    }
}

#[derive(Debug, Clone)]
enum Screen {
    Welcome,
    Main(MainTab),
    VideoOptions {
        url: String,
        title: String,
        duration: String,
        selected: MediaFormat,
    },
    PlaylistSelect {
        playlist_title: String,
        entries: Vec<PlaylistVideo>,
        format: MediaFormat,
    },
    PlaylistDownload,
    DownloadFailed {
        item_id: Option<u64>,
        title: String,
        url: String,
        format: MediaFormat,
        percent: f32,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ItemState {
    Downloading,
    Failed(String),
}

struct ActiveDownload {
    id: u64,
    title: String,
    url: String,
    format: MediaFormat,
    percent: f32,
    speed: String,
    eta: String,
    state: ItemState,
    cancel: Arc<AtomicBool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PlaylistRowState {
    Waiting,
    Downloading,
    Saved,
    Failed(String),
}

struct PlaylistDownloadItem {
    title: String,
    url: String,
    percent: f32,
    state: PlaylistRowState,
}

struct ActivePlaylistBatch {
    batch_id: u64,
    title: String,
    format: MediaFormat,
    save_folder: String,
    items: Vec<PlaylistDownloadItem>,
    paused: bool,
    finished: bool,
    pause_flag: Arc<AtomicBool>,
    cancel_flag: Arc<AtomicBool>,
}

pub struct StashApp {
    config: AppConfig,
    deps: DependencyStatus,
    screen: Screen,
    url_input: String,
    probing_url: bool,
    next_id: u64,
    active_downloads: Vec<ActiveDownload>,
    library: Vec<LibraryEntry>,
    active_playlist: Option<ActivePlaylistBatch>,
    tx: mpsc::Sender<EngineEvent>,
    rx: mpsc::Receiver<EngineEvent>,
}

impl StashApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_theme(&cc.egui_ctx);
        let config = AppConfig::load();
        let deps = check_dependencies(&config.yt_dlp_path);
        let library = load_library();
        let next_id = library.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        let screen = if config.onboarded {
            Screen::Main(MainTab::Downloads)
        } else {
            Screen::Welcome
        };
        let (tx, rx) = mpsc::channel();

        Self {
            config,
            deps,
            screen,
            url_input: String::new(),
            probing_url: false,
            next_id,
            active_downloads: Vec::new(),
            library,
            active_playlist: None,
            tx,
            rx,
        }
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn persist_config(&self) {
        let _ = self.config.save();
    }

    fn start_probe(&mut self, ctx: &egui::Context) {
        let url = self.url_input.trim().to_string();
        if url.is_empty() || self.probing_url {
            return;
        }
        self.probing_url = true;
        spawn_inspect(
            url,
            self.config.cookie_browser,
            self.config.yt_dlp_path.clone(),
            self.tx.clone(),
            ctx.clone(),
        );
    }

    fn start_single_item(
        &mut self,
        ctx: &egui::Context,
        url: String,
        title: String,
        format: MediaFormat,
    ) {
        let id = self.alloc_id();
        let cancel = Arc::new(AtomicBool::new(false));
        let req = DownloadRequest {
            url: url.clone(),
            output_dir: self.config.save_folder.clone(),
            format,
            cookie_browser: self.config.cookie_browser,
            yt_dlp_path: self.config.yt_dlp_path.clone(),
        };

        self.active_downloads.insert(
            0,
            ActiveDownload {
                id,
                title,
                url,
                format,
                percent: 0.0,
                speed: String::new(),
                eta: String::new(),
                state: ItemState::Downloading,
                cancel: Arc::clone(&cancel),
            },
        );

        spawn_single_download(id, req, self.tx.clone(), cancel, ctx.clone());
    }

    fn start_playlist_batch(
        &mut self,
        ctx: &egui::Context,
        title: String,
        selected_entries: Vec<PlaylistVideo>,
        format: MediaFormat,
    ) {
        if selected_entries.is_empty() {
            return;
        }
        if let Some(prev) = &self.active_playlist {
            prev.cancel_flag.store(true, Ordering::Relaxed);
        }

        let batch_id = self.alloc_id();
        let pause_flag = Arc::new(AtomicBool::new(false));
        let cancel_flag = Arc::new(AtomicBool::new(false));

        let items = selected_entries
            .iter()
            .map(|e| PlaylistDownloadItem {
                title: e.title.clone(),
                url: e.url.clone(),
                percent: 0.0,
                state: PlaylistRowState::Waiting,
            })
            .collect();

        self.active_playlist = Some(ActivePlaylistBatch {
            batch_id,
            title,
            format,
            save_folder: self.config.save_folder.clone(),
            items,
            paused: false,
            finished: false,
            pause_flag: Arc::clone(&pause_flag),
            cancel_flag: Arc::clone(&cancel_flag),
        });

        spawn_playlist_download(
            batch_id,
            selected_entries,
            format,
            self.config.cookie_browser,
            self.config.save_folder.clone(),
            self.config.yt_dlp_path.clone(),
            self.tx.clone(),
            pause_flag,
            cancel_flag,
            ctx.clone(),
        );

        self.screen = Screen::PlaylistDownload;
    }

    fn poll_events(&mut self) {
        while let Ok(evt) = self.rx.try_recv() {
            match evt {
                EngineEvent::Inspected { url, result } => {
                    self.probing_url = false;
                    match result {
                        Ok(MediaInfo::Video {
                            url,
                            title,
                            duration,
                        }) => {
                            self.url_input.clear();
                            self.screen = Screen::VideoOptions {
                                url,
                                title,
                                duration,
                                selected: self.config.default_format,
                            };
                        }
                        Ok(MediaInfo::Playlist { title, entries }) => {
                            self.url_input.clear();
                            self.screen = Screen::PlaylistSelect {
                                playlist_title: title,
                                entries,
                                format: self.config.default_format,
                            };
                        }
                        Err(reason) => {
                            self.screen = Screen::DownloadFailed {
                                item_id: None,
                                title: url.clone(),
                                url,
                                format: self.config.default_format,
                                percent: 0.0,
                                reason,
                            };
                        }
                    }
                }
                EngineEvent::ItemProgress {
                    id,
                    percent,
                    speed,
                    eta,
                } => {
                    if let Some(item) = self.active_downloads.iter_mut().find(|d| d.id == id) {
                        item.percent = percent;
                        item.speed = speed;
                        item.eta = eta;
                    }
                }
                EngineEvent::ItemFinished { id, result } => {
                    if let Some(pos) = self.active_downloads.iter().position(|d| d.id == id) {
                        match result {
                            Ok(()) => {
                                let done = self.active_downloads.remove(pos);
                                self.library.insert(
                                    0,
                                    LibraryEntry {
                                        id: done.id,
                                        title: done.title,
                                        url: done.url,
                                        format: done.format,
                                        save_folder: self.config.save_folder.clone(),
                                    },
                                );
                                save_library(&self.library);
                            }
                            Err(reason) => {
                                if reason == "Download cancelled." {
                                    self.active_downloads.remove(pos);
                                } else {
                                    let item = &mut self.active_downloads[pos];
                                    item.state = ItemState::Failed(reason.clone());
                                    self.screen = Screen::DownloadFailed {
                                        item_id: Some(item.id),
                                        title: item.title.clone(),
                                        url: item.url.clone(),
                                        format: item.format,
                                        percent: item.percent,
                                        reason,
                                    };
                                }
                            }
                        }
                    }
                }
                EngineEvent::PlaylistItemStarted { batch_id, index } => {
                    if let Some(batch) = &mut self.active_playlist {
                        if batch.batch_id == batch_id {
                            if let Some(row) = batch.items.get_mut(index) {
                                row.state = PlaylistRowState::Downloading;
                            }
                        }
                    }
                }
                EngineEvent::PlaylistItemProgress {
                    batch_id,
                    index,
                    percent,
                } => {
                    if let Some(batch) = &mut self.active_playlist {
                        if batch.batch_id == batch_id {
                            if let Some(row) = batch.items.get_mut(index) {
                                row.percent = percent;
                                row.state = PlaylistRowState::Downloading;
                            }
                        }
                    }
                }
                EngineEvent::PlaylistItemFinished {
                    batch_id,
                    index,
                    result,
                } => {
                    let mut saved_entry: Option<(String, String, MediaFormat, String)> = None;
                    if let Some(batch) = &mut self.active_playlist {
                        if batch.batch_id == batch_id {
                            if let Some(row) = batch.items.get_mut(index) {
                                match result {
                                    Ok(()) => {
                                        row.percent = 100.0;
                                        row.state = PlaylistRowState::Saved;
                                        saved_entry = Some((
                                            row.title.clone(),
                                            row.url.clone(),
                                            batch.format,
                                            batch.save_folder.clone(),
                                        ));
                                    }
                                    Err(err) => {
                                        row.state = PlaylistRowState::Failed(err);
                                    }
                                }
                            }
                        }
                    }
                    if let Some((title, url, format, save_folder)) = saved_entry {
                        let id = self.alloc_id();
                        self.library.insert(
                            0,
                            LibraryEntry {
                                id,
                                title,
                                url,
                                format,
                                save_folder,
                            },
                        );
                        save_library(&self.library);
                    }
                }
                EngineEvent::PlaylistFinished {
                    batch_id,
                    cancelled,
                } => {
                    if let Some(batch) = &mut self.active_playlist {
                        if batch.batch_id == batch_id {
                            batch.finished = true;
                            if cancelled {
                                self.screen = Screen::Main(MainTab::Downloads);
                            }
                        }
                    }
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Screen 1: Welcome
    // -----------------------------------------------------------------------
    fn render_welcome(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BRAND_GREEN).inner_margin(Margin::same(52)))
            .show(ctx, |ui| {
                brand_header(ui, BG_DARK);
                ui.add_space(32.0);

                ui.label(
                    RichText::new("Keep it.\nWatch it\noffline.")
                        .size(86.0)
                        .strong()
                        .color(BG_DARK),
                );

                ui.add_space(20.0);
                ui.label(
                    RichText::new("Save videos you own or have permission to keep.")
                        .size(24.0)
                        .color(BG_DARK),
                );

                ui.add_space(32.0);
                ui.horizontal(|ui| {
                    if pill_button(ui, "Choose save folder", BG_DARK, WHITE, 52.0, 28.0) {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            self.config.save_folder = folder.display().to_string();
                        }
                        self.config.onboarded = true;
                        self.persist_config();
                        self.screen = Screen::Main(MainTab::Downloads);
                    }
                    ui.add_space(12.0);
                    if pill_button(ui, "Skip", WHITE, BG_DARK, 52.0, 28.0) {
                        self.config.onboarded = true;
                        self.persist_config();
                        self.screen = Screen::Main(MainTab::Downloads);
                    }
                });
            });
    }

    // -----------------------------------------------------------------------
    // Screen 2: Main Desktop (Downloads / Library / Settings)
    // -----------------------------------------------------------------------
    fn render_main(&mut self, ctx: &egui::Context, tab: MainTab) {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG_DARK).inner_margin(Margin::same(0)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // Angled green hero header matching clip-path: polygon(0 0, 100% 0, 100% 86%, 0 100%)
                        let header_height = if tab == MainTab::Downloads {
                            295.0
                        } else {
                            215.0
                        };
                        let avail_w = ui.available_width();
                        let (header_rect, _) = ui.allocate_exact_size(
                            Vec2::new(avail_w, header_height),
                            egui::Sense::hover(),
                        );

                        let poly = vec![
                            header_rect.left_top(),
                            header_rect.right_top(),
                            Pos2::new(
                                header_rect.right(),
                                header_rect.top() + header_rect.height() * 0.86,
                            ),
                            header_rect.left_bottom(),
                        ];
                        ui.painter()
                            .add(Shape::convex_polygon(poly, BRAND_GREEN, Stroke::NONE));

                        let inner_rect = header_rect.shrink2(Vec2::new(38.0, 22.0));
                        let mut header_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(inner_rect)
                                .layout(egui::Layout::top_down(egui::Align::LEFT)),
                        );

                        // Top navigation bar
                        header_ui.horizontal(|ui| {
                            brand_header(ui, BG_DARK);

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    for t in [
                                        MainTab::Settings,
                                        MainTab::Library,
                                        MainTab::Downloads,
                                    ] {
                                        let active = t == tab;
                                        let bg = if active { BG_DARK } else { Color32::TRANSPARENT };
                                        let fg = if active { WHITE } else { BG_DARK };
                                        if pill_button(ui, t.title(), bg, fg, 44.0, 22.0) {
                                            self.screen = Screen::Main(t);
                                        }
                                        ui.add_space(4.0);
                                    }

                                    if self.active_playlist.is_some() {
                                        ui.add_space(8.0);
                                        if pill_button(
                                            ui,
                                            "Playlist queue",
                                            SURFACE_DARK,
                                            WHITE,
                                            44.0,
                                            20.0,
                                        ) {
                                            self.screen = Screen::PlaylistDownload;
                                        }
                                    }
                                },
                            );
                        });

                        header_ui.add_space(16.0);
                        header_ui.label(
                            RichText::new(tab.title())
                                .size(76.0)
                                .strong()
                                .color(BG_DARK),
                        );

                        // URL drop bar (Downloads tab only)
                        if tab == MainTab::Downloads {
                            header_ui.add_space(16.0);
                            egui::Frame::NONE
                                .fill(BG_DARK)
                                .corner_radius(CornerRadius::same(20))
                                .inner_margin(Margin::same(10))
                                .show(&mut header_ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let controls_w = 320.0;
                                        let input_w =
                                            (ui.available_width() - controls_w).max(200.0);

                                        let resp = ui.add_enabled(
                                            !self.probing_url,
                                            egui::TextEdit::singleline(&mut self.url_input)
                                                .desired_width(input_w)
                                                .frame(false)
                                                .font(egui::FontId::proportional(22.0))
                                                .text_color(WHITE)
                                                .margin(Margin::symmetric(14, 14))
                                                .hint_text(
                                                    RichText::new("Drop a link here")
                                                        .size(22.0)
                                                        .color(MUTED_LIGHT),
                                                ),
                                        );

                                        let enter_pressed = resp.lost_focus()
                                            && ui.input(|i| i.key_pressed(egui::Key::Enter));

                                        // Format selector pill
                                        egui::Frame::NONE
                                            .fill(SURFACE_DARK)
                                            .corner_radius(CornerRadius::same(12))
                                            .inner_margin(Margin::symmetric(10, 12))
                                            .show(ui, |ui| {
                                                egui::ComboBox::from_id_salt("main_fmt")
                                                    .selected_text(
                                                        RichText::new(
                                                            self.config.default_format.label(),
                                                        )
                                                        .size(16.0)
                                                        .strong()
                                                        .color(WHITE),
                                                    )
                                                    .width(120.0)
                                                    .show_ui(ui, |ui| {
                                                        for fmt in MediaFormat::ALL {
                                                            if ui
                                                                .selectable_value(
                                                                    &mut self.config.default_format,
                                                                    fmt,
                                                                    fmt.label(),
                                                                )
                                                                .changed()
                                                            {
                                                                self.persist_config();
                                                            }
                                                        }
                                                    });
                                            });

                                        ui.add_space(6.0);

                                        let btn_label = if self.probing_url {
                                            "Checking..."
                                        } else {
                                            "Stash it"
                                        };
                                        let stash_btn = egui::Button::new(
                                            RichText::new(btn_label)
                                                .size(20.0)
                                                .strong()
                                                .color(BG_DARK),
                                        )
                                        .fill(BRAND_GREEN)
                                        .corner_radius(CornerRadius::same(12))
                                        .min_size(Vec2::new(146.0, 56.0));

                                        if ui
                                            .add_enabled(!self.probing_url, stash_btn)
                                            .clicked()
                                            || enter_pressed
                                        {
                                            self.start_probe(ctx);
                                        }
                                    });
                                });
                        }

                        // Main body area
                        egui::Frame::NONE
                            .inner_margin(Margin::symmetric(40, 20))
                            .show(ui, |ui| match tab {
                                MainTab::Downloads => self.render_downloads_grid(ui),
                                MainTab::Library => self.render_library_grid(ui),
                                MainTab::Settings => self.render_settings_tab(ui),
                            });
                    });
            });
    }

    fn render_downloads_grid(&mut self, ui: &mut egui::Ui) {
        if self.active_downloads.is_empty() {
            ui.add_space(16.0);
            ui.label(
                RichText::new("Nothing here yet.")
                    .size(30.0)
                    .strong()
                    .color(WHITE),
            );
            return;
        }

        let cols = ((ui.available_width() / 340.0).floor() as usize).clamp(1, 3);
        let gap = 24.0;
        let card_w = (ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32;

        let mut cancel_ids = Vec::new();
        let mut open_error_idx: Option<usize> = None;

        let total = self.active_downloads.len();
        let mut idx = 0;
        while idx < total {
            ui.horizontal_top(|ui| {
                for c in 0..cols {
                    let i = idx + c;
                    if i >= total {
                        break;
                    }
                    if c > 0 {
                        ui.add_space(gap);
                    }
                    let card_bg = if i % 2 == 0 { BRAND_GREEN } else { WHITE };
                    let track_bg = if i % 2 == 0 { WHITE } else { TRACK_ON_WHITE };
                    let item = &self.active_downloads[i];

                    egui::Frame::NONE
                        .fill(card_bg)
                        .corner_radius(CornerRadius::same(24))
                        .inner_margin(Margin::same(24))
                        .show(ui, |ui| {
                            ui.set_width(card_w - 48.0);
                            ui.label(
                                RichText::new(format!("{:.0}%", item.percent))
                                    .size(72.0)
                                    .strong()
                                    .color(BG_DARK),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(&item.title)
                                    .size(22.0)
                                    .strong()
                                    .color(BG_DARK),
                            );

                            let meta = match &item.state {
                                ItemState::Downloading => {
                                    if !item.speed.is_empty() && !item.eta.is_empty() {
                                        format!(
                                            "{} · {} · ETA {}",
                                            item.format.label(),
                                            item.speed,
                                            item.eta
                                        )
                                    } else {
                                        item.format.label().to_string()
                                    }
                                }
                                ItemState::Failed(_) => format!("{} · Failed", item.format.label()),
                            };
                            ui.label(RichText::new(meta).size(15.0).color(BG_DARK));

                            ui.add_space(10.0);
                            paint_progress_bar(ui, item.percent / 100.0, 14.0, track_bg, BG_DARK);
                            ui.add_space(14.0);

                            match &item.state {
                                ItemState::Downloading => {
                                    if pill_button(ui, "Cancel", BG_DARK, WHITE, 44.0, 22.0) {
                                        cancel_ids.push(item.id);
                                    }
                                }
                                ItemState::Failed(_) => {
                                    if pill_button(ui, "Inspect", BG_DARK, WHITE, 44.0, 22.0) {
                                        open_error_idx = Some(i);
                                    }
                                }
                            }
                        });
                }
            });
            ui.add_space(gap);
            idx += cols;
        }

        for id in cancel_ids {
            if let Some(item) = self.active_downloads.iter().find(|d| d.id == id) {
                item.cancel.store(true, Ordering::Relaxed);
            }
        }

        if let Some(i) = open_error_idx {
            if let Some(item) = self.active_downloads.get(i) {
                let reason = match &item.state {
                    ItemState::Failed(r) => r.clone(),
                    _ => String::new(),
                };
                self.screen = Screen::DownloadFailed {
                    item_id: Some(item.id),
                    title: item.title.clone(),
                    url: item.url.clone(),
                    format: item.format,
                    percent: item.percent,
                    reason,
                };
            }
        }
    }

    fn render_library_grid(&mut self, ui: &mut egui::Ui) {
        if self.library.is_empty() {
            ui.add_space(16.0);
            ui.label(
                RichText::new("Nothing here yet.")
                    .size(30.0)
                    .strong()
                    .color(WHITE),
            );
            return;
        }

        let cols = ((ui.available_width() / 340.0).floor() as usize).clamp(1, 3);
        let gap = 24.0;
        let card_w = (ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32;

        let mut remove_id: Option<u64> = None;
        let total = self.library.len();
        let mut idx = 0;

        while idx < total {
            ui.horizontal_top(|ui| {
                for c in 0..cols {
                    let i = idx + c;
                    if i >= total {
                        break;
                    }
                    if c > 0 {
                        ui.add_space(gap);
                    }
                    let card_bg = if i % 2 == 0 { BRAND_GREEN } else { WHITE };
                    let track_bg = if i % 2 == 0 { WHITE } else { TRACK_ON_WHITE };
                    let entry = &self.library[i];

                    egui::Frame::NONE
                        .fill(card_bg)
                        .corner_radius(CornerRadius::same(24))
                        .inner_margin(Margin::same(24))
                        .show(ui, |ui| {
                            ui.set_width(card_w - 48.0);
                            ui.label(RichText::new("100%").size(72.0).strong().color(BG_DARK));
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(&entry.title)
                                    .size(22.0)
                                    .strong()
                                    .color(BG_DARK),
                            );
                            ui.label(
                                RichText::new(format!("{} · Done", entry.format.label()))
                                    .size(15.0)
                                    .color(BG_DARK),
                            );

                            ui.add_space(10.0);
                            paint_progress_bar(ui, 1.0, 14.0, track_bg, BG_DARK);
                            ui.add_space(14.0);

                            ui.horizontal(|ui| {
                                if pill_button(ui, "Open folder", BG_DARK, WHITE, 42.0, 18.0) {
                                    let _ = std::fs::create_dir_all(&entry.save_folder);
                                    let _ = open::that(&entry.save_folder);
                                }
                                ui.add_space(6.0);
                                if pill_button(ui, "Remove", SURFACE_DARK, WHITE, 42.0, 18.0) {
                                    remove_id = Some(entry.id);
                                }
                            });
                        });
                }
            });
            ui.add_space(gap);
            idx += cols;
        }

        if let Some(id) = remove_id {
            self.library.retain(|e| e.id != id);
            save_library(&self.library);
        }
    }

    fn render_settings_tab(&mut self, ui: &mut egui::Ui) {
        ui.set_max_width(680.0);

        ui.label(RichText::new("Save folder").size(22.0).strong().color(WHITE));
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            let input_w = (ui.available_width() - 210.0).max(200.0);
            egui::Frame::NONE
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::new(3.0_f32, BRAND_GREEN))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.config.save_folder)
                            .desired_width(input_w)
                            .frame(false)
                            .font(egui::FontId::proportional(20.0))
                            .text_color(WHITE),
                    );
                    if resp.changed() {
                        self.persist_config();
                    }
                });

            ui.add_space(8.0);
            if pill_button(ui, "Browse", BRAND_GREEN, BG_DARK, 48.0, 20.0) {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    self.config.save_folder = folder.display().to_string();
                    self.persist_config();
                }
            }
            if pill_button(ui, "Open", SURFACE_DARK, WHITE, 48.0, 18.0) {
                let _ = std::fs::create_dir_all(&self.config.save_folder);
                let _ = open::that(&self.config.save_folder);
            }
        });

        ui.add_space(24.0);

        if ui
            .checkbox(
                &mut self.config.notify_when_done,
                RichText::new("Notify me when done")
                    .size(22.0)
                    .strong()
                    .color(WHITE),
            )
            .changed()
        {
            self.persist_config();
        }

        ui.add_space(24.0);

        ui.label(
            RichText::new("Browser sign-in (for private Facebook & member videos)")
                .size(20.0)
                .strong()
                .color(WHITE),
        );
        ui.add_space(8.0);
        egui::Frame::NONE
            .fill(SURFACE_DARK)
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                egui::ComboBox::from_id_salt("cookie_browser")
                    .selected_text(
                        RichText::new(self.config.cookie_browser.label())
                            .size(16.0)
                            .strong()
                            .color(WHITE),
                    )
                    .width(240.0)
                    .show_ui(ui, |ui| {
                        for browser in CookieBrowser::ALL {
                            if ui
                                .selectable_value(
                                    &mut self.config.cookie_browser,
                                    browser,
                                    browser.label(),
                                )
                                .changed()
                            {
                                self.persist_config();
                            }
                        }
                    });
            });

        ui.add_space(28.0);

        // Engine status & optional yt-dlp path
        ui.label(
            RichText::new("Download engine")
                .size(22.0)
                .strong()
                .color(WHITE),
        );
        ui.add_space(10.0);

        ui.horizontal(|ui| {
            dep_badge(ui, "yt-dlp", self.deps.yt_dlp.is_some());
            ui.add_space(8.0);
            dep_badge(ui, "ffmpeg", self.deps.ffmpeg.is_some());
            ui.add_space(8.0);
            if pill_button(ui, "Re-check", SURFACE_DARK, WHITE, 36.0, 16.0) {
                self.deps = check_dependencies(&self.config.yt_dlp_path);
            }
        });

        ui.add_space(14.0);
        ui.label(
            RichText::new("Custom yt-dlp path (optional)")
                .size(16.0)
                .color(MUTED_LIGHT),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 120.0).max(200.0);
            egui::Frame::NONE
                .fill(SURFACE_DARK)
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.config.yt_dlp_path)
                            .desired_width(w)
                            .frame(false)
                            .font(egui::FontId::proportional(16.0))
                            .text_color(WHITE)
                            .hint_text("Leave blank to use yt-dlp automatically"),
                    );
                    if resp.changed() {
                        self.persist_config();
                        self.deps = check_dependencies(&self.config.yt_dlp_path);
                    }
                });
            ui.add_space(6.0);
            if pill_button(ui, "Browse", SURFACE_DARK, WHITE, 42.0, 18.0) {
                if let Some(file) = rfd::FileDialog::new().pick_file() {
                    self.config.yt_dlp_path = file.display().to_string();
                    self.persist_config();
                    self.deps = check_dependencies(&self.config.yt_dlp_path);
                }
            }
        });

        ui.add_space(28.0);
        if pill_button(ui, "Show welcome screen", SURFACE_DARK, WHITE, 44.0, 22.0) {
            self.screen = Screen::Welcome;
        }
    }

    // -----------------------------------------------------------------------
    // Screen 3: Video Options ("Pick your cut")
    // -----------------------------------------------------------------------
    fn render_video_options(
        &mut self,
        ctx: &egui::Context,
        url: String,
        title: String,
        duration: String,
        mut selected: MediaFormat,
    ) {
        let mut go_back = false;
        let mut start_now = false;

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG_DARK).inner_margin(Margin::same(52)))
            .show(ctx, |ui| {
                brand_header(ui, WHITE);
                ui.add_space(28.0);

                ui.label(
                    RichText::new("Pick your cut")
                        .size(84.0)
                        .strong()
                        .color(WHITE),
                );
                ui.add_space(12.0);

                ui.label(
                    RichText::new(format!("{title} · {duration}"))
                        .size(24.0)
                        .color(MUTED_LIGHT),
                );
                ui.add_space(26.0);

                ui.label(RichText::new("Quality").size(18.0).color(MUTED_LIGHT));
                ui.add_space(12.0);

                let gap = 22.0;
                let card_w = (ui.available_width() - gap * 2.0) / 3.0;

                ui.horizontal(|ui| {
                    for (idx, fmt) in MediaFormat::ALL.iter().enumerate() {
                        if idx > 0 {
                            ui.add_space(gap);
                        }
                        let is_selected = selected == *fmt;
                        let bg = if idx == 1 { WHITE } else { BRAND_GREEN };
                        let border = if is_selected {
                            Stroke::new(4.0_f32, WHITE)
                        } else {
                            Stroke::NONE
                        };

                        let resp = egui::Frame::NONE
                            .fill(bg)
                            .stroke(border)
                            .corner_radius(CornerRadius::same(24))
                            .inner_margin(Margin::same(26))
                            .show(ui, |ui| {
                                ui.set_width(card_w - 52.0);
                                ui.set_min_height(150.0);

                                // Custom radio dot
                                let (dot_rect, _) = ui.allocate_exact_size(
                                    Vec2::splat(26.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_stroke(
                                    dot_rect.center(),
                                    11.0,
                                    Stroke::new(2.5_f32, BG_DARK),
                                );
                                if is_selected {
                                    ui.painter().circle_filled(dot_rect.center(), 6.0, BG_DARK);
                                }

                                ui.add_space(10.0);
                                ui.label(
                                    RichText::new(fmt.short_title())
                                        .size(52.0)
                                        .strong()
                                        .color(BG_DARK),
                                );
                                ui.label(
                                    RichText::new(fmt.subtitle())
                                        .size(20.0)
                                        .color(BG_DARK),
                                );
                            })
                            .response
                            .interact(egui::Sense::click());

                        if resp.clicked() {
                            selected = *fmt;
                        }
                    }
                });

                ui.add_space(32.0);
                ui.horizontal(|ui| {
                    if pill_button(ui, "Stash it", BRAND_GREEN, BG_DARK, 54.0, 32.0) {
                        start_now = true;
                    }
                    ui.add_space(12.0);
                    if pill_button(ui, "Back", SURFACE_DARK, WHITE, 54.0, 32.0) {
                        go_back = true;
                    }
                });
            });

        if start_now {
            self.config.default_format = selected;
            self.persist_config();
            self.start_single_item(ctx, url, title, selected);
            self.screen = Screen::Main(MainTab::Downloads);
        } else if go_back {
            self.screen = Screen::Main(MainTab::Downloads);
        } else {
            self.screen = Screen::VideoOptions {
                url,
                title,
                duration,
                selected,
            };
        }
    }

    // -----------------------------------------------------------------------
    // Screen 4: Playlist Selection ("Grab the set")
    // -----------------------------------------------------------------------
    fn render_playlist_select(
        &mut self,
        ctx: &egui::Context,
        playlist_title: String,
        mut entries: Vec<PlaylistVideo>,
        mut format: MediaFormat,
    ) {
        let mut start_playlist = false;
        let mut go_back = false;

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG_DARK).inner_margin(Margin::same(52)))
            .show(ctx, |ui| {
                brand_header(ui, WHITE);
                ui.add_space(24.0);

                ui.label(
                    RichText::new("Grab the set")
                        .size(84.0)
                        .strong()
                        .color(WHITE),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&playlist_title)
                            .size(20.0)
                            .color(MUTED_LIGHT),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        egui::ComboBox::from_id_salt("playlist_fmt")
                            .selected_text(format.label())
                            .show_ui(ui, |ui| {
                                for f in MediaFormat::ALL {
                                    ui.selectable_value(&mut format, f, f.label());
                                }
                            });
                        if ui.button("None").clicked() {
                            for e in &mut entries {
                                e.selected = false;
                            }
                        }
                        if ui.button("All").clicked() {
                            for e in &mut entries {
                                e.selected = true;
                            }
                        }
                    });
                });
                ui.add_space(18.0);

                let list_h = (ui.available_height() - 88.0).max(180.0);
                egui::ScrollArea::vertical()
                    .max_height(list_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for entry in &mut entries {
                            egui::Frame::NONE
                                .fill(WHITE)
                                .corner_radius(CornerRadius::same(18))
                                .inner_margin(Margin::symmetric(24, 16))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.checkbox(&mut entry.selected, "");
                                        ui.add_space(8.0);
                                        ui.label(
                                            RichText::new(&entry.title)
                                                .size(22.0)
                                                .strong()
                                                .color(BG_DARK),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(&entry.duration)
                                                        .size(20.0)
                                                        .color(BG_DARK),
                                                );
                                            },
                                        );
                                    });
                                });
                            ui.add_space(12.0);
                        }
                    });

                ui.add_space(16.0);
                let selected_count = entries.iter().filter(|e| e.selected).count();
                let label = if selected_count == 1 {
                    "Stash 1 video".to_string()
                } else {
                    format!("Stash {selected_count} videos")
                };

                ui.horizontal(|ui| {
                    ui.add_enabled_ui(selected_count > 0, |ui| {
                        if pill_button(ui, &label, BRAND_GREEN, BG_DARK, 54.0, 32.0) {
                            start_playlist = true;
                        }
                    });
                    ui.add_space(12.0);
                    if pill_button(ui, "Back", SURFACE_DARK, WHITE, 54.0, 32.0) {
                        go_back = true;
                    }
                });
            });

        if start_playlist {
            let chosen: Vec<PlaylistVideo> = entries.into_iter().filter(|e| e.selected).collect();
            self.start_playlist_batch(ctx, playlist_title, chosen, format);
        } else if go_back {
            self.screen = Screen::Main(MainTab::Downloads);
        } else {
            self.screen = Screen::PlaylistSelect {
                playlist_title,
                entries,
                format,
            };
        }
    }

    // -----------------------------------------------------------------------
    // Screen 5: Playlist Download (Split Screen)
    // -----------------------------------------------------------------------
    fn render_playlist_download(&mut self, ctx: &egui::Context) {
        let mut go_home = false;

        if let Some(batch) = &mut self.active_playlist {
            let saved_count = batch
                .items
                .iter()
                .filter(|i| matches!(i.state, PlaylistRowState::Saved))
                .count();
            let total_count = batch.items.len();

            egui::SidePanel::left("playlist_sidebar")
                .exact_width(400.0)
                .resizable(false)
                .frame(egui::Frame::NONE.fill(BRAND_GREEN).inner_margin(Margin::same(42)))
                .show(ctx, |ui| {
                    brand_header(ui, BG_DARK);

                    ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                        ui.horizontal(|ui| {
                            if batch.finished {
                                if pill_button(ui, "Done", BG_DARK, WHITE, 52.0, 28.0) {
                                    go_home = true;
                                }
                                ui.add_space(8.0);
                                if pill_button(ui, "Open folder", WHITE, BG_DARK, 52.0, 24.0) {
                                    let _ = open::that(&batch.save_folder);
                                }
                            } else {
                                let pause_label = if batch.paused { "Resume" } else { "Pause all" };
                                if pill_button(ui, pause_label, BG_DARK, WHITE, 52.0, 26.0) {
                                    batch.paused = !batch.paused;
                                    batch.pause_flag.store(batch.paused, Ordering::Relaxed);
                                }
                                ui.add_space(8.0);
                                if pill_button(ui, "Cancel", WHITE, BG_DARK, 52.0, 26.0) {
                                    batch.cancel_flag.store(true, Ordering::Relaxed);
                                    go_home = true;
                                }
                            }
                        });

                        ui.add_space(18.0);
                        ui.label(
                            RichText::new(format!(
                                "{} · saving to {}",
                                batch.format.label(),
                                batch.save_folder
                            ))
                            .size(18.0)
                            .color(BG_DARK),
                        );

                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(&batch.title)
                                .size(38.0)
                                .strong()
                                .color(BG_DARK),
                        );

                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!("{saved_count}/{total_count}"))
                                .size(118.0)
                                .strong()
                                .color(BG_DARK),
                        );
                    });
                });

            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(BG_DARK).inner_margin(Margin::same(42)))
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for (idx, item) in batch.items.iter().enumerate() {
                                let is_active =
                                    matches!(item.state, PlaylistRowState::Downloading);
                                let row_bg = if is_active { WHITE } else { SURFACE_DARK };
                                let fg = if is_active { BG_DARK } else { WHITE };

                                let status_text = match &item.state {
                                    PlaylistRowState::Waiting => "Waiting".to_string(),
                                    PlaylistRowState::Downloading => {
                                        format!("Downloading · {:.0}%", item.percent)
                                    }
                                    PlaylistRowState::Saved => "Saved".to_string(),
                                    PlaylistRowState::Failed(_) => "Failed".to_string(),
                                };

                                egui::Frame::NONE
                                    .fill(row_bg)
                                    .corner_radius(CornerRadius::same(18))
                                    .inner_margin(Margin::symmetric(24, 18))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(format!("{}. {}", idx + 1, item.title))
                                                    .size(20.0)
                                                    .strong()
                                                    .color(fg),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        RichText::new(status_text)
                                                            .size(18.0)
                                                            .strong()
                                                            .color(fg),
                                                    );
                                                },
                                            );
                                        });
                                        ui.add_space(10.0);
                                        paint_progress_bar(
                                            ui,
                                            item.percent / 100.0,
                                            8.0,
                                            BG_DARK,
                                            BRAND_GREEN,
                                        );
                                    });
                                ui.add_space(14.0);
                            }
                        });
                });
        } else {
            go_home = true;
        }

        if go_home {
            self.screen = Screen::Main(MainTab::Downloads);
        }
    }

    // -----------------------------------------------------------------------
    // Screen 6: Download Failed ("That one slipped.")
    // -----------------------------------------------------------------------
    fn render_download_failed(
        &mut self,
        ctx: &egui::Context,
        item_id: Option<u64>,
        title: String,
        url: String,
        format: MediaFormat,
        percent: f32,
        reason: String,
    ) {
        let mut do_retry = false;
        let mut do_remove = false;

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG_DARK).inner_margin(Margin::same(52)))
            .show(ctx, |ui| {
                brand_header(ui, WHITE);
                ui.add_space(32.0);

                ui.label(
                    RichText::new("That one\nslipped.")
                        .size(88.0)
                        .strong()
                        .color(WHITE),
                );
                ui.add_space(18.0);

                let detail = if percent > 0.0 {
                    format!("Stopped at {:.0}%. {reason}", percent)
                } else {
                    reason.clone()
                };
                ui.label(RichText::new(detail).size(24.0).color(MUTED_LIGHT));

                ui.add_space(32.0);
                ui.horizontal(|ui| {
                    if pill_button(ui, "Retry", BRAND_GREEN, BG_DARK, 54.0, 32.0) {
                        do_retry = true;
                    }
                    ui.add_space(12.0);
                    if pill_button(ui, "Remove", WHITE, BG_DARK, 54.0, 32.0) {
                        do_remove = true;
                    }
                });
            });

        if do_retry {
            if let Some(id) = item_id {
                self.active_downloads.retain(|d| d.id != id);
            }
            self.start_single_item(ctx, url, title, format);
            self.screen = Screen::Main(MainTab::Downloads);
        } else if do_remove {
            if let Some(id) = item_id {
                self.active_downloads.retain(|d| d.id != id);
            }
            self.screen = Screen::Main(MainTab::Downloads);
        }
    }
}

impl eframe::App for StashApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events();

        match self.screen.clone() {
            Screen::Welcome => self.render_welcome(ctx),
            Screen::Main(tab) => self.render_main(ctx, tab),
            Screen::VideoOptions {
                url,
                title,
                duration,
                selected,
            } => self.render_video_options(ctx, url, title, duration, selected),
            Screen::PlaylistSelect {
                playlist_title,
                entries,
                format,
            } => self.render_playlist_select(ctx, playlist_title, entries, format),
            Screen::PlaylistDownload => self.render_playlist_download(ctx),
            Screen::DownloadFailed {
                item_id,
                title,
                url,
                format,
                percent,
                reason,
            } => self.render_download_failed(ctx, item_id, title, url, format, percent, reason),
        }
    }
}

// ---------------------------------------------------------------------------
// Shared UI Helpers
// ---------------------------------------------------------------------------

fn brand_header(ui: &mut egui::Ui, text_color: Color32) {
    ui.horizontal(|ui| {
        icon::paint_logo(ui, 46.0);
        ui.add_space(6.0);
        ui.label(
            RichText::new("stash")
                .size(30.0)
                .strong()
                .color(text_color),
        );
    });
}

fn pill_button(
    ui: &mut egui::Ui,
    label: &str,
    bg: Color32,
    fg: Color32,
    height: f32,
    pad_x: f32,
) -> bool {
    let btn = egui::Button::new(RichText::new(label).size(17.0).strong().color(fg))
        .fill(bg)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(40))
        .min_size(Vec2::new(pad_x * 2.0 + label.len() as f32 * 8.0, height));
    ui.add(btn).clicked()
}

fn paint_progress_bar(
    ui: &mut egui::Ui,
    fraction: f32,
    height: f32,
    track: Color32,
    fill: Color32,
) {
    let w = ui.available_width().max(40.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, height), egui::Sense::hover());
    let radius = CornerRadius::same((height / 2.0).round() as u8);
    ui.painter().rect_filled(rect, radius, track);

    let clamped = fraction.clamp(0.0, 1.0);
    if clamped > 0.0 {
        let mut fill_rect = rect;
        fill_rect.max.x = rect.min.x + rect.width() * clamped;
        ui.painter().rect_filled(fill_rect, radius, fill);
    }
}

fn dep_badge(ui: &mut egui::Ui, name: &str, ok: bool) {
    let (fg, bg) = if ok {
        (BG_DARK, BRAND_GREEN)
    } else {
        (BG_DARK, STATUS_WARN)
    };
    egui::Frame::NONE
        .fill(bg)
        .corner_radius(CornerRadius::same(40))
        .inner_margin(Margin::symmetric(14, 6))
        .show(ui, |ui| {
            let status = if ok { "Ready" } else { "Missing" };
            ui.label(
                RichText::new(format!("{name}: {status}"))
                    .size(14.0)
                    .strong()
                    .color(fg),
            );
        });
}

fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = BG_DARK;
    visuals.panel_fill = BG_DARK;
    visuals.extreme_bg_color = BG_DARK;
    visuals.widgets.noninteractive.bg_fill = SURFACE_DARK;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, WHITE);
    visuals.widgets.inactive.bg_fill = SURFACE_DARK;
    visuals.widgets.inactive.weak_bg_fill = SURFACE_DARK;
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x2e, 0x3b, 0x4c);
    visuals.widgets.hovered.bg_stroke = Stroke::NONE;
    visuals.widgets.active.bg_fill = Color32::from_rgb(0x36, 0x46, 0x5c);
    visuals.selection.bg_fill = BRAND_GREEN.gamma_multiply(0.3);
    visuals.selection.stroke = Stroke::new(1.0_f32, BRAND_GREEN);
    ctx.set_visuals(visuals);
}
