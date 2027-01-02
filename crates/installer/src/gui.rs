use crate::backend::{self, InstallMode, InstallRequest, PostInstallInfo};
use crate::detect::{
    self, DetectedDmmLauncher, DmmLauncherKind, Target, default_external_dir, detect_dmm_launchers,
    detect_install_dir, detect_target_from_path,
};
use crate::i18n::{self, LOCALES, tr, tr_fmt};
use crate::source::{self, ReleaseInfo};
use crate::theme_setup;
use eframe::egui;
use egui_material3::{
    MaterialButton, MaterialCheckbox, MaterialDialog, MaterialProgress, MaterialRadio,
    scrim::Transition, theme,
};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SourceChoice {
    Online,
    Offline,
}

#[derive(Clone, Copy)]
struct InstallerPalette {
    background: egui::Color32,
    surface_container_low: egui::Color32,
    surface_container: egui::Color32,
    surface_high: egui::Color32,
    outline: egui::Color32,
    outline_variant: egui::Color32,
    on_surface: egui::Color32,
    on_surface_variant: egui::Color32,
    error: egui::Color32,
    primary: egui::Color32,
    hint: egui::Color32,
}

impl InstallerPalette {
    fn current() -> Self {
        let background = theme::get_global_color("surfaceContainerLowest");
        let surface_container_low = theme::get_global_color("surfaceContainerLow");
        let surface_container = theme::get_global_color("surfaceContainer");
        let surface_high = theme::get_global_color("surfaceContainerHigh");
        let outline = theme::get_global_color("outline");
        let outline_variant = theme::get_global_color("outlineVariant");
        let on_surface = theme::get_global_color("onSurface");
        let on_surface_variant = theme::get_global_color("onSurfaceVariant");
        let error = theme::get_global_color("error");
        let primary = theme::get_global_color("primary");
        let hint = egui::Color32::from_rgba_unmultiplied(
            on_surface_variant.r(),
            on_surface_variant.g(),
            on_surface_variant.b(),
            165,
        );

        Self {
            background,
            surface_container_low,
            surface_container,
            surface_high,
            outline,
            outline_variant,
            on_surface,
            on_surface_variant,
            error,
            primary,
            hint,
        }
    }
}

fn path_field_row(
    ui: &mut egui::Ui,
    value: &mut String,
    hint: Option<&str>,
    enabled: bool,
    palette: InstallerPalette,
    browse: impl FnOnce(&str) -> Option<PathBuf>,
) -> Option<PathBuf> {
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        let input_width = (ui.available_width() - 108.0).max(120.0);
        egui::Frame::new()
            .fill(if enabled {
                palette.background
            } else {
                palette.surface_container_low
            })
            .stroke(egui::Stroke::new(
                1.0_f32,
                if enabled {
                    palette.outline
                } else {
                    palette.outline_variant
                },
            ))
            .corner_radius(8.0)
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                let text_edit = egui::TextEdit::singleline(value)
                    .frame(false)
                    .text_color(if enabled {
                        palette.on_surface
                    } else {
                        palette.on_surface_variant
                    })
                    .desired_width(input_width);
                let text_edit = if let Some(hint) = hint {
                    text_edit.hint_text(egui::RichText::new(hint).color(palette.hint))
                } else {
                    text_edit
                };
                ui.add_enabled(enabled, text_edit);
            });
        ui.add_space(6.0);
        if ui
            .add_enabled(enabled, MaterialButton::outlined(tr("label.browse")))
            .clicked()
        {
            picked = browse(value);
        }
    });

    if let Some(path) = picked {
        *value = path.to_string_lossy().into_owned();
        Some(path)
    } else {
        None
    }
}

fn should_configure_launch(target: Target, requested_for_dmm: bool) -> bool {
    target != Target::DmmJp || requested_for_dmm
}

#[derive(Clone, Debug)]
enum ReleaseStatus {
    Checking,
    Latest(String),
    Error(String),
}

enum WorkerEvent {
    ReleaseChecked(Result<ReleaseInfo, String>),
    InstallDone(Result<backend::InstallReport, String>),
    UninstallDone(Result<(), String>),
    VerifyDone(Result<backend::VerificationReport, String>),
}

#[derive(Clone)]
struct PendingOfflineConfirm {
    embedded: String,
    online: ReleaseInfo,
}

pub fn run() -> Result<(), eframe::Error> {
    let icon = load_window_icon();
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([700.0, 760.0])
        .with_resizable(false)
        .with_maximize_button(false)
        .with_title(tr("app.title"));
    if let Some(icon_data) = icon {
        viewport = viewport.with_icon(icon_data);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "MateChimi Installer",
        options,
        Box::new(|cc| {
            theme_setup::init_matechimi_theme(&cc.egui_ctx);
            Ok(Box::new(InstallerApp::new(cc)))
        }),
    )
}

fn load_window_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../../../assets/icon.png");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

struct InstallerApp {
    target: Target,
    mode: InstallMode,
    game_dir: String,
    external_dir: String,
    use_custom_external: bool,
    source_choice: SourceChoice,
    configure_launch: bool,
    remove_data_on_uninstall: bool,

    detected_dmm_launchers: Vec<DetectedDmmLauncher>,
    custom_dmm_launcher: String,
    pending_dmm_choice: bool,
    selected_dmm_launchers: Vec<DetectedDmmLauncher>,

    latest_release: Option<ReleaseInfo>,
    release_status: ReleaseStatus,
    busy: bool,
    status_message: String,
    status_is_error: bool,

    pending_offline_confirm: Option<PendingOfflineConfirm>,
    post_install_dialog: Option<PostInstallInfo>,
    verification_issues: Option<Vec<String>>,
    copied_feedback: bool,

    logo_texture: Option<egui::TextureHandle>,
    tx: Sender<WorkerEvent>,
    rx: Receiver<WorkerEvent>,
}

impl InstallerApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let (tx, rx) = channel();
        let target = Target::ALL
            .iter()
            .copied()
            .find(|t| detect_install_dir(*t).is_some())
            .unwrap_or(Target::SteamJp);
        let game_dir = detect_install_dir(target)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let external_dir = default_external_dir(target).to_string_lossy().into_owned();
        let detected_dmm_launchers = detect_dmm_launchers();
        let logo_texture = load_logo_texture(&cc.egui_ctx);

        let tx_rel = tx.clone();
        std::thread::spawn(move || {
            let _ = tx_rel.send(WorkerEvent::ReleaseChecked(source::fetch_latest_release()));
        });

        Self {
            target,
            mode: InstallMode::default_for(target),
            game_dir,
            external_dir,
            use_custom_external: false,
            source_choice: SourceChoice::Online,
            configure_launch: true,
            remove_data_on_uninstall: false,
            selected_dmm_launchers: detected_dmm_launchers.clone(),
            custom_dmm_launcher: String::new(),
            detected_dmm_launchers,
            pending_dmm_choice: false,
            latest_release: None,
            release_status: ReleaseStatus::Checking,
            busy: false,
            status_message: String::new(),
            status_is_error: false,
            pending_offline_confirm: None,
            post_install_dialog: None,
            verification_issues: None,
            copied_feedback: false,
            logo_texture,
            tx,
            rx,
        }
    }

    fn select_target(&mut self, target: Target) {
        if self.target == target {
            return;
        }
        self.target = target;
        self.mode = InstallMode::default_for(target);
        self.game_dir = detect_install_dir(target)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !self.use_custom_external {
            self.external_dir = default_external_dir(target).to_string_lossy().into_owned();
        }
    }

    fn poll_worker(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                WorkerEvent::ReleaseChecked(Ok(rel)) => {
                    self.release_status = ReleaseStatus::Latest(rel.tag_name.clone());
                    self.latest_release = Some(rel);
                }
                WorkerEvent::ReleaseChecked(Err(err)) => {
                    self.release_status = ReleaseStatus::Error(err);
                    if source::embedded_version().is_some() {
                        self.source_choice = SourceChoice::Offline;
                    }
                }
                WorkerEvent::InstallDone(Ok(report)) => {
                    self.busy = false;
                    self.status_is_error = false;
                    let mut msg = tr("msg.install_ok");
                    if !report.legacy_cleaned.is_empty() {
                        msg.push(' ');
                        msg.push_str(&tr("msg.legacy_cleaned"));
                    }
                    self.status_message = msg;
                    if !matches!(report.post_install, PostInstallInfo::None) {
                        self.post_install_dialog = Some(report.post_install);
                        self.copied_feedback = false;
                    }
                }
                WorkerEvent::InstallDone(Err(err)) => {
                    self.busy = false;
                    self.status_is_error = true;
                    self.status_message = err;
                }
                WorkerEvent::UninstallDone(Ok(())) => {
                    self.busy = false;
                    self.status_is_error = false;
                    self.status_message = tr("msg.uninstall_ok");
                }
                WorkerEvent::UninstallDone(Err(err)) => {
                    self.busy = false;
                    self.status_is_error = true;
                    self.status_message = err;
                }
                WorkerEvent::VerifyDone(Ok(report)) => {
                    self.busy = false;
                    self.status_is_error = !report.is_valid();
                    self.status_message = if report.is_valid() {
                        tr("msg.verify_ok")
                    } else {
                        self.verification_issues = Some(report.issues);
                        tr("msg.verify_failed")
                    };
                }
                WorkerEvent::VerifyDone(Err(err)) => {
                    self.busy = false;
                    self.status_is_error = true;
                    self.status_message = err;
                }
            }
        }
    }

    fn dmm_launchers_for_install(&self) -> Vec<DetectedDmmLauncher> {
        let custom = self.custom_dmm_launcher.trim();
        if !custom.is_empty() {
            let kind = if PathBuf::from(custom).file_name().is_some_and(|name| {
                name.to_string_lossy()
                    .to_ascii_lowercase()
                    .contains("fastlauncher")
            }) {
                DmmLauncherKind::FastLauncher
            } else {
                DmmLauncherKind::GamePlayer
            };
            return vec![DetectedDmmLauncher {
                kind,
                exe_path: PathBuf::from(custom),
            }];
        }
        self.selected_dmm_launchers.clone()
    }

    fn begin_install(&mut self) {
        if self.game_dir.trim().is_empty() {
            self.status_is_error = true;
            self.status_message = tr("msg.no_game_dir");
            return;
        }
        if detect::is_any_game_running() {
            self.status_is_error = true;
            self.status_message = tr("msg.game_running");
            return;
        }

        // Only prompt for offline install if embedded version is strictly older than online.
        if self.source_choice == SourceChoice::Offline {
            if let (Some(emb), Some(online)) =
                (source::embedded_version(), self.latest_release.clone())
            {
                if source::is_embedded_older(emb, &online.tag_name) {
                    self.pending_offline_confirm = Some(PendingOfflineConfirm {
                        embedded: emb.to_owned(),
                        online,
                    });
                    return;
                }
            }
        }

        // If DMM has both Game Player and Fast Launcher installed, ask user which to configure.
        if self.target == Target::DmmJp
            && self.custom_dmm_launcher.trim().is_empty()
            && self.detected_dmm_launchers.len() > 1
            && self.configure_launch
        {
            self.pending_dmm_choice = true;
            return;
        }

        self.spawn_install(self.dmm_launchers_for_install(), self.source_choice);
    }

    fn spawn_install(&mut self, launchers: Vec<DetectedDmmLauncher>, source_choice: SourceChoice) {
        self.busy = true;
        self.status_is_error = false;
        self.status_message = tr("status.installing");

        let target = self.target;
        let mode = self.mode;
        let game_dir = PathBuf::from(self.game_dir.trim());
        let external_dir = PathBuf::from(self.external_dir.trim());
        let configure_launch = should_configure_launch(self.target, self.configure_launch);
        let latest_release = self.latest_release.clone();
        let tx = self.tx.clone();

        std::thread::spawn(move || {
            let result = (|| -> Result<backend::InstallReport, String> {
                let dll_bytes = match source_choice {
                    SourceChoice::Online => {
                        let rel = match latest_release {
                            Some(r) => r,
                            None => source::fetch_latest_release()?,
                        };
                        source::download_hachimi_dll(&rel)?
                    }
                    SourceChoice::Offline => source::load_embedded_dll()?,
                };

                let req = InstallRequest {
                    target,
                    mode,
                    game_dir,
                    external_dir,
                    hachimi_dll: &dll_bytes,
                    selected_dmm_launchers: launchers,
                    custom_target_file: None,
                    configure_launch,
                };
                backend::execute_install(&req)
            })();
            let _ = tx.send(WorkerEvent::InstallDone(result));
        });
    }

    fn spawn_uninstall(&mut self) {
        if self.game_dir.trim().is_empty() {
            self.status_is_error = true;
            self.status_message = tr("msg.no_game_dir");
            return;
        }
        self.busy = true;
        self.status_is_error = false;
        self.status_message = tr("status.uninstalling");

        let target = self.target;
        let mode = self.mode;
        let game_dir = PathBuf::from(self.game_dir.trim());
        let external_dir = PathBuf::from(self.external_dir.trim());
        let remove_data = self.remove_data_on_uninstall;
        let tx = self.tx.clone();

        std::thread::spawn(move || {
            let res =
                backend::execute_uninstall(target, mode, &game_dir, &external_dir, remove_data);
            let _ = tx.send(WorkerEvent::UninstallDone(res));
        });
    }

    fn spawn_verify(&mut self) {
        if self.game_dir.trim().is_empty() {
            self.status_is_error = true;
            self.status_message = tr("msg.no_game_dir");
            return;
        }
        self.busy = true;
        self.status_is_error = false;
        self.status_message = tr("status.verifying");

        let target = self.target;
        let mode = self.mode;
        let game_dir = PathBuf::from(self.game_dir.trim());
        let external_dir = PathBuf::from(self.external_dir.trim());
        let expected_version = self
            .latest_release
            .as_ref()
            .map(|release| release.tag_name.clone())
            .or_else(|| source::embedded_version().map(str::to_owned));
        let tx = self.tx.clone();

        std::thread::spawn(move || {
            let result = backend::verify_install(
                target,
                mode,
                &game_dir,
                &external_dir,
                expected_version.as_deref(),
            );
            let _ = tx.send(WorkerEvent::VerifyDone(result));
        });
    }
}

impl eframe::App for InstallerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_worker();
        let content_opacity =
            Transition::EMPHASIZED.animate(ctx, egui::Id::new("installer_content_entrance"), true);

        let palette = InstallerPalette::current();
        let InstallerPalette {
            background,
            surface_container_low,
            surface_container,
            surface_high,
            outline_variant,
            on_surface,
            on_surface_variant,
            error: error_color,
            primary: primary_color,
            ..
        } = palette;

        // M3 Bottom Action Bar (top hairline divider only, no 4-sided box stroke)
        egui::TopBottomPanel::bottom("action_bar")
            .frame(
                egui::Frame::new()
                    .fill(surface_container_low)
                    .inner_margin(egui::Margin::symmetric(18, 10)),
            )
            .show_separator_line(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if self.busy {
                        ui.add(
                            MaterialProgress::circular()
                                .size(egui::vec2(18.0, 18.0))
                                .indeterminate(true),
                        );
                        ui.add_space(8.0);
                    }
                    if !self.status_message.is_empty() {
                        let color = if self.status_is_error {
                            error_color
                        } else {
                            primary_color
                        };
                        ui.colored_label(color, &self.status_message);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let can_act = !self.busy;
                        if ui
                            .add_enabled(can_act, MaterialButton::filled(tr("nav.install")))
                            .clicked()
                        {
                            self.begin_install();
                        }
                        ui.add_space(8.0);
                        if ui
                            .add_enabled(can_act, MaterialButton::filled_tonal(tr("nav.uninstall")))
                            .clicked()
                        {
                            self.spawn_uninstall();
                        }
                        ui.add_space(8.0);
                        if ui
                            .add_enabled(can_act, MaterialButton::outlined(tr("nav.verify")))
                            .clicked()
                        {
                            self.spawn_verify();
                        }
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(background)
                    .inner_margin(egui::Margin::symmetric(18, 14)),
            )
            .show(ctx, |ui| {
                ui.multiply_opacity(content_opacity);
                if self.busy {
                    ui.disable();
                }

                ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("installer_main_content")
                        .max_width(680.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            // M3 Top Header Row
                            ui.horizontal(|ui| {
                                if let Some(tex) = &self.logo_texture {
                                    ui.add(
                                        egui::Image::new(tex)
                                            .fit_to_exact_size(egui::vec2(38.0, 38.0)),
                                    );
                                }
                                ui.add_space(8.0);
                                ui.vertical(|ui| {
                                    ui.label(
                                        egui::RichText::new(tr("app.title"))
                                            .size(19.0)
                                            .strong()
                                            .color(on_surface),
                                    );
                                    ui.label(
                                        egui::RichText::new(tr("app.subtitle"))
                                            .size(11.5)
                                            .color(on_surface_variant),
                                    );
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let current = i18n::current_locale();
                                        let label = LOCALES
                                            .iter()
                                            .find(|l| l.code == current)
                                            .map(|l| l.label)
                                            .unwrap_or("English");
                                        let visuals = ui.visuals_mut();
                                        visuals.widgets.inactive.weak_bg_fill = surface_container;
                                        visuals.widgets.inactive.bg_fill = surface_container;
                                        visuals.widgets.inactive.bg_stroke =
                                            egui::Stroke::new(1.0_f32, outline_variant);
                                        visuals.widgets.inactive.fg_stroke =
                                            egui::Stroke::new(1.0_f32, on_surface);
                                        visuals.widgets.hovered.weak_bg_fill = surface_high;
                                        visuals.widgets.hovered.bg_fill = surface_high;
                                        visuals.widgets.hovered.fg_stroke =
                                            egui::Stroke::new(1.0_f32, on_surface);
                                        egui::ComboBox::from_id_salt("locale_picker")
                                            .selected_text(
                                                egui::RichText::new(label).color(on_surface),
                                            )
                                            .show_ui(ui, |ui| {
                                                for loc in LOCALES {
                                                    if ui
                                                        .selectable_label(
                                                            current == loc.code,
                                                            loc.label,
                                                        )
                                                        .clicked()
                                                    {
                                                        i18n::set_locale(loc.code);
                                                    }
                                                }
                                            });
                                    },
                                );
                            });

                            ui.add_space(12.0);

                            // M3 Filled Card (12dp medium shape token): Client & Paths
                            egui::Frame::new()
                                .fill(surface_container)
                                .corner_radius(12.0)
                                .inner_margin(egui::Margin::same(14))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        egui::RichText::new(tr("label.target"))
                                            .size(14.0)
                                            .strong()
                                            .color(on_surface),
                                    );
                                    ui.add_space(8.0);

                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                                        for t in Target::ALL {
                                            let name = match t {
                                                Target::DmmJp => "DMM (JP)",
                                                Target::SteamJp => "Steam (JP)",
                                                Target::SteamGlobal => "Steam (Global)",
                                                Target::KomoeTw => "KOMOE (TW)",
                                            };
                                            let btn = if self.target == *t {
                                                MaterialButton::filled(name)
                                            } else {
                                                MaterialButton::outlined(name)
                                            };
                                            if ui.add(btn).clicked() {
                                                self.select_target(*t);
                                            }
                                        }
                                    });

                                    ui.add_space(10.0);
                                    ui.label(
                                        egui::RichText::new(tr("label.game_dir"))
                                            .size(12.0)
                                            .color(on_surface_variant),
                                    );
                                    ui.add_space(3.0);
                                    if let Some(picked) = path_field_row(
                                        ui,
                                        &mut self.game_dir,
                                        Some("C:\\Games\\HonseGame"),
                                        true,
                                        palette,
                                        |path| pick_folder(Some(path)),
                                    ) {
                                        if let Some(detected) = detect_target_from_path(&picked) {
                                            self.target = detected;
                                            self.mode = InstallMode::default_for(detected);
                                        }
                                    }

                                    if self.target == Target::DmmJp {
                                        ui.add_space(10.0);
                                        ui.label(
                                            egui::RichText::new(tr("label.dmm_launcher"))
                                                .size(12.0)
                                                .color(on_surface_variant),
                                        );
                                        ui.add_space(3.0);
                                        path_field_row(
                                            ui,
                                            &mut self.custom_dmm_launcher,
                                            Some("DMMGamePlayer.exe or DMMGamePlayerFastLauncher.exe"),
                                            true,
                                            palette,
                                            |path| pick_executable(Some(path)),
                                        );
                                        ui.label(
                                            egui::RichText::new(tr("label.dmm_launcher_hint"))
                                                .size(11.0)
                                                .color(on_surface_variant),
                                        );
                                    }

                                    if !self.target.is_proxy() {
                                        ui.add_space(10.0);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new(tr("label.external_dir"))
                                                    .size(12.0)
                                                    .color(on_surface_variant),
                                            );
                                            ui.add_space(8.0);
                                            if ui
                                                .add(MaterialCheckbox::new(
                                                    &mut self.use_custom_external,
                                                    tr("label.custom"),
                                                ))
                                                .changed()
                                                && !self.use_custom_external
                                            {
                                                self.external_dir = default_external_dir(self.target)
                                                    .to_string_lossy()
                                                    .into_owned();
                                            }
                                        });
                                        ui.add_space(3.0);
                                        path_field_row(
                                            ui,
                                            &mut self.external_dir,
                                            None,
                                            self.use_custom_external,
                                            palette,
                                            |path| pick_folder(Some(path)),
                                        );
                                    }
                                });

                            ui.add_space(10.0);

                            // M3 Outlined Card (12dp medium shape token): Install Mode & Source
                            egui::Frame::new()
                                .fill(surface_container_low)
                                .stroke(egui::Stroke::new(1.0_f32, outline_variant))
                                .corner_radius(12.0)
                                .inner_margin(egui::Margin::same(14))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        egui::RichText::new(tr("label.mode"))
                                            .size(14.0)
                                            .strong()
                                            .color(on_surface),
                                    );
                                    ui.add_space(4.0);

                                    let mut mode_opt = Some(self.mode);
                                    match self.target {
                                        Target::SteamGlobal | Target::KomoeTw => {
                                            ui.add(MaterialRadio::new(
                                                &mut mode_opt,
                                                InstallMode::Proxy,
                                                tr("mode.proxy"),
                                            ));
                                        }
                                        Target::SteamJp => {
                                            ui.add(MaterialRadio::new(
                                                &mut mode_opt,
                                                InstallMode::Runtime,
                                                tr("mode.runtime"),
                                            ));
                                        }
                                        Target::DmmJp => {
                                            ui.add(MaterialRadio::new(
                                                &mut mode_opt,
                                                InstallMode::Runtime,
                                                tr("mode.runtime"),
                                            ));
                                            ui.add(MaterialRadio::new(
                                                &mut mode_opt,
                                                InstallMode::Static,
                                                tr("mode.static"),
                                            ));
                                        }
                                    }
                                    if let Some(m) = mode_opt {
                                        self.mode = m;
                                    }

                                    ui.add_space(6.0);
                                    ui.separator();
                                    ui.add_space(6.0);

                                    let mut src_opt = Some(self.source_choice);
                                    let has_offline = source::embedded_version().is_some();
                                    ui.columns(2, |cols| {
                                        cols[0].add(MaterialRadio::new(
                                            &mut src_opt,
                                            SourceChoice::Online,
                                            tr("source.online"),
                                        ));
                                        cols[1].add_enabled(
                                            has_offline,
                                            MaterialRadio::new(
                                                &mut src_opt,
                                                SourceChoice::Offline,
                                                tr("source.offline"),
                                            ),
                                        );
                                    });
                                    if let Some(s) = src_opt {
                                        if s != SourceChoice::Offline || has_offline {
                                            self.source_choice = s;
                                        }
                                    }

                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        let release_text = match &self.release_status {
                                            ReleaseStatus::Checking => {
                                                tr("status.checking_release")
                                            }
                                            ReleaseStatus::Latest(v) => {
                                                tr_fmt("status.latest_release", &[("version", v)])
                                            }
                                            ReleaseStatus::Error(err) => {
                                                tr_fmt("status.offline_error", &[("error", err)])
                                            }
                                        };
                                        ui.label(
                                            egui::RichText::new(release_text)
                                                .size(12.0)
                                                .color(on_surface_variant),
                                        );
                                        if let Some(emb) = source::embedded_version() {
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "  •  {}",
                                                    tr_fmt("label.embedded", &[("version", emb)])
                                                ))
                                                .size(12.0)
                                                .color(on_surface_variant),
                                            );
                                        }
                                    });

                                    ui.add_space(6.0);
                                    if self.target == Target::DmmJp {
                                        ui.add(MaterialCheckbox::new(
                                            &mut self.configure_launch,
                                            tr("label.configure_launch"),
                                        ));
                                    }
                                    ui.add(MaterialCheckbox::new(
                                        &mut self.remove_data_on_uninstall,
                                        tr("label.remove_data"),
                                    ));
                                });
                        });
                });
            });

        // Dialog: Offline version is strictly older than online
        if let Some(pending) = self.pending_offline_confirm.clone() {
            let mut open = true;
            let confirmed = std::cell::Cell::new(false);
            let cancelled = std::cell::Cell::new(false);
            let body = tr_fmt(
                "offline.older_body",
                &[
                    ("embedded", &pending.embedded),
                    ("online", &pending.online.tag_name),
                ],
            );
            let resp =
                MaterialDialog::new("offline_older_dialog", tr("offline.older_title"), &mut open)
                    .min_width(340.0)
                    .max_width(440.0)
                    .dismiss_on_escape(true)
                    .content(|ui, _open| {
                        ui.label(&body);
                    })
                    .text_action(tr("label.cancel"), || {
                        cancelled.set(true);
                    })
                    .filled_action(tr("label.continue"), || {
                        confirmed.set(true);
                    })
                    .show(ctx);

            if confirmed.get() {
                self.pending_offline_confirm = None;
                if self.target == Target::DmmJp
                    && self.custom_dmm_launcher.trim().is_empty()
                    && self.detected_dmm_launchers.len() > 1
                    && self.configure_launch
                {
                    self.pending_dmm_choice = true;
                } else {
                    self.spawn_install(self.dmm_launchers_for_install(), SourceChoice::Offline);
                }
            } else if cancelled.get() || !open || resp.closed() {
                self.pending_offline_confirm = None;
            }
        }

        // Dialog: Multiple DMM launchers detected
        if self.pending_dmm_choice {
            let mut open = true;
            let choice = std::cell::Cell::new(None::<u8>);
            let resp = MaterialDialog::new(
                "dmm_multi_launcher_dialog",
                tr("dmm.multi_launcher_title"),
                &mut open,
            )
            .min_width(360.0)
            .max_width(480.0)
            .dismiss_on_escape(true)
            .content(|ui, _open| {
                ui.label(tr("dmm.multi_launcher_body"));
            })
            .text_action(tr("dmm.option_gp"), || {
                choice.set(Some(1));
            })
            .filled_tonal_action(tr("dmm.option_fl"), || {
                choice.set(Some(2));
            })
            .filled_action(tr("dmm.option_both"), || {
                choice.set(Some(3));
            })
            .show(ctx);

            if let Some(c) = choice.get() {
                self.pending_dmm_choice = false;
                let picked = match c {
                    1 => self
                        .detected_dmm_launchers
                        .iter()
                        .filter(|l| l.kind == DmmLauncherKind::GamePlayer)
                        .cloned()
                        .collect(),
                    2 => self
                        .detected_dmm_launchers
                        .iter()
                        .filter(|l| l.kind == DmmLauncherKind::FastLauncher)
                        .cloned()
                        .collect(),
                    _ => self.detected_dmm_launchers.clone(),
                };
                self.spawn_install(picked, self.source_choice);
            } else if !open || resp.closed() {
                self.pending_dmm_choice = false;
            }
        }

        // Dialog: Post-install launch instructions / shortcut summary
        if let Some(info) = self.post_install_dialog.clone() {
            let dialog_title = match &info {
                PostInstallInfo::SteamLaunchOption { .. } => tr("post.steam_title"),
                PostInstallInfo::DmmWindowsShortcut { .. } => tr("app.title"),
                PostInstallInfo::DmmWineGuide { .. } => tr("post.dmm_wine_title"),
                PostInstallInfo::DmmSetupRequired => tr("dmm.setup_required_title"),
                PostInstallInfo::None => tr("app.title"),
            };
            let mut open = true;
            let close_clicked = std::cell::Cell::new(false);
            let copied_now = std::cell::Cell::new(false);
            let copied_feedback = self.copied_feedback;
            let copy_cmd = match &info {
                PostInstallInfo::SteamLaunchOption { command, .. } => Some(command.clone()),
                PostInstallInfo::DmmWineGuide { guides } => {
                    guides.first().map(|guide| guide.command.clone())
                }
                _ => None,
            };

            let mut dialog = MaterialDialog::new("post_install_dialog", dialog_title, &mut open)
                .min_width(360.0)
                .max_width(480.0)
                .dismiss_on_escape(true)
                .content(|ui, _open| match &info {
                    PostInstallInfo::SteamLaunchOption { applied, command } => {
                        if *applied {
                            ui.label(tr("post.steam_applied"));
                        } else {
                            ui.label(tr("post.steam_manual"));
                        }
                        ui.add_space(6.0);
                        ui.monospace(command);
                    }
                    PostInstallInfo::DmmWindowsShortcut { shortcuts } => {
                        ui.label(tr("post.dmm_shortcut_ok"));
                        for s in shortcuts {
                            ui.small(s.display().to_string());
                        }
                    }
                    PostInstallInfo::DmmWineGuide { guides } => {
                        ui.label(tr("post.dmm_wine_body"));
                        for guide in guides {
                            ui.add_space(6.0);
                            ui.strong(&guide.title);
                            ui.monospace(&guide.command);
                            let path_str = guide.wrapper_path.display().to_string();
                            ui.small(tr_fmt("label.wrapper", &[("path", &path_str)]));
                        }
                    }
                    PostInstallInfo::DmmSetupRequired => {
                        ui.label(tr("dmm.setup_required_body"));
                    }
                    PostInstallInfo::None => {}
                });

            if let Some(ref cmd) = copy_cmd {
                let copy_lbl = if copied_feedback {
                    tr("label.copied")
                } else {
                    tr("label.copy")
                };
                dialog = dialog.filled_tonal_action(copy_lbl, || {
                    ctx.copy_text(cmd.clone());
                    copied_now.set(true);
                });
            }

            let resp = dialog
                .filled_action(tr("label.close"), || {
                    close_clicked.set(true);
                })
                .show(ctx);

            if copied_now.get() {
                self.copied_feedback = true;
            }
            if close_clicked.get() || !open || resp.closed() {
                self.post_install_dialog = None;
            }
        }

        if let Some(issues) = self.verification_issues.clone() {
            let mut open = true;
            let close_clicked = std::cell::Cell::new(false);
            let error_color = theme::get_global_color("error");
            let on_surface = theme::get_global_color("onSurface");
            let surface_container_low = theme::get_global_color("surfaceContainerLow");
            let outline_variant = theme::get_global_color("outlineVariant");
            let mut dialog = MaterialDialog::new(
                "verification_issues_dialog",
                tr("msg.verify_failed"),
                &mut open,
            )
            .min_width(440.0)
            .max_width(600.0)
            .content_padding([24.0, 24.0, 0.0, 8.0])
            .actions_padding([24.0, 24.0, 0.0, 16.0])
            .dismiss_on_escape(true);
            if issues.len() > 4 {
                dialog = dialog.max_height(460.0).scrollable(true);
            }
            let resp = dialog
                .content(|ui, _open| {
                    egui::Frame::new()
                        .fill(surface_container_low)
                        .stroke(egui::Stroke::new(1.0_f32, outline_variant))
                        .corner_radius(12.0)
                        .inner_margin(egui::Margin::same(12))
                        .show(ui, |ui| {
                            for (index, issue) in issues.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new("•").strong().color(error_color));
                                    ui.vertical(|ui| {
                                        if let Some(path) = issue.strip_prefix("Missing ") {
                                            ui.label(
                                                egui::RichText::new(tr("msg.missing_file"))
                                                    .strong()
                                                    .color(error_color),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(path)
                                                        .monospace()
                                                        .color(on_surface),
                                                )
                                                .wrap()
                                                .selectable(true),
                                            );
                                        } else {
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(issue).color(on_surface),
                                                )
                                                .wrap()
                                                .selectable(true),
                                            );
                                        }
                                    });
                                });
                                if index + 1 < issues.len() {
                                    ui.add_space(8.0);
                                }
                            }
                        });
                    ui.add_space(8.0);
                    ui.label(tr("msg.repair_hint"));
                })
                .filled_action(tr("label.close"), || {
                    close_clicked.set(true);
                })
                .show(ctx);
            if close_clicked.get() || !open || resp.closed() {
                self.verification_issues = None;
            }
        }
    }
}

fn load_logo_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let bytes = include_bytes!("../../../assets/icon.png");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture("matechimi_logo", color, egui::TextureOptions::LINEAR))
}

#[cfg(target_os = "windows")]
fn pick_folder(initial: Option<&str>) -> Option<PathBuf> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree,
    };
    use windows::Win32::UI::Shell::{
        FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName,
        SIGDN_FILESYSPATH,
    };
    use windows::core::HSTRING;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        if let Ok(opts) = dialog.GetOptions() {
            let _ = dialog.SetOptions(opts | FOS_PICKFOLDERS);
        }
        if let Some(init) = initial.filter(|s| !s.trim().is_empty() && PathBuf::from(s).is_dir()) {
            if let Ok(item) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(init), None)
            {
                let _ = dialog.SetFolder(&item);
            }
        }
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        let path_pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = path_pwstr.to_string();
        CoTaskMemFree(Some(path_pwstr.0.cast()));
        Some(PathBuf::from(s.ok()?))
    }
}

#[cfg(not(target_os = "windows"))]
fn pick_folder(_initial: Option<&str>) -> Option<PathBuf> {
    None
}

#[cfg(target_os = "windows")]
fn pick_executable(initial: Option<&str>) -> Option<PathBuf> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
    };
    use windows::core::HSTRING;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        if let Some(init) = initial.filter(|s| !s.trim().is_empty()) {
            let initial_path = PathBuf::from(init);
            let folder = if initial_path.is_dir() {
                Some(initial_path)
            } else {
                initial_path.parent().map(PathBuf::from)
            };
            if let Some(folder) = folder {
                if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
                    &HSTRING::from(folder.to_string_lossy().as_ref()),
                    None,
                ) {
                    let _ = dialog.SetFolder(&item);
                }
            }
        }
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        let path_pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = path_pwstr.to_string();
        CoTaskMemFree(Some(path_pwstr.0.cast()));
        Some(PathBuf::from(s.ok()?))
    }
}

#[cfg(not(target_os = "windows"))]
fn pick_executable(_initial: Option<&str>) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_configuration_is_always_enabled_for_steam_and_optional_for_dmm() {
        assert!(should_configure_launch(Target::SteamJp, false));
        assert!(should_configure_launch(Target::DmmJp, true));
        assert!(!should_configure_launch(Target::DmmJp, false));
    }
}
