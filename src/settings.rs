//! `show-lock --settings`: set the password, shortcut and options.

use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, Color32, RichText, Vec2};

use crate::config::{Background, Config, Hotkey, MIN_PASSWORD_LEN};
use crate::platform;

/// The window's size when it was last closed, if any.
fn saved_size() -> Option<[f32; 2]> {
    let text = std::fs::read_to_string(size_file()).ok()?;
    let mut it = text.split_whitespace().map(|n| n.parse::<f32>().ok());
    let (w, h) = (it.next()??, it.next()??);
    (w >= 300.0 && h >= 300.0 && w < 10000.0 && h < 10000.0).then_some([w, h])
}

fn size_file() -> std::path::PathBuf {
    Config::folder().join("settings-window.txt")
}

pub fn run() {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Show Lock settings")
            // Small enough to fit a 1080p screen at 150% scaling (and shrunk
            // to fit smaller screens on the first frame); the options
            // scroll if the window is smaller than they are.
            .with_inner_size(saved_size().unwrap_or([480.0, 620.0]))
            .with_min_inner_size([400.0, 360.0])
            .with_icon(egui::IconData {
                rgba: include_bytes!("../assets/icon-64.rgba").to_vec(),
                width: 64,
                height: 64,
            }),
        ..Default::default()
    };
    let _ = eframe::run_native(
        "Show Lock settings",
        options,
        Box::new(|cc| {
            crate::style::setup(&cc.egui_ctx);
            Ok(Box::new(Settings::new()))
        }),
    );
}

struct Settings {
    config: Config,
    new_password: String,
    confirm: String,
    startup: bool,
    hello_status: HelloStatus,
    hello_rx: Option<Receiver<bool>>,
    status: Option<(String, bool)>,
    frames: u32,
    /// The walk-away watcher's last status, and when it was read.
    away: Option<crate::away::Status>,
    away_read: Option<std::time::Instant>,
    /// The settings as last saved, to spot unsaved changes.
    saved: Config,
    saved_startup: bool,
    /// Closing was asked for while there were unsaved changes.
    asking_to_close: bool,
    /// The window has been fitted to the screen.
    fitted: bool,
    /// The window's current size, saved when it closes.
    size: Option<[f32; 2]>,
    /// Heights of the settings and of the button bar, last frame.
    content_h: Option<f32>,
    panel_h: Option<f32>,
    update: Update,
}

/// The Updates section.
enum Update {
    Idle,
    Checking(Receiver<Result<Option<crate::update::Release>, String>>),
    UpToDate,
    Available(crate::update::Release),
    Installing(Receiver<Result<(), String>>),
    /// The installer is running; it closes this window.
    Started,
    Failed(String),
}

enum HelloStatus {
    Checking,
    Available,
    Unavailable,
}

impl Settings {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(platform::hello_available());
        });
        let config = Config::load();
        let startup = platform::startup_enabled();
        Self {
            saved: config.clone(),
            saved_startup: startup,
            asking_to_close: false,
            fitted: false,
            size: None,
            content_h: None,
            panel_h: None,
            config,
            new_password: String::new(),
            confirm: String::new(),
            startup,
            hello_status: HelloStatus::Checking,
            hello_rx: Some(rx),
            status: None,
            frames: 0,
            away: None,
            away_read: None,
            update: Update::Idle,
        }
    }

    fn save(&mut self) -> Result<(), String> {
        let mut config = self.config.clone();
        if !self.new_password.is_empty() || !config.has_password() {
            if self.new_password != self.confirm {
                return Err("The two passwords don't match.".into());
            }
            config.set_password(&self.new_password)?;
        }
        config.hotkey.validate()?;
        config.save()?;
        platform::set_startup(self.startup)?;
        self.saved = config.clone();
        self.saved_startup = self.startup;
        self.config = config;
        platform::settings_saved();
        self.new_password.clear();
        self.confirm.clear();
        Ok(())
    }

    fn unsaved(&self) -> bool {
        !self.new_password.is_empty()
            || !self.confirm.is_empty()
            || self.config != self.saved
            || self.startup != self.saved_startup
    }

    /// Size the window to show every setting (as far as the screen allows),
    /// and remember its size.
    fn fit_window(&mut self, ctx: &egui::Context) {
        let (inner, monitor) = ctx.input(|i| (i.viewport().inner_rect, i.viewport().monitor_size));
        if let Some(r) = inner {
            self.size = Some([r.width(), r.height()]);
        }
        if self.fitted {
            return;
        }
        // Wait until the settings have been laid out once.
        let (Some(r), Some(m), Some(content), Some(panel)) =
            (inner, monitor, self.content_h, self.panel_h)
        else {
            return;
        };
        self.fitted = true;
        // Leave room for the title bar and the taskbar.
        let (max_w, max_h) = (m.x - 40.0, m.y - 120.0);
        let want_h = (content + panel + 2.0).min(max_h);
        let want_w = r.width().min(max_w);
        if (want_h - r.height()).abs() > 4.0 || want_w < r.width() {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(want_w, want_h)));
            if r.top() + want_h > m.y - 60.0 || r.left() + want_w > m.x {
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(20.0, 20.0)));
            }
        }
    }
}

impl eframe::App for Settings {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some([w, h]) = self.size {
            let _ = std::fs::create_dir_all(Config::folder());
            let _ = std::fs::write(size_file(), format!("{w} {h}"));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.fit_window(ui.ctx());
        // Don't lose a new password (or other changes) by closing the window.
        if ui.ctx().input(|i| i.viewport().close_requested()) && self.unsaved() && !self.asking_to_close {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.asking_to_close = true;
        }
        if let Some(rx) = &self.hello_rx {
            if let Ok(ok) = rx.try_recv() {
                self.hello_status = if ok {
                    HelloStatus::Available
                } else {
                    HelloStatus::Unavailable
                };
                self.hello_rx = None;
            } else {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(200));
            }
        }

        // Save and Preview stay at the bottom, whatever the window size.
        let panel = egui::Panel::bottom("actions")
            .frame(
                egui::Frame::side_top_panel(ui.style())
                    .inner_margin(egui::Margin::symmetric(24, 12)),
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                if self.asking_to_close {
                    ui.label(RichText::new("You have changes that aren't saved.").strong().color(Color32::from_rgb(230, 180, 90)));
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(RichText::new("Save and close").color(Color32::WHITE)).fill(Color32::from_rgb(70, 110, 210)).min_size(Vec2::new(0.0, 34.0))).clicked() {
                            match self.save() {
                                Ok(()) => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close),
                                Err(e) => {
                                    self.status = Some((e, true));
                                    self.asking_to_close = false;
                                }
                            }
                        }
                        if ui.add(egui::Button::new("Close without saving").min_size(Vec2::new(0.0, 34.0))).clicked() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if ui.add(egui::Button::new("Keep editing").min_size(Vec2::new(0.0, 34.0))).clicked() {
                            self.asking_to_close = false;
                        }
                    });
                    return;
                }
                ui.horizontal(|ui| {
                    let save = egui::Button::new(RichText::new("Save").color(Color32::WHITE))
                        .fill(Color32::from_rgb(70, 110, 210))
                        .min_size(Vec2::new(110.0, 34.0));
                    if ui.add(save).clicked() {
                        self.status = Some(match self.save() {
                            Ok(()) => ("Saved. Your password and settings are stored.".into(), false),
                            Err(e) => (e, true),
                        });
                    }
                    if ui
                        .add(
                            egui::Button::new("Preview lock screen").min_size(Vec2::new(0.0, 34.0)),
                        )
                        .on_hover_text(
                            "Opens the lock screen in a window without locking anything.",
                        )
                        .clicked()
                    {
                        platform::spawn_self("--preview");
                    }
                });
                if let Some((msg, err)) = &self.status {
                    ui.label(RichText::new(msg).color(if *err {
                        Color32::from_rgb(255, 120, 120)
                    } else {
                        Color32::from_rgb(120, 200, 140)
                    }));
                }
            });
        self.panel_h = Some(panel.response.rect.height());
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        let scroll = egui::ScrollArea::vertical()
            .auto_shrink(false)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible).show(ui, |ui| {
            egui::Frame::central_panel(ui.style()).inner_margin(24).show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                ui.heading(RichText::new("Show Lock").size(24.0));
                ui.label(RichText::new("Locks this PC without blanking your other screens.").color(Color32::GRAY));
                ui.add_space(12.0);

                section(ui, "Password", |ui| {
                    if self.config.has_password() {
                        ui.label(RichText::new("✔ A password is set.").strong().color(Color32::from_rgb(120, 200, 140)));
                        ui.label(RichText::new("For your safety it is never shown here, so these boxes start empty. Fill them in only to change it.").color(Color32::GRAY));
                    } else {
                        ui.label(RichText::new("Choose the password that unlocks the lock screen. It is separate from your Windows password.").color(Color32::GRAY));
                    }
                    let hint = if self.config.has_password() { "New password (leave empty to keep yours)" } else { "New password" };
                    password_field(ui, &mut self.new_password, hint);
                    password_field(ui, &mut self.confirm, "Type it again");
                    ui.label(RichText::new(format!("At least {MIN_PASSWORD_LEN} characters.")).small().color(Color32::GRAY));
                });

                section(ui, "Fingerprint", |ui| {
                    ui.checkbox(&mut self.config.windows_hello, "Also unlock with my fingerprint (Windows Hello)");
                    let (text, color) = match self.hello_status {
                        HelloStatus::Checking => ("Checking this PC…", Color32::GRAY),
                        HelloStatus::Available => ("Available: fingerprint, face or Windows PIN.", Color32::from_rgb(120, 200, 140)),
                        HelloStatus::Unavailable => ("Not set up on this PC (Windows Settings > Accounts > Sign-in options).", Color32::from_rgb(230, 180, 90)),
                    };
                    ui.label(RichText::new(text).small().color(color));
                });

                section(ui, "Main screen while locked", |ui| {
                    ui.radio_value(&mut self.config.background, Background::Blur, "The screen, blurred and live");
                    ui.radio_value(&mut self.config.background, Background::Still, "A blurred still picture (uses less power)");
                    ui.radio_value(&mut self.config.background, Background::Wallpaper, "Desktop wallpaper only");
                    ui.radio_value(&mut self.config.background, Background::Live, "The screen, live and not blurred (anyone can read it)");
                    ui.label(RichText::new("Your other screens keep showing what they were showing.").small().color(Color32::GRAY));
                });

                section(ui, "Walk-away lock", |ui| {
                self.away_ui(ui);
            });

            section(ui, "Lock shortcut", |ui| {
                    let hk = &mut self.config.hotkey;
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut hk.ctrl, "Ctrl");
                        ui.checkbox(&mut hk.alt, "Alt");
                        ui.checkbox(&mut hk.shift, "Shift");
                        ui.checkbox(&mut hk.win, "Win");
                        egui::ComboBox::from_id_salt("key").width(60.0).selected_text(hk.key.to_string()).show_ui(ui, |ui| {
                            for c in Hotkey::KEYS.chars() {
                                ui.selectable_value(&mut hk.key, c, c.to_string());
                            }
                        });
                    });
                    match hk.validate() {
                        Ok(()) => ui.label(RichText::new(format!("Press {} to lock.", hk.label())).small().color(Color32::GRAY)),
                        Err(e) => ui.label(RichText::new(e).small().color(Color32::from_rgb(255, 120, 120))),
                    };
                });

                section(ui, "Options", |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Hide the password box after");
                        ui.add(egui::DragValue::new(&mut self.config.prompt_timeout_secs).range(5..=600).suffix(" s"));
                    });
                    ui.checkbox(&mut self.startup, "Start Show Lock when I sign in to Windows");
                });

                section(ui, "Updates", |ui| self.update_ui(ui));

            });
        });
        self.content_h = Some(scroll.content_size.y);
        crate::preview::dev_screenshot(ui.ctx(), &mut self.frames);
    }
}

impl Settings {
    fn update_ui(&mut self, ui: &mut egui::Ui) {
        use crate::update;
        let grey = Color32::GRAY;
        let green = Color32::from_rgb(120, 200, 140);
        let red = Color32::from_rgb(255, 120, 120);
        // Pick up a finished check or download.
        let finished = match &self.update {
            Update::Checking(rx) => rx.try_recv().ok().map(|r| match r {
                Ok(Some(release)) => Update::Available(release),
                Ok(None) => Update::UpToDate,
                Err(e) => Update::Failed(e),
            }),
            Update::Installing(rx) => rx.try_recv().ok().map(|r| match r {
                Ok(()) => Update::Started,
                Err(e) => Update::Failed(e),
            }),
            _ => None,
        };
        if let Some(next) = finished {
            self.update = next;
        }
        if matches!(self.update, Update::Checking(_) | Update::Installing(_)) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }

        let version = if update::VERSION == "0.0.0" {
            "This is a test build (not a published version).".to_string()
        } else {
            format!("This is version {}.", update::VERSION)
        };
        ui.label(RichText::new(version).color(grey));
        let mut check = false;
        let mut install = None;
        match &self.update {
            Update::Idle => check = ui.button("Check for updates").clicked(),
            Update::Checking(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Checking GitHub…");
                });
            }
            Update::UpToDate => {
                ui.label(RichText::new("✔ You have the newest version.").color(green));
                check = ui.button("Check again").clicked();
            }
            Update::Available(release) => {
                ui.label(RichText::new(format!("Version {} is available.", release.version)).strong().color(Color32::from_rgb(120, 170, 255)));
                ui.label(RichText::new("Installing closes Show Lock for a few seconds, then starts the new version. Your password and settings are kept.").small().color(grey));
                if ui.add(egui::Button::new(RichText::new(format!("Install version {}", release.version)).color(Color32::WHITE)).fill(Color32::from_rgb(70, 110, 210))).clicked() {
                    install = Some(release.clone());
                }
            }
            Update::Installing(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Downloading the new version…");
                });
            }
            Update::Started => {
                ui.label(RichText::new("Installing… Show Lock closes and starts again by itself.").color(green));
            }
            Update::Failed(e) => {
                ui.label(RichText::new(e).color(red));
                check = ui.button("Try again").clicked();
            }
        }
        if check {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(update::check());
            });
            self.update = Update::Checking(rx);
        }
        if let Some(release) = install {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(update::install(&release));
            });
            self.update = Update::Installing(rx);
        }
    }

    fn away_ui(&mut self, ui: &mut egui::Ui) {
        let grey = Color32::GRAY;
        ui.checkbox(&mut self.config.away_lock, "Lock when I walk away (uses the camera)");
        ui.horizontal(|ui| {
            ui.label("After nobody is seen, and no key or mouse is used, for");
            ui.add(egui::DragValue::new(&mut self.config.away_lock_secs).range(10..=600).suffix(" s"));
        });
        ui.label(RichText::new("About once a second the camera picture is checked for a person on the NPU, then thrown away. Nothing is saved or sent. The camera light stays on while it's watching. If it can't tell (camera covered, dark or busy), it never locks. It only ever locks, never unlocks.").small().color(grey));

        // The live line, from the tray app's watcher.
        if self.away_read.is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(500)) {
            self.away = platform::away_status();
            self.away_read = Some(std::time::Instant::now());
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        let saved_on = Config::load().away_lock;
        let (text, color) = match &self.away {
            Some(st @ crate::away::Status::SeeYou) => (st.text(), Color32::from_rgb(120, 200, 140)),
            Some(st @ crate::away::Status::CantSeeYou(_)) => (st.text(), Color32::from_rgb(120, 170, 255)),
            Some(st @ crate::away::Status::Starting(_)) => (st.text(), grey),
            Some(st) => (st.text(), Color32::from_rgb(230, 180, 90)),
            None if !cfg!(windows) => ("Only works on Windows.".into(), grey),
            None if saved_on => ("Not watching right now (Show Lock isn't running in the tray, or the screen is locked).".into(), grey),
            None if self.config.away_lock => ("Click Save to start watching.".into(), grey),
            None => ("Off.".into(), grey),
        };
        ui.label(RichText::new(text).color(color));
        if self.config.away_lock {
            let model = self.config.away_model_path();
            if !model.exists() {
                ui.label(RichText::new("The first time, Show Lock fetches the person-finding model (about 36 MB) by itself. It also needs AMD's Ryzen AI Software 1.9, which is already on your laptop.").small().color(grey));
            }
        }
    }
}

fn section(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::group(ui.style())
        .inner_margin(12)
        .corner_radius(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).strong().size(15.0));
            add(ui);
        });
}

fn password_field(ui: &mut egui::Ui, value: &mut String, hint: &str) {
    ui.add(
        egui::TextEdit::singleline(value)
            .password(true)
            .hint_text(hint)
            .margin(egui::Margin::symmetric(8, 6))
            .desired_width(f32::INFINITY),
    );
}
