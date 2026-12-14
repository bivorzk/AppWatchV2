/// Form and selection state for the Requests screen.
#[derive(Default)]
pub(crate) struct RequestsViewModel {
    pub(crate) selected: Option<u64>,
    pub(crate) executable: String,
    pub(crate) arguments: String,
    pub(crate) pid: String,
    pub(crate) message: Option<String>,
    pub(crate) confirm_pid: Option<u32>,
    pub(crate) confirm_trust: bool,
    pub(crate) confirm_relaunch_all: bool,
    pub(crate) trust_result: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    pub(crate) relaunch_all_result: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    /// Hide requests whose JA4 differs from their process's first one.
    pub(crate) hide_ja4_differences: bool,
    /// While set the list shows these rows; capture, storage and details continue.
    paused: Option<Vec<RequestRow>>,
    /// Set by the view; the shell loads them because only it holds the request store.
    pub(crate) saved_requested: bool,
    pub(crate) saved: Option<Result<Vec<RequestMetadata>, String>>,
}

impl RequestsViewModel {
    pub(crate) fn is_paused(&self) -> bool {
        self.paused.is_some()
    }

    pub(crate) fn toggle_pause(&mut self, live: &[RequestRow]) {
        self.paused = if self.is_paused() { None } else { Some(live.to_vec()) };
    }

    /// The rows to list: frozen while paused, minus JA4 differences when hidden.
    pub(crate) fn visible_rows(&self, live: Vec<RequestRow>) -> Vec<RequestRow> {
        let rows = self.paused.clone().unwrap_or(live);
        if self.hide_ja4_differences {
            rows.into_iter().filter(|row| !row.ja4_outlier).collect()
        } else {
            rows
        }
    }
}
use crate::{
    common::domain::RequestMetadata,
    inspection::{Entry, Inspection},
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

/// Only the fields shown in the request list; bodies remain in the model.
#[derive(Clone)]
pub(crate) struct RequestRow {
    pub(crate) id: u64,
    pub(crate) at: i64,
    pub(crate) process: String,
    pub(crate) method: String,
    pub(crate) url: String,
    pub(crate) status: Option<u16>,
    pub(crate) websocket: bool,
    pub(crate) duration_ms: Option<u64>,
    pub(crate) ja4: Option<String>,
    pub(crate) ja4_outlier: bool,
}

impl From<&Entry> for RequestRow {
    fn from(entry: &Entry) -> Self {
        Self {
            id: entry.id,
            at: entry.at,
            process: entry.process.clone(),
            method: entry.method.clone(),
            url: entry.url.clone(),
            status: entry.status,
            websocket: entry.websocket,
            duration_ms: entry.duration_ms,
            ja4: entry.ja4.clone(),
            ja4_outlier: entry.ja4_outlier,
        }
    }
}

pub(crate) struct RequestsSnapshot {
    pub(crate) running: bool,
    pub(crate) error: Option<String>,
    pub(crate) history_error: Option<String>,
    pub(crate) cert_path: Option<PathBuf>,
    pub(crate) entries: Vec<RequestRow>,
}

pub(crate) fn snapshot(inspection: &Inspection) -> RequestsSnapshot {
    let state = inspection.state.lock().unwrap_or_else(|e| e.into_inner());
    RequestsSnapshot {
        running: state.running,
        error: state.message.clone(),
        history_error: state.history_error.clone(),
        cert_path: state.cert_path.clone(),
        entries: state.entries.iter().map(RequestRow::from).collect(),
    }
}

pub(crate) fn selected_entry(inspection: &Inspection, selected: Option<u64>) -> Option<Entry> {
    let id = selected?;
    inspection
        .state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entries
        .iter()
        .find(|entry| entry.id == id)
        .cloned()
}

pub(crate) fn start_proxy(inspection: &Inspection) -> Result<(), String> {
    let base = dirs::data_local_dir()
        .ok_or_else(|| "Could not find the local data directory.".to_owned())?;
    inspection.start(base.join("AppWatch"));
    Ok(())
}

pub(crate) fn result_message(result: &Arc<Mutex<Option<String>>>) -> Option<String> {
    result.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Execute a potentially slow command without blocking the window.
pub(crate) fn run_background(
    result: Arc<Mutex<Option<String>>>,
    pending: &str,
    operation: impl FnOnce() -> String + Send + 'static,
    finished: impl FnOnce() + Send + 'static,
) {
    *result.lock().unwrap_or_else(|e| e.into_inner()) = Some(pending.to_owned());
    std::thread::spawn(move || {
        let message = operation();
        *result.lock().unwrap_or_else(|e| e.into_inner()) = Some(message);
        finished();
    });
}

pub(crate) fn launch(executable: &str, arguments: &str) -> String {
    let args = arguments
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    crate::inspection::launch::launch_through_proxy(
        std::path::Path::new(executable.trim()),
        &args,
        &proxy_url(),
    )
    .map(|child| format!("Started process {child} through the proxy."))
    .unwrap_or_else(|error| error)
}

pub(crate) fn relaunch(pid: u32) -> String {
    crate::inspection::launch::relaunch_through_proxy(pid, &proxy_url())
        .map(|()| format!("Relaunched PID {pid} through the proxy."))
        .unwrap_or_else(|error| error)
}

pub(crate) fn relaunch_all() -> String {
    crate::inspection::launch::relaunch_open_apps_through_proxy(&proxy_url())
        .map(|(ok, failed)| format!("Relaunched {ok} applications; {failed} failed."))
        .unwrap_or_else(|error| error)
}

pub(crate) fn trust_certificate(path: &std::path::Path) -> String {
    crate::inspection::trust::trust_user_root(path)
        .map(|()| "Certificate trusted for this Windows user.".to_owned())
        .unwrap_or_else(|error| error)
}

fn proxy_url() -> String {
    format!("http://{}", crate::inspection::ADDRESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u64, ja4_outlier: bool) -> RequestRow {
        RequestRow {
            id,
            at: 0,
            process: "browser".into(),
            method: "GET".into(),
            url: String::new(),
            status: None,
            websocket: false,
            duration_ms: None,
            ja4: Some("t13d".into()),
            ja4_outlier,
        }
    }

    #[test]
    fn pause_freezes_the_list_and_hiding_differences_filters_it() {
        let mut vm = RequestsViewModel::default();
        let ids = |rows: Vec<RequestRow>| rows.iter().map(|row| row.id).collect::<Vec<_>>();
        vm.toggle_pause(&[row(1, false)]);
        assert!(vm.is_paused());
        assert_eq!(ids(vm.visible_rows(vec![row(1, false), row(2, true)])), [1]);
        vm.toggle_pause(&[]);
        assert_eq!(ids(vm.visible_rows(vec![row(1, false), row(2, true)])), [1, 2]);
        vm.hide_ja4_differences = true;
        assert_eq!(ids(vm.visible_rows(vec![row(1, false), row(2, true)])), [1]);
    }

    #[test]
    fn empty_inspection_has_no_rows_or_selected_detail() {
        let inspection = Inspection::default();
        let view = snapshot(&inspection);
        assert!(view.entries.is_empty());
        assert!(!view.running);
        assert!(selected_entry(&inspection, None).is_none());
        assert!(selected_entry(&inspection, Some(99)).is_none());
    }

    #[test]
    fn background_action_reports_the_result_before_notifying_the_view() {
        let result = Arc::new(Mutex::new(None));
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        run_background(
            result.clone(),
            "Working",
            || "Done".into(),
            move || sender.send(()).unwrap(),
        );
        receiver
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert_eq!(result_message(&result).as_deref(), Some("Done"));
    }
}
