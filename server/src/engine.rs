//! The headless engine: Flacora's `App` driven on its own thread.
//!
//! `App` is the GUI's state object, but its download engine only needs a `Tx`
//! and a `Waker`, both of which are constructible without a window. The HTTP
//! layer sends [`Command`]s here and receives a [`State`] snapshot after every
//! change.

use flacora::app::{App, NotificationKind};
use crate::integration::{self, CatalogQuery, CatalogResult, IntegrationJob};
use flacora::{Tx, Waker};
use flacora::extensions;
use flacora::jobs::{Choice as JobChoice, Job, Status};
use flacora::library::Entry;
use flacora::output::Layout;
use flacora::services;
use flacora::store::{ExtensionStatus, Installed, Settings};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A request from the HTTP layer to the engine.
#[derive(Debug)]
pub enum Command {
    IntegrationCatalog { query: CatalogQuery, reply: Sender<Result<CatalogResult, String>> },
    IntegrationEnsure { url: String, reply: Sender<Result<IntegrationJob, String>> },
    IntegrationJob { id: u64, reply: Sender<Option<IntegrationJob>> },
    Enqueue {
        urls: Vec<String>,
        service: Option<String>,
        options: Vec<(String, String, usize)>,
    },
    CancelJob(u64),
    RetryJob(u64),
    RemoveJob(u64),
    ClearFinished,
    CancelAll,
    RetryFailed,
    ToggleLog(u64),
    SetQueuePaused(bool),
    Choose {
        job: u64,
        choice: usize,
    },
    Install(PathBuf),
    RemoveExtension(String),
    RemoveAllExtensions,
    CheckAll,
    CheckExtension(String),
    RemoveEntry(usize),
    ClearHistory,
    Lookup {
        index: usize,
        extension: String,
    },
    SetOutput(PathBuf),
    SetLayout(Layout),
    SetAutoTag(bool),
    SetPreferred {
        service: String,
        extension: Option<String>,
    },
    SetPick {
        extension: String,
        option: String,
        index: usize,
    },
    CatalogSubmit {
        input: String,
    },
    CatalogOpen {
        url: String,
    },
    CatalogSelect {
        url: String,
        selected: bool,
    },
    CatalogSelectAll {
        selected: bool,
    },
    CatalogQueue,
    CatalogExpand,
    CatalogCancelExpand,
    CatalogBack,
    CatalogMore,
    CatalogRetry,
    CatalogHome,
    CatalogProvider {
        id: String,
    },
}

// ---------------------------------------------------------------- state DTOs

#[derive(Clone, Debug, Serialize)]
pub struct State {
    pub loaded: bool,
    pub importing: usize,
    pub queue_paused: bool,
    pub jobs: Vec<JobDto>,
    pub installed: Vec<ExtensionDto>,
    pub settings: SettingsDto,
    pub history: Vec<EntryDto>,
    pub library: BTreeMap<String, LibraryDto>,
    pub tools: ToolsDto,
    pub update: Option<UpdateDto>,
    pub notices: Vec<NoticeDto>,
    pub services: Vec<ServiceDto>,
    pub catalog: CatalogDto,
}

impl Default for State {
    fn default() -> Self {
        State {
            loaded: false,
            importing: 0,
            queue_paused: false,
            jobs: Vec::new(),
            installed: Vec::new(),
            settings: SettingsDto::default(),
            history: Vec::new(),
            library: BTreeMap::new(),
            tools: ToolsDto::default(),
            update: None,
            notices: Vec::new(),
            services: services::SERVICES
                .iter()
                .map(|service| ServiceDto { key: service.key.to_string(), name: service.name.to_string() })
                .collect(),
            catalog: CatalogDto::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct JobDto {
    pub id: u64,
    pub url: String,
    pub service: Option<String>,
    pub service_key: Option<String>,
    pub extension: ExtensionDto,
    pub status: String,
    pub error: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub quality: Option<String>,
    pub stage: Option<String>,
    pub progress: Option<f32>,
    pub cover: Option<String>,
    pub log: Vec<String>,
    pub saved: Vec<String>,
    pub show_log: bool,
    pub cancelling: bool,
    pub finished: Option<u64>,
    pub links: Vec<(String, String)>,
    pub choices: Vec<ChoiceDto>,
    pub resolved: Option<(String, Option<String>)>,
    pub lookup_file: Option<String>,
    pub output: String,
    pub auto_tag: bool,
    pub picks: Vec<usize>,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct ChoiceDto {
    pub service: String,
    pub service_key: String,
    pub url: String,
    pub downloader: String,
    pub downloader_name: String,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct ExtensionDto {
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: String,
    pub description: String,
    pub services: Vec<String>,
    pub hosts: Vec<String>,
    pub options: Vec<OptionDto>,
    pub status: String,
    pub status_detail: Option<String>,
    pub checking: bool,
    pub browser: bool,
    pub writes_tags: bool,
    pub requires: Vec<String>,
    pub dir: String,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct OptionDto {
    pub key: String,
    pub label: String,
    pub choices: Vec<ChoiceValueDto>,
    pub default: usize,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct ChoiceValueDto {
    pub value: String,
    pub label: String,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct CatalogProviderDto {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct CatalogItemDto {
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub url: String,
    pub selected: bool,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct CatalogDto {
    pub input: String,
    pub provider: Option<String>,
    pub providers: Vec<CatalogProviderDto>,
    pub busy: bool,
    pub error: Option<String>,
    pub title: String,
    pub note: String,
    pub items: Vec<CatalogItemDto>,
    pub next: Option<String>,
    pub can_go_back: bool,
    pub can_retry: bool,
    pub showing_home: bool,
    pub home_feed_active: bool,
    pub can_expand: bool,
    pub expanding: bool,
    pub expand_status: Option<String>,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct SettingsDto {
    pub output: String,
    pub filename: String,
    pub folders: String,
    pub auto_tag: bool,
    pub preferred: BTreeMap<String, String>,
    pub options: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct EntryDto {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub service: String,
    pub extension: String,
    pub quality: String,
    pub url: String,
    pub files: Vec<String>,
    pub cover: Option<String>,
    pub date: u64,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct LibraryDto {
    pub exists: bool,
    pub sidecars: Vec<(String, String)>,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct ToolsDto {
    pub ffmpeg: Option<String>,
    pub browser: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct UpdateDto {
    pub version: String,
    pub url: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct NoticeDto {
    pub kind: String,
    pub message: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ServiceDto {
    pub key: String,
    pub name: String,
}

// ---------------------------------------------------------------------- engine

pub fn run(cmd_rx: Receiver<Command>, state_tx: Sender<State>) {
    // Clear locks and partial installs from a previous, killed process before
    // anything can launch Chromium. This must run before `App::connect`.
    flacora::store::sweep_browser_state(&flacora::store::Paths::detect());

    let wake = Arc::new(AtomicBool::new(false));
    let waker: Waker = Arc::new(move || {
        wake.store(true, Ordering::SeqCst);
    });

    let mut app = App::default();
    app.connect(waker);
    let output_env = std::env::var_os("FLACORA_OUTPUT").filter(|value| !value.is_empty());
    let job_timeout = std::env::var("FLACORA_JOB_TIMEOUT_SECS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|secs| *secs >= 60)
        .map(Duration::from_secs)
        .unwrap_or(Duration::from_secs(900));
    let mut applied_output = false;
    let mut tx = Tx::default();
    let mut clock = 0.0f64;
    let mut last = Instant::now();

    loop {
        let changed = app.drain_with(clock, &mut tx);
        let timed_out = app.timeout_stalled_jobs(job_timeout);
        if !applied_output && app.loaded {
            applied_output = true;
            if let Some(output) = &output_env
                && app.settings.output == flacora::store::default_output()
            {
                app.settings.output = PathBuf::from(output);
            }
        }
        let mut commanded = false;
        while let Ok(command) = cmd_rx.try_recv() {
            commanded |= handle(&mut app, command);
        }
        if changed || commanded || timed_out {
            let _ = state_tx.send(snapshot(&app));
        }
        clock += last.elapsed().as_secs_f64().max(0.016);
        last = Instant::now();
        std::thread::sleep(Duration::from_millis(60));
    }
}

fn handle(app: &mut App, command: Command) -> bool {
    match command {
        Command::IntegrationCatalog { query, reply } => {
            integration::catalog(app, query, reply);
            false
        }
        Command::IntegrationEnsure { url, reply } => {
            let result = app.ensure_integration(&url).map_err(str::to_owned)
                .and_then(|id| app.jobs.iter().find(|job| job.id == id).map(integration::job)
                    .ok_or_else(|| "job_not_found".into()));
            let changed = result.is_ok();
            let _ = reply.send(result);
            changed
        }
        Command::IntegrationJob { id, reply } => {
            let _ = reply.send(app.jobs.iter().find(|job| job.id == id && job.integration_url.is_some()).map(integration::job));
            false
        }
        Command::Enqueue { urls, service, options } => {
            app.url.text = urls.join("\n");
            for (extension, option, index) in options {
                app.set_pick(&extension, &option, index);
            }
            if let Some(name) = service {
                let found = services::by_name(&name).or_else(|| {
                    services::SERVICES.iter().find(|service| service.key == name)
                });
                app.set_batch_service(found);
            } else {
                app.set_batch_service(None);
            }
            app.enqueue();
            true
        }
        Command::CancelJob(id) => {
            app.cancel_job(id);
            true
        }
        Command::RetryJob(id) => {
            app.retry_job(id);
            true
        }
        Command::RemoveJob(id) => {
            app.remove_job(id);
            true
        }
        Command::ClearFinished => {
            app.clear_finished();
            true
        }
        Command::CancelAll => {
            app.cancel_all_jobs();
            true
        }
        Command::RetryFailed => {
            app.retry_failed_jobs();
            true
        }
        Command::ToggleLog(id) => {
            app.toggle_log(id);
            true
        }
        Command::SetQueuePaused(paused) => {
            if app.queue_paused != paused {
                app.toggle_queue_pause();
            }
            true
        }
        Command::Choose { job, choice } => {
            app.choose(job, choice);
            true
        }
        Command::Install(path) => {
            app.install_files(&[path]);
            true
        }
        Command::RemoveExtension(id) => {
            app.remove(&id);
            true
        }
        Command::RemoveAllExtensions => {
            app.remove_all_extensions();
            true
        }
        Command::CheckAll => {
            app.check_all();
            true
        }
        Command::CheckExtension(id) => {
            app.check_extension(&id);
            true
        }
        Command::RemoveEntry(index) => {
            app.remove_entry(index);
            true
        }
        Command::ClearHistory => {
            app.clear_history();
            true
        }
        Command::Lookup { index, extension } => {
            app.enqueue_lookup(index, &extension);
            true
        }
        Command::SetOutput(path) => {
            app.set_output(path);
            true
        }
        Command::SetLayout(layout) => {
            app.set_output_layout(layout);
            true
        }
        Command::SetAutoTag(value) => {
            if app.settings.auto_tag != value {
                app.toggle_auto_tag();
            }
            true
        }
        Command::SetPreferred { service, extension } => {
            app.set_preferred(&service, extension);
            true
        }
        Command::SetPick { extension, option, index } => {
            app.set_pick(&extension, &option, index);
            true
        }
        Command::CatalogSubmit { input } => {
            app.catalog.input.text = input;
            app.submit_catalog();
            true
        }
        Command::CatalogOpen { url } => {
            app.open_catalog(url, false);
            true
        }
        Command::CatalogSelect { url, selected } => {
            if selected {
                app.catalog.selected.insert(url);
            } else {
                app.catalog.selected.remove(&url);
            }
            true
        }
        Command::CatalogSelectAll { selected } => {
            let urls: Vec<String> = app
                .catalog
                .result
                .iter()
                .flat_map(|page| page.items.iter())
                .filter(|item| item.kind == flacora::catalog::Kind::Track)
                .map(|item| item.url.clone())
                .collect();
            for url in urls {
                if selected {
                    app.catalog.selected.insert(url);
                } else {
                    app.catalog.selected.remove(&url);
                }
            }
            true
        }
        Command::CatalogQueue => {
            app.prepare_catalog_tracks();
            app.enqueue();
            true
        }
        Command::CatalogExpand => {
            app.expand_catalog_tracks();
            true
        }
        Command::CatalogCancelExpand => {
            app.catalog.cancel_expansion();
            true
        }
        Command::CatalogBack => {
            app.catalog.back();
            true
        }
        Command::CatalogMore => {
            app.catalog_more();
            true
        }
        Command::CatalogRetry => {
            app.retry_catalog();
            true
        }
        Command::CatalogHome => {
            app.toggle_catalog_home();
            true
        }
        Command::CatalogProvider { id } => {
            app.catalog.select_provider(id);
            true
        }
    }
}

// ------------------------------------------------------------------ snapshots

fn snapshot(app: &App) -> State {
    State {
        loaded: app.loaded,
        importing: app.importing,
        queue_paused: app.queue_paused,
        jobs: app.jobs.iter().map(job_dto).collect(),
        installed: app.installed.iter().map(|installed| extension_dto(app, installed)).collect(),
        settings: settings_dto(&app.settings),
        history: app.history.iter().map(entry_dto).collect(),
        library: app
            .library_files
            .iter()
            .map(|(path, info)| {
                (
                    path.clone(),
                    LibraryDto { exists: info.exists, sidecars: info.sidecars.clone() },
                )
            })
            .collect(),
        tools: ToolsDto {
            ffmpeg: app.tools.as_ref().and_then(|tools| tools.ffmpeg.clone()),
            browser: app.tools.as_ref().and_then(|tools| tools.browser.clone()),
        },
        update: app.available_update.as_ref().map(|release| UpdateDto {
            version: release.version.to_string(),
            url: release.url.to_string(),
        }),
        notices: notices_dto(app),
        services: services::SERVICES
            .iter()
            .map(|service| ServiceDto { key: service.key.to_string(), name: service.name.to_string() })
            .collect(),
        catalog: catalog_dto(app),
    }
}

fn catalog_dto(app: &App) -> CatalogDto {
    let catalog = &app.catalog;
    let result = catalog.result.clone();
    CatalogDto {
        input: catalog.input.text.clone(),
        provider: app.chosen_catalog_provider().map(|provider| provider.manifest.id.clone()),
        providers: app
            .catalog_providers()
            .map(|provider| CatalogProviderDto {
                id: provider.manifest.id.clone(),
                name: provider.manifest.name.clone(),
            })
            .collect(),
        busy: catalog.busy(),
        error: catalog.error.clone(),
        title: result.as_ref().map(|page| page.title.clone()).unwrap_or_default(),
        note: result.as_ref().map(|page| page.note.clone()).unwrap_or_default(),
        items: result
            .iter()
            .flat_map(|page| page.items.iter())
            .map(|item| CatalogItemDto {
                kind: item.kind.label().to_string(),
                title: item.title.clone(),
                detail: item.detail.clone(),
                url: item.url.clone(),
                selected: catalog.selected.contains(&item.url),
            })
            .collect(),
        next: result.as_ref().and_then(|page| page.next.clone()),
        can_go_back: catalog.can_go_back(),
        can_retry: catalog.can_retry(),
        showing_home: catalog.showing_home(),
        home_feed_active: catalog.home_feed_active(),
        can_expand: app.chosen_catalog_provider().is_some() && catalog.can_expand(),
        expanding: catalog.expanding(),
        expand_status: catalog.expansion_status().map(str::to_owned),
    }
}

fn job_dto(job: &Job) -> JobDto {
    let (status, error) = status_dto(&job.status);
    JobDto {
        id: job.id,
        url: job.url.clone(),
        service: job.service.map(|service| service.name.to_string()),
        service_key: job.service.map(|service| service.key.to_string()),
        extension: job.source.extension().map(extension_dto_manifest).unwrap_or_else(|| ExtensionDto {
            id: job.source.id().into(),
            name: job.source.name().into(),
            kind: job.source.kind().label().into(),
            ..ExtensionDto::default()
        }),
        status,
        error,
        title: job.title.clone(),
        artist: job.artist.clone(),
        album: job.album.clone(),
        quality: job.quality.clone(),
        stage: job.stage.clone(),
        progress: job.progress,
        cover: job.cover.clone(),
        log: job.log.clone(),
        saved: job.saved.clone(),
        show_log: job.show_log,
        cancelling: job.cancelling,
        finished: job.finished,
        links: job.links.clone(),
        choices: job.choices.iter().map(choice_dto).collect(),
        resolved: job
            .resolved
            .as_ref()
            .map(|(name, service)| (name.clone(), service.map(|service| service.name.to_string()))),
        lookup_file: job.lookup_file.as_ref().map(|path| path.to_string_lossy().into_owned()),
        output: job.output.to_string_lossy().into_owned(),
        auto_tag: job.auto_tag,
        picks: job.picks.clone(),
    }
}

fn choice_dto(choice: &JobChoice) -> ChoiceDto {
    ChoiceDto {
        service: choice.service.name.to_string(),
        service_key: choice.service.key.to_string(),
        url: choice.url.clone(),
        downloader: choice.downloader.clone(),
        downloader_name: choice.downloader_name.clone(),
    }
}

fn status_dto(status: &Status) -> (String, Option<String>) {
    match status {
        Status::Queued => ("queued".to_string(), None),
        Status::Running => ("running".to_string(), None),
        Status::Choosing => ("choosing".to_string(), None),
        Status::Done => ("done".to_string(), None),
        Status::Failed(error) => ("failed".to_string(), Some(error.clone())),
        Status::Cancelled => ("cancelled".to_string(), None),
    }
}

fn extension_dto(app: &App, installed: &Installed) -> ExtensionDto {
    let id = &installed.manifest.id;
    let (status, status_detail) = extension_status_dto(app.extension_status.get(id));
    ExtensionDto {
        id: id.clone(),
        name: installed.manifest.name.clone(),
        version: installed.manifest.version.clone(),
        kind: installed.manifest.kind.label().to_string(),
        description: installed.manifest.description.clone(),
        services: app.services_of(id, &installed.manifest.services).to_vec(),
        hosts: installed.manifest.hosts.clone(),
        options: installed.manifest.options.iter().map(option_dto).collect(),
        status,
        status_detail,
        checking: app.is_checking(id),
        browser: installed.manifest.browser,
        writes_tags: installed.manifest.writes_tags,
        requires: installed.manifest.requires.clone(),
        dir: installed.dir.to_string_lossy().into_owned(),
    }
}

fn extension_status_dto(status: Option<&ExtensionStatus>) -> (String, Option<String>) {
    match status {
        Some(ExtensionStatus::Online) => ("online".to_string(), None),
        Some(ExtensionStatus::Degraded) => ("degraded".to_string(), None),
        Some(ExtensionStatus::Offline(reason)) => ("offline".to_string(), Some(reason.clone())),
        Some(ExtensionStatus::Unknown(reason)) => ("unknown".to_string(), Some(reason.clone())),
        Some(ExtensionStatus::Services(_)) => ("online".to_string(), None),
        None => ("unknown".to_string(), None),
    }
}

fn extension_dto_manifest(installed: &Installed) -> ExtensionDto {
    ExtensionDto {
        id: installed.manifest.id.clone(),
        name: installed.manifest.name.clone(),
        version: installed.manifest.version.clone(),
        kind: installed.manifest.kind.label().to_string(),
        description: installed.manifest.description.clone(),
        services: installed.manifest.services.clone(),
        hosts: installed.manifest.hosts.clone(),
        options: installed.manifest.options.iter().map(option_dto).collect(),
        status: String::new(),
        status_detail: None,
        checking: false,
        browser: installed.manifest.browser,
        writes_tags: installed.manifest.writes_tags,
        requires: installed.manifest.requires.clone(),
        dir: installed.dir.to_string_lossy().into_owned(),
    }
}

fn option_dto(option: &extensions::ExtOption) -> OptionDto {
    OptionDto {
        key: option.key.clone(),
        label: option.label.clone(),
        choices: option
            .choices
            .iter()
            .map(|choice| ChoiceValueDto { value: choice.value.clone(), label: choice.label.clone() })
            .collect(),
        default: option.default_index(),
    }
}

fn settings_dto(settings: &Settings) -> SettingsDto {
    SettingsDto {
        output: settings.output.to_string_lossy().into_owned(),
        filename: filename_key(settings.layout.filename).to_string(),
        folders: folders_key(settings.layout.folders).to_string(),
        auto_tag: settings.auto_tag,
        preferred: settings.preferred.clone(),
        options: settings.options.clone(),
    }
}

fn filename_key(filename: flacora::output::Filename) -> &'static str {
    match filename {
        flacora::output::Filename::ExtensionDefault => "extension-default",
        flacora::output::Filename::ArtistTitle => "artist-title",
        flacora::output::Filename::TitleArtist => "title-artist",
        flacora::output::Filename::Title => "title",
    }
}

fn folders_key(folders: flacora::output::Folders) -> &'static str {
    match folders {
        flacora::output::Folders::Single => "single",
        flacora::output::Folders::Artist => "artist",
        flacora::output::Folders::ArtistAlbum => "artist-album",
    }
}

fn entry_dto(entry: &Entry) -> EntryDto {
    EntryDto {
        title: entry.title.clone(),
        artist: entry.artist.clone(),
        album: entry.album.clone(),
        service: entry.service.clone(),
        extension: entry.extension.clone(),
        quality: entry.quality.clone(),
        url: entry.url.clone(),
        files: entry.files.clone(),
        cover: entry.cover.clone(),
        date: entry.date,
    }
}

fn notices_dto(app: &App) -> Vec<NoticeDto> {
    let mut notices = Vec::new();
    for (notification, kind) in [
        (&app.notice, NotificationKind::Success),
        (&app.info, NotificationKind::Warning),
    ] {
        if let Some(notification) = notification {
            notices.push(NoticeDto { kind: notice_kind(kind).to_string(), message: notification.message.clone() });
        }
    }
    notices
}

fn notice_kind(kind: NotificationKind) -> &'static str {
    match kind {
        NotificationKind::Success => "success",
        NotificationKind::Warning => "warning",
        NotificationKind::Error => "error",
    }
}
