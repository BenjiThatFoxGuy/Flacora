//! Independent catalog subprocesses and downloadable integration job snapshots.
use flacora::app::App;
use flacora::catalog::{self, ResultPage};
use flacora::extensions::{self, Fill};
use flacora::jobs::{Job, Status};
use flacora::runner::{self, JobEvent, JobHandle};
use flacora::services;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{mpsc::{self, Sender}, Arc};
use std::time::{Duration, Instant};

#[derive(Debug)]
pub enum CatalogQuery {
    Search { query: String, provider: Option<String> },
    Lookup { url: String, provider: Option<String> },
}

#[derive(Debug, Serialize)]
pub struct CatalogResult {
    pub provider: String,
    pub page: ResultPage,
}

#[derive(Debug, Serialize)]
pub struct IntegrationJob {
    pub id: u64,
    pub url: String,
    pub status: &'static str,
    pub error: Option<String>,
    /// Absolute container path to the completed audio file; null until validated.
    pub file: Option<String>,
}

/// Return the absolute path of a still-existing audio file completed by this job.
/// The path is container-absolute so it survives output-directory changes: once a
/// download finishes, its location is fixed regardless of future settings.
fn completed_file(job: &Job) -> Option<String> {
    if job.status != Status::Done || job.source.kind() != extensions::Kind::Downloader {
        return None;
    }
    job.saved.iter().filter(|file| flacora::library::is_audio_file(file)).find_map(|file| {
        let path = PathBuf::from(file.as_str()).canonicalize().ok()?;
        path.is_file().then(|| path.to_str().map(str::to_owned)).flatten()
    })
}

pub fn job(job: &Job) -> IntegrationJob {
    let (mut status, mut error) = match &job.status {
        Status::Queued => ("queued", None),
        Status::Running => ("running", None),
        Status::Choosing => ("choosing", None),
        Status::Done => ("done", None),
        Status::Failed(error) => ("failed", Some(error.clone())),
        Status::Cancelled => ("cancelled", None),
    };
    let file = completed_file(job);
    if status == "done" && file.is_none() {
        status = "failed";
        error = Some("completed_file_unavailable".into());
    }
    IntegrationJob { id: job.id, url: job.integration_url.clone().unwrap_or_else(|| job.url.clone()), status, error, file }
}

/// Select one installed provider without touching App::catalog (the browser's state).
pub fn catalog(app: &App, query: CatalogQuery, reply: Sender<Result<CatalogResult, String>>) {
    if !app.loaded || app.importing > 0 {
        let _ = reply.send(Err("engine_not_ready".into()));
        return;
    }
    let (requested, host, args) = match query {
        CatalogQuery::Search { query, provider } => {
            if query.trim().is_empty() || query.len() > 500 {
                let _ = reply.send(Err("invalid_query".into()));
                return;
            }
            (provider, None, vec!["--search".into(), query])
        }
        CatalogQuery::Lookup { url, provider } => {
            let parsed = match reqwest::Url::parse(&url) {
                Ok(parsed) if parsed.scheme() == "https" && parsed.port().is_none()
                    && parsed.username().is_empty() && parsed.password().is_none()
                    && !url.chars().any(char::is_whitespace) => parsed,
                _ => { let _ = reply.send(Err("invalid_url".into())); return; }
            };
            (provider, parsed.host_str().map(str::to_owned), vec!["--browse".into(), url])
        }
    };
    let providers: Vec<_> = app.catalog_providers().filter(|installed| {
        requested.as_ref().is_none_or(|id| &installed.manifest.id == id)
            && host.as_ref().is_none_or(|host| !services::is_excluded_host(host)
                && extensions::host_matches(&installed.manifest.hosts, host))
    }).collect();
    if providers.len() != 1 {
        let _ = reply.send(Err(if providers.is_empty() { "catalog_provider_unavailable" } else { "provider_required" }.into()));
        return;
    }
    let installed = providers[0];
    let Some(program) = installed.executable() else {
        let _ = reply.send(Err("catalog_provider_unavailable".into()));
        return;
    };
    let provider = installed.manifest.id.clone();
    let cwd = app.paths.data(&provider);
    let browser = app.paths.browser();
    let fill = Fill { file: "", url: "", output: "", data: &cwd.to_string_lossy(), browser: &browser.to_string_lossy() };
    let env = extensions::command_env(&installed.manifest, &fill);
    let spec = runner::Spec { program, args, env, cwd, browser_root: installed.manifest.browser.then(|| app.paths.root.clone()) };
    std::thread::spawn(move || {
        let (tx, rx) = mpsc::channel();
        let handle = JobHandle::detached();
        let send = Arc::new(move |event| { let _ = tx.send(event); });
        if let Err(error) = runner::spawn_into(handle.clone(), spec, send) {
            let _ = reply.send(Err(error));
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(45);
        let mut page = None;
        let mut error = None;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                handle.cancel();
                let _ = reply.send(Err("catalog_timeout".into()));
                return;
            }
            match rx.recv_timeout(remaining) {
                Ok(JobEvent::Line(line)) => match catalog::parse_catalog_line(&line) {
                    Ok(result) => page = Some(result),
                    Err(Some(message)) => error = Some(message),
                    Err(None) => {},
                },
                Ok(JobEvent::Exit(Ok(0))) => {
                    let _ = reply.send(page.map(|page| CatalogResult { provider, page })
                        .ok_or_else(|| error.unwrap_or_else(|| "catalog_no_results".into())));
                    return;
                }
                Ok(JobEvent::Exit(exit)) => {
                    let _ = reply.send(Err(error.or_else(|| exit.err()).unwrap_or_else(|| "catalog_failed".into())));
                    return;
                }
                Err(_) => {
                    handle.cancel();
                    let _ = reply.send(Err("catalog_timeout".into()));
                    return;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use flacora::fixtures;

    #[test]
    fn only_completed_audio_is_exposed_as_absolute_path() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let mut app = fixtures::app();
        let id = app.ensure_integration("https://tidal.com/track/1").unwrap();
        let job = app.jobs.iter_mut().find(|job| job.id == id).unwrap();
        job.output = root.path().to_path_buf();
        let audio = root.path().join("Artist").join("Track.flac");
        std::fs::create_dir_all(audio.parent().unwrap()).unwrap();
        std::fs::write(&audio, b"sample").unwrap();
        job.saved = vec![audio.to_string_lossy().into_owned()];
        // Not done yet - no file exposed
        assert!(completed_file(job).is_none());
        job.status = Status::Done;
        // Returns absolute path, not relative
        let result = completed_file(job);
        assert!(result.is_some());
        let abs = result.unwrap();
        assert!(abs.starts_with('/'), "must be absolute: {abs}");
        assert!(abs.ends_with("Artist/Track.flac"));
        // File outside the output root is still returned (absolute path, no containment check)
        let outside_audio = outside.path().join("other.flac");
        std::fs::write(&outside_audio, b"sample").unwrap();
        job.saved = vec![outside_audio.to_string_lossy().into_owned()];
        assert!(completed_file(job).is_some());
        // Deleted file returns nothing
        job.saved = vec![audio.to_string_lossy().into_owned()];
        std::fs::remove_file(audio).unwrap();
        assert!(completed_file(job).is_none());
    }
}
