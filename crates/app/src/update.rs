use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use eframe::egui::{self, RichText, Stroke};
use self_update::backends::custom;
#[cfg(any(not(windows), test))]
use self_update::backends::github;
#[cfg(any(windows, test))]
use self_update::backends::manifest::ManifestSource;
use self_update::reqwest::{Url, blocking::Client, redirect};
use self_update::update::{Release, ReleaseSource};
use semver::Version;

use crate::i18n::tr;
use crate::ui_theme as theme;

const VERSION: &str = self_update::cargo_crate_version!();
#[cfg(any(windows, test))]
const WINDOWS_UPDATE_BASE_URL: &str = "http://download.3bbs.top:59999/";
#[cfg(not(windows))]
const GITHUB_API: &str = "https://api.github.com";

#[cfg(windows)]
const UPDATE_LINE_STORAGE_KEY: &str = "editor-update-line";

#[cfg(windows)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum UpdateLine {
    #[default]
    New,
    Old,
}

#[cfg(windows)]
impl UpdateLine {
    fn label(self) -> &'static str {
        match self {
            Self::New => tr!(settings.new_server),
            Self::Old => tr!(settings.old_server),
        }
    }

    fn check(self) -> Result<Option<Release>> {
        match self {
            Self::New => check_static(&format!("{WINDOWS_UPDATE_BASE_URL}manifest.json")),
            Self::Old => check_static("https://download.ra2.diy/manifest.json"),
        }
    }
}

#[cfg(not(windows))]
fn check() -> Result<Option<Release>> {
    let repo =
        option_env!("RA2_MAP_EDITOR_GITHUB_REPOSITORY").unwrap_or("996666925/ra2-map-editor");
    check_github(GITHUB_API, repo)
}

fn native_target() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

fn asset_name(target: &str, legacy_version: Option<&Version>) -> String {
    let suffix = if target.starts_with("windows-") {
        ".exe"
    } else {
        ""
    };
    match legacy_version {
        Some(version) => format!("ra2-map-editor-v{version}-{target}{suffix}"),
        None => format!("ra2-map-editor-{target}{suffix}"),
    }
}

fn parse_url(value: &str) -> Result<Url> {
    let url = Url::parse(value).context(tr!(settings.invalid_update_url))?;
    let allow_http = url.host_str() == Some("127.0.0.1");
    #[cfg(any(windows, test))]
    let allow_http = allow_http || url.as_str().starts_with(WINDOWS_UPDATE_BASE_URL);
    ensure!(
        url.scheme() == "https" || (url.scheme() == "http" && allow_http),
        tr!(settings.http_allowed_configured_update_server_127)
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        tr!(settings.update_urls_cannot_contain_credentials)
    );
    Ok(url)
}

fn http_client(url: &Url) -> Result<Client> {
    let builder = Client::builder()
        .user_agent("ra2-map-editor")
        .connect_timeout(Duration::from_secs(10));
    if url.scheme() == "https" {
        Ok(builder.https_only(true).build()?)
    } else {
        let builder = builder.redirect(redirect::Policy::none());
        let builder = if url.host_str() == Some("127.0.0.1") {
            builder.no_proxy()
        } else {
            builder
        };
        Ok(builder.build()?)
    }
}

#[cfg(any(windows, test))]
fn check_static(url: &str) -> Result<Option<Release>> {
    let url = parse_url(url)?;
    let mut source = ManifestSource::new(url.as_str());
    source
        .reqwest_client(http_client(&url)?)
        .timeout(Duration::from_secs(15));
    select_for_source(source.get_releases()?, &url)
}

#[cfg(any(not(windows), test))]
fn check_github(api: &str, repo: &str) -> Result<Option<Release>> {
    let (owner, name) = repo
        .split_once('/')
        .context(tr!(settings.expected_git_hub_repository_owner_name))?;
    ensure!(
        !owner.is_empty() && !name.is_empty() && !name.contains('/'),
        tr!(settings.invalid_git_hub_repository)
    );
    let api = parse_url(api)?;
    let releases = github::ReleaseList::configure()
        .repo_owner(owner)
        .repo_name(name)
        .api_base_url(api.as_str().trim_end_matches('/'))
        .reqwest_client(http_client(&api)?)
        .timeout(Duration::from_secs(15))
        .build()?
        .fetch()?;
    select_for_source(releases.into_vec(), &api)
}

fn select_for_source(releases: Vec<Release>, url: &Url) -> Result<Option<Release>> {
    let release = select_release(releases, &Version::parse(VERSION)?, &native_target())?;
    if let Some(release) = &release {
        let asset_url = parse_url(release.assets()[0].download_url())?;
        if url.scheme() == "http" {
            ensure!(
                url.origin() == asset_url.origin(),
                tr!(settings.http_update_source_serve_executable_same)
            );
        } else {
            ensure!(
                asset_url.scheme() == "https",
                tr!(settings.https_update_source_serve_executable_over)
            );
        }
    }
    Ok(release)
}

fn select_release(
    releases: Vec<Release>,
    current: &Version,
    target: &str,
) -> Result<Option<Release>> {
    let name = asset_name(target, None);
    let newest = releases
        .into_iter()
        .filter_map(|release| {
            let version = Version::parse(release.version()).ok()?;
            if !version.pre.is_empty() || !version.build.is_empty() || &version <= current {
                return None;
            }
            let find = |name: &str| release.assets().iter().find(|asset| asset.name() == name);
            let asset = find(&name).or_else(|| {
                let legacy_name = asset_name(target, Some(&version));
                find(&legacy_name)
            })?;
            Some((version, asset.clone()))
        })
        .max_by(|(left, _), (right, _)| left.cmp(right));
    let Some((version, asset)) = newest else {
        return Ok(None);
    };
    ensure!(
        asset
            .digest()
            .and_then(|digest| digest.strip_prefix("sha256:"))
            .is_some_and(|hash| {
                hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
            }),
        tr!(settings.missing_invalid_sha_256_name, name = asset.name())
    );
    Ok(Some(
        Release::builder()
            .version(version.to_string())
            .asset(asset)
            .build()?,
    ))
}

struct ConfirmedRelease(Release);

impl ReleaseSource for ConfirmedRelease {
    fn get_releases(&self) -> self_update::Result<Vec<Release>> {
        Ok(vec![self.0.clone()])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InstallProgress {
    Downloading { bytes: u64, total: Option<u64> },
    Applying,
}

fn install(
    release: Release,
    destination: &Path,
    report: impl Fn(InstallProgress) + Send + Sync + 'static,
) -> Result<()> {
    let report = Arc::new(report);
    let download_progress = Arc::clone(&report);
    let asset = &release.assets()[0];
    let client = http_client(&parse_url(asset.download_url())?)?;
    // Keep the version, asset and digest shown at confirmation even if the manifest changes.
    let mut update = custom::Update::configure();
    update
        .source(ConfirmedRelease(release))
        .bin_name("ra2-map-editor")
        .bin_install_path(destination)
        .check_install_path_writable(true)
        .target(native_target())
        .current_version(VERSION)
        .reqwest_client(client)
        .timeout(Duration::from_secs(180))
        .unattended()
        .verify_release_digest(true)
        .progress_callback(move |bytes, total| {
            download_progress(InstallProgress::Downloading { bytes, total });
        })
        .verify_archive(move |_| {
            // This hook runs after the digest check and before the executable is replaced.
            report(InstallProgress::Applying);
            Ok(())
        });
    let status = install_binary(update, destination)?;
    ensure!(status.is_updated(), tr!(settings.no_newer_update_install));
    Ok(())
}

#[cfg(windows)]
fn install_binary(
    mut update: custom::UpdateBuilder,
    destination: &Path,
) -> Result<self_update::VersionStatus> {
    use std::fs;
    use std::os::windows::fs::OpenOptionsExt;

    // A process handle keeps the lock in place during installation and Windows removes it on close.
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    let _lock = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(destination.with_extension("exe.update-lock"))
        .context(tr!(settings.cannot_lock_editor_executable_updating))?;
    let backup_dir = tempfile::Builder::new()
        .prefix(".ra2-editor-update-")
        .tempdir_in(
            destination
                .parent()
                .context(tr!(settings.executable_no_parent_directory))?,
        )?;
    let backup = backup_dir.path().join("previous.exe");
    let snapshot = (destination.to_owned(), backup.clone());

    let result = update
        .verify_binary(move |_| {
            // Windows can move the running executable aside before the final swap.
            fs::copy(&snapshot.0, &snapshot.1)?;
            Ok(())
        })
        .build()?
        .update();
    if result.is_err()
        && matches!(destination.try_exists(), Ok(false))
        && backup.is_file()
        && let Err(error) = fs::rename(&backup, destination)
    {
        let saved = backup_dir.keep().join("previous.exe");
        return Err(error).with_context(|| {
            tr!(
                settings.update_failed_automatic_recovery_could_not,
                path = saved.display()
            )
        });
    }
    Ok(result?)
}

#[cfg(not(windows))]
fn install_binary(
    update: custom::UpdateBuilder,
    destination: &Path,
) -> Result<self_update::VersionStatus> {
    // self_update replaces the Unix executable with a same-directory rename and retains its mode.
    let running_file = std::fs::File::open(destination)?;
    running_file
        .try_lock()
        .context(tr!(settings.cannot_lock_editor_executable_updating))?;
    Ok(update.build()?.update()?)
}

enum Status {
    Idle,
    Checking(Receiver<Result<Self>>),
    UpToDate,
    Available(Release),
    Installing {
        result: Receiver<Result<Self>>,
        progress: Arc<Mutex<InstallProgress>>,
        version: String,
    },
    Installed(String),
    Failed(String),
}

pub(crate) struct Updater {
    status: Status,
    show_dialog: bool,
    show_check_result: bool,
    #[cfg(windows)]
    line: UpdateLine,
}

impl Updater {
    #[cfg(test)]
    pub(crate) fn offline() -> Self {
        Self {
            status: Status::Idle,
            show_dialog: false,
            show_check_result: true,
            #[cfg(windows)]
            line: Default::default(),
        }
    }

    pub(crate) fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut updater = Self {
            status: Status::Idle,
            show_dialog: false,
            show_check_result: true,
            #[cfg(windows)]
            line: cc
                .storage
                .and_then(|storage| eframe::get_value(storage, UPDATE_LINE_STORAGE_KEY))
                .unwrap_or_default(),
        };
        updater.start_check(&cc.egui_ctx, true);
        updater
    }

    #[cfg(windows)]
    pub(crate) fn save(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, UPDATE_LINE_STORAGE_KEY, &self.line);
    }

    fn start_check(&mut self, ctx: &egui::Context, show_result: bool) {
        self.show_check_result = show_result;
        #[cfg(windows)]
        let line = self.line;
        self.status = match ra2_map_ui::background::spawn(ctx, "editor-update", move || {
            #[cfg(windows)]
            let release = line.check()?;
            #[cfg(not(windows))]
            let release = check()?;
            Ok(release.map_or(Status::UpToDate, Status::Available))
        }) {
            Ok(rx) => Status::Checking(rx),
            Err(error) => Self::failed(error),
        };
    }

    fn failed(error: anyhow::Error) -> Status {
        log::warn!("Editor update failed: {error:#}");
        Status::Failed(format!("{error:#}"))
    }

    fn start_install(&mut self, release: Release, ctx: &egui::Context) {
        let version = release.version().to_owned();
        let installed_version = version.clone();
        let worker_release = release.clone();
        let progress = Arc::new(Mutex::new(InstallProgress::Downloading {
            bytes: 0,
            total: None,
        }));
        let worker_progress = Arc::clone(&progress);
        self.status = match ra2_map_ui::background::spawn(ctx, "editor-update", move || {
            install(worker_release, &std::env::current_exe()?, move |latest| {
                *worker_progress.lock().unwrap() = latest;
            })?;
            Ok(Status::Installed(installed_version))
        }) {
            Ok(result) => Status::Installing {
                result,
                progress,
                version,
            },
            Err(error) => Self::failed(error),
        };
    }

    pub(crate) fn poll(&mut self, ctx: &egui::Context) {
        let rx = match &self.status {
            Status::Checking(rx) => rx,
            Status::Installing { result, .. } => result,
            _ => return,
        };
        self.status = match rx.try_recv() {
            Ok(Ok(status)) => status,
            Ok(Err(error)) => Self::failed(error),
            Err(TryRecvError::Disconnected) => {
                Self::failed(anyhow::anyhow!(tr!(settings.update_worker_exited)))
            }
            Err(TryRecvError::Empty) => {
                if matches!(self.status, Status::Installing { .. })
                    && ctx.input(|i| i.viewport().close_requested())
                {
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                }
                return;
            }
        };
        self.show_dialog |= self.show_check_result && matches!(self.status, Status::Available(_));
    }

    pub(crate) fn button(&mut self, ui: &mut egui::Ui) {
        if ui.button(tr!(settings.check_updates)).clicked() {
            self.show_dialog = true;
            if matches!(
                self.status,
                Status::Idle | Status::UpToDate | Status::Failed(_)
            ) {
                self.start_check(ui.ctx(), true);
            }
        }
    }

    pub(crate) fn dialog(&mut self, ctx: &egui::Context) {
        if !self.show_dialog {
            return;
        }
        let installing = matches!(self.status, Status::Installing { .. });
        #[cfg(windows)]
        let previous_line = self.line;
        let response = theme::modal(ctx, "editor-update", |ui| {
            ui.set_width((ctx.content_rect().width() - 36.).clamp(120., 436.));
            egui::Frame::new()
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| self.dialog_contents(ui))
                .inner
        });
        #[cfg(windows)]
        if self.line != previous_line {
            self.start_check(ctx, true);
            return;
        }
        match response.inner {
            Some(DialogAction::Install(release)) => {
                self.start_install(release, ctx);
            }
            Some(DialogAction::Retry) => self.start_check(ctx, true),
            Some(DialogAction::Close) => self.show_dialog = false,
            None if !installing && response.should_close() => self.show_dialog = false,
            None => {}
        }
    }

    fn dialog_contents(&mut self, ui: &mut egui::Ui) -> Option<DialogAction> {
        let progress = match &self.status {
            Status::Installing { progress, .. } => Some(*progress.lock().unwrap()),
            _ => None,
        };
        let (summary, color) = match &self.status {
            Status::Idle => ("", theme::ACCENT),
            Status::Checking(_) => (tr!(settings.checking_updates), theme::BLUE),
            Status::UpToDate => (tr!(settings.re_up_date), theme::GREEN),
            Status::Available(_) => (tr!(settings.new_version_available), theme::ACCENT),
            Status::Installing { .. } => {
                let summary = match progress.unwrap() {
                    InstallProgress::Applying => tr!(settings.installing_update),
                    InstallProgress::Downloading {
                        bytes,
                        total: Some(total),
                    } if total > 0 && bytes >= total => tr!(settings.verifying_update),
                    InstallProgress::Downloading { .. } => tr!(settings.downloading_update),
                };
                (summary, theme::BLUE)
            }
            Status::Installed(_) => (tr!(settings.update_installed), theme::GREEN),
            Status::Failed(_) => (tr!(settings.update_failed), ui.visuals().error_fg_color),
        };
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(44.), egui::Sense::hover());
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 10, color.gamma_multiply(0.15));
            let center = rect.center();
            let at = |x, y| center + egui::vec2(x, y);
            let stroke = Stroke::new(2., color);
            match &self.status {
                Status::Checking(_) | Status::Installing { .. } => {
                    egui::Spinner::new().color(color).paint_at(
                        ui,
                        egui::Rect::from_center_size(center, egui::Vec2::splat(20.)),
                    );
                }
                Status::UpToDate | Status::Installed(_) => {
                    painter.line(vec![at(-9., 0.), at(-3., 6.), at(9., -6.)], stroke);
                }
                Status::Failed(_) => {
                    painter.line_segment([at(0., -8.), at(0., 2.)], stroke);
                    painter.circle_filled(at(0., 7.), 1.25, color);
                }
                Status::Idle | Status::Available(_) => {
                    painter.line_segment([at(0., -9.), at(0., 4.)], stroke);
                    painter.line(vec![at(-5., -1.), at(0., 4.), at(5., -1.)], stroke);
                    painter.line_segment([at(-8., 9.), at(8., 9.)], stroke);
                }
            }
            ui.add_space(4.);
            ui.vertical(|ui| {
                ui.heading(
                    RichText::new(tr!(settings.software_update))
                        .size(20.)
                        .strong(),
                );
                ui.label(RichText::new(summary).color(color));
            });
        });

        let next = match &self.status {
            Status::Available(release) => Some((tr!(settings.new_version), release.version())),
            Status::Installing { version, .. } => {
                Some((tr!(settings.new_version), version.as_str()))
            }
            Status::Installed(version) => Some((tr!(settings.installed_version), version.as_str())),
            _ => None,
        };
        ui.add_space(12.);
        egui::Frame::new()
            .fill(theme::BACKGROUND)
            .stroke(Stroke::new(1., theme::BORDER))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                let width = ui.available_width();
                if let Some((label, version)) = next {
                    ui.columns(2, |columns| {
                        Self::version_label(
                            &mut columns[0],
                            tr!(settings.current_version),
                            VERSION,
                            theme::TEXT,
                        );
                        Self::version_label(&mut columns[1], label, version, color);
                    });
                } else {
                    ui.set_min_width(width);
                    Self::version_label(ui, tr!(settings.current_version), VERSION, theme::TEXT);
                }
            });

        #[cfg(windows)]
        {
            ui.add_space(8.);
            let can_switch = !matches!(
                self.status,
                Status::Installing { .. } | Status::Installed(_)
            );
            ui.add_enabled_ui(can_switch, |ui| {
                ui.horizontal(|ui| {
                    let label = ui.label(tr!(settings.update_server));
                    egui::ComboBox::from_id_salt("editor-update-line")
                        .selected_text(self.line.label())
                        .show_ui(ui, |ui| {
                            for line in [UpdateLine::New, UpdateLine::Old] {
                                ui.selectable_value(&mut self.line, line, line.label());
                            }
                        })
                        .response
                        .labelled_by(label.id);
                });
            });
        }

        match &self.status {
            Status::Available(_) => {
                ui.add_space(6.);
                ui.label(
                    RichText::new(tr!(settings.restart_editor_after_installation_use_new))
                        .color(theme::MUTED),
                );
            }
            Status::Installed(_) => {
                ui.add_space(6.);
                ui.label(RichText::new(tr!(settings.save_map_reopen_editor)).color(theme::MUTED));
            }
            Status::Failed(error) => {
                ui.add_space(6.);
                egui::CollapsingHeader::new(tr!(settings.error_details))
                    .id_salt("update-error-details")
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical().max_height(94.).show(ui, |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(error).small())
                                    .wrap()
                                    .selectable(true),
                            );
                        });
                    });
            }
            _ => {}
        }

        if let Some(progress) = progress {
            ui.add_space(8.);
            Self::download_progress(ui, progress);
            return None;
        }
        ui.add_space(10.);
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
            egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
            |ui| {
                let action = match &self.status {
                    Status::Available(release)
                        if ui
                            .add(theme::primary(tr!(settings.download_install)))
                            .clicked() =>
                    {
                        Some(DialogAction::Install(release.clone()))
                    }
                    Status::Failed(_) if ui.add(theme::primary(tr!(common.retry))).clicked() => {
                        Some(DialogAction::Retry)
                    }
                    _ => None,
                };
                let secondary = if matches!(self.status, Status::Available(_)) {
                    tr!(settings.later)
                } else {
                    tr!(common.close)
                };
                let close = ui.button(secondary).clicked();
                if ui.button(tr!(settings.manual_download)).clicked() {
                    ui.ctx()
                        .open_url(egui::OpenUrl::new_tab("https://ra2.lanzout.com/b06hceih"));
                }
                if close {
                    Some(DialogAction::Close)
                } else {
                    action
                }
            },
        )
        .inner
    }

    fn download_progress(ui: &mut egui::Ui, progress: InstallProgress) {
        const MIB: f64 = 1024. * 1024.;
        let amount = match progress {
            InstallProgress::Applying => Some((1., 100)),
            InstallProgress::Downloading { bytes, total } => {
                let downloaded = format!("{:.1} MiB", bytes as f64 / MIB);
                if let Some(total) = total.filter(|&total| total > 0) {
                    let fraction = (bytes as f64 / total as f64).min(1.);
                    let total = format!("{:.1} MiB", total as f64 / MIB);
                    ui.label(RichText::new(format!("{downloaded} / {total}")).color(theme::MUTED));
                    Some((fraction as f32, (fraction * 100.) as u32))
                } else {
                    ui.label(
                        RichText::new(tr!(settings.downloaded_downloaded, downloaded = downloaded))
                            .color(theme::MUTED),
                    );
                    None
                }
            }
        };
        let width = ui.available_width();
        if let Some((fraction, percent)) = amount {
            ui.add(
                egui::ProgressBar::new(fraction)
                    .desired_width(width)
                    .desired_height(18.)
                    .fill(theme::BLUE.gamma_multiply(0.35))
                    .text(format!("{percent}%")),
            );
        } else {
            // The server did not give a total size. Animate a segment without implying a percentage.
            let (track, _) = ui.allocate_exact_size(egui::vec2(width, 8.), egui::Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(track, 4, theme::BACKGROUND);
            let phase = ui.input(|input| ((input.time * 3.).cos() + 1.) as f32 * 0.5);
            let segment = egui::Rect::from_min_size(
                track.min + egui::vec2(track.width() * 0.75 * phase, 0.),
                egui::vec2(track.width() * 0.25, track.height()),
            );
            painter.rect_filled(segment, 4, theme::BLUE);
        }
    }

    fn version_label(ui: &mut egui::Ui, label: &str, version: &str, color: egui::Color32) {
        ui.label(RichText::new(label).size(12.).color(theme::MUTED));
        ui.add(
            egui::Label::new(RichText::new(version).monospace().size(21.).color(color)).truncate(),
        )
        .on_hover_text(version);
    }
}

enum DialogAction {
    Install(Release),
    Retry,
    Close,
}

#[cfg(test)]
mod tests;
