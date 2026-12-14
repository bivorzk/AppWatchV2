use std::time::Duration;

use crate::{traffic::network::Connection, platform::ProcessEntry, traffic::ProcessTrafficRow};

/// The running-process snapshot behind the per-process list is refreshed at most this often.
pub(crate) const PROCESS_SNAPSHOT_REFRESH: Duration = Duration::from_secs(10);

/// A process row matches when the query is a substring of its name or of its PID.
pub(crate) fn process_matches(pid: u32, app: &str, query: &str) -> bool {
    query.is_empty() || app.to_lowercase().contains(query) || pid.to_string().contains(query)
}

/// The listed flows of one observed process: PID and app must both agree, so a PID
/// reused by another program never collects that program's connections.
pub(crate) fn connections_for_process<'a>(
    connections: &'a [Connection],
    process: &ProcessTrafficRow,
) -> Vec<&'a Connection> {
    connections
        .iter()
        .filter(|connection| {
            connection.pid == Some(process.pid)
                && connection
                    .app
                    .as_ref()
                    .is_some_and(|app| app == &process.app)
        })
        .collect()
}

/// One line of the per-process list: a running process, an observed one, or both.
pub(crate) struct ProcessListRow<'a> {
    pub(crate) pid: u32,
    /// Executable file name of a running process, or the attributed app name of an observed one.
    pub(crate) app: String,
    /// Live traffic when packets have been attributed to this process.
    pub(crate) traffic: Option<&'a ProcessTrafficRow>,
    /// Whether the latest process snapshot lists this PID under this name.
    pub(crate) running: bool,
}

/// The rail line under a process name: dashes rather than zeros while capture is down, and
/// an explicit "no observed traffic" for a running process nothing has been attributed to.
pub(crate) fn traffic_line(row: &ProcessListRow, unavailable: bool) -> String {
    if unavailable {
        return "↑ —   ↓ —   ·   — flows".to_owned();
    }
    match row.traffic {
        Some(traffic) => format!(
            "↑ {}/s   ↓ {}/s   ·   {} flows",
            super::format::bytes(traffic.upload_rate),
            super::format::bytes(traffic.download_rate),
            traffic.connections
        ),
        None => "No observed traffic".to_owned(),
    }
}

/// The running snapshot names the executable file (`chrome.exe`) while traffic attributes to
/// its file stem (`chrome`). Both must name the same executable, so a PID reused by another
/// program never borrows that program's traffic.
pub(crate) fn same_process(exe_name: &str, app: &str) -> bool {
    if exe_name.eq_ignore_ascii_case(app) {
        return true;
    }
    exe_name
        .rsplit_once('.')
        .is_some_and(|(stem, extension)| !extension.is_empty() && stem.eq_ignore_ascii_case(app))
}

/// Whether a row already stands for this running process, by PID and executable name.
fn is_listed(rows: &[ProcessListRow], entry: &ProcessEntry) -> bool {
    rows.iter()
        .any(|row| row.pid == entry.pid && same_process(&entry.exe_name, &row.app))
}

/// Every running process plus every observed one, one row per PID and executable: observed
/// traffic first (the snapshot already has the busiest first, and processes it no longer
/// lists stay distinct), then the running processes that have not transferred anything yet.
pub(crate) fn merge_processes<'a>(
    running: &[ProcessEntry],
    observed: &'a [ProcessTrafficRow],
) -> Vec<ProcessListRow<'a>> {
    let mut rows: Vec<ProcessListRow<'a>> = observed
        .iter()
        .map(|row| ProcessListRow {
            pid: row.pid,
            app: row.app.as_str().to_owned(),
            traffic: Some(row),
            running: running.iter().any(|entry| {
                entry.pid == row.pid && same_process(&entry.exe_name, row.app.as_str())
            }),
        })
        .collect();
    let mut idle: Vec<&ProcessEntry> = running
        .iter()
        .filter(|entry| !is_listed(&rows, entry))
        .collect();
    idle.sort_by_key(|entry| entry.exe_name.to_lowercase());
    rows.extend(idle.into_iter().map(|entry| ProcessListRow {
        pid: entry.pid,
        app: entry.exe_name.clone(),
        traffic: None,
        running: true,
    }));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::traffic::network::{ProcessId, Protocol};

    fn process_row(pid: ProcessId, app: &str) -> ProcessTrafficRow {
        ProcessTrafficRow {
            pid,
            app: crate::common::domain::AppName::new(app),
            sent: 1_000,
            received: 2_000,
            upload_rate: 10,
            download_rate: 20,
            connections: 1,
        }
    }

    fn connection(pid: Option<ProcessId>, app: Option<&str>) -> Connection {
        Connection {
            app: app.map(crate::common::domain::AppName::new),
            pid,
            flow: crate::traffic::network::FlowKey {
                protocol: Protocol::Tcp,
                local: "127.0.0.1:50000".parse().unwrap(),
                remote: "93.184.216.34:443".parse().unwrap(),
            },
            sent: 10,
            received: 20,
            last_seen: 1_700_000_000,
        }
    }

    #[test]
    fn process_rows_match_on_app_name_or_pid() {
        assert!(process_matches(4242, "Discord.exe", ""));
        assert!(process_matches(4242, "Discord.exe", "discord"));
        assert!(process_matches(4242, "Discord.exe", "4242"));
        assert!(process_matches(4242, "Discord.exe", "42"));
        assert!(!process_matches(4242, "Discord.exe", "chrome"));
        assert!(!process_matches(4242, "Discord.exe", "4243"));
    }

    fn running(pid: u32, exe_name: &str) -> ProcessEntry {
        ProcessEntry {
            pid,
            exe_name: exe_name.to_owned(),
        }
    }

    #[test]
    fn every_running_process_is_listed_even_without_traffic() {
        let rows = merge_processes(&[running(1, "idle.exe"), running(2, "other.exe")], &[]);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.running && row.traffic.is_none()));
        // Idle running processes follow the observed ones, alphabetically.
        let names: Vec<_> = rows.iter().map(|row| row.app.as_str()).collect();
        assert_eq!(names, ["idle.exe", "other.exe"]);
    }

    #[test]
    fn traffic_attaches_only_to_a_running_process_with_the_same_pid_and_executable() {
        let observed = vec![process_row(7, "chrome"), process_row(8, "chrome")];
        let rows = merge_processes(
            &[running(7, "Chrome.exe"), running(9, "other.exe")],
            &observed,
        );
        assert_eq!(rows.len(), 3, "both observed rows and the idle running one");

        let matched = rows
            .iter()
            .find(|row| row.pid == 7)
            .expect("pid 7 is listed");
        assert!(matched.running, "the executable file matches its stem");
        assert!(
            matched.traffic.is_some(),
            "its observed traffic is attached"
        );

        // Observed, but not in the snapshot: kept as its own row, still with its traffic.
        let observed_only = rows
            .iter()
            .find(|row| row.pid == 8)
            .expect("pid 8 is listed");
        assert!(!observed_only.running);
        assert!(observed_only.traffic.is_some());

        // Running, but never seen transferring: listed with no traffic at all.
        let idle = rows
            .iter()
            .find(|row| row.pid == 9)
            .expect("pid 9 is listed");
        assert!(idle.running);
        assert!(idle.traffic.is_none());
        assert_eq!(idle.app, "other.exe");
    }

    #[test]
    fn a_pid_reused_by_another_executable_keeps_both_processes_apart() {
        let (run, seen) = ([running(7, "new.exe")], [process_row(7, "old")]);
        let rows = merge_processes(&run, &seen);
        assert_eq!(rows.len(), 2, "the old occupant of the PID is not dropped");

        let observed = &rows[0];
        assert_eq!(observed.app, "old");
        assert!(!observed.running, "it is not claimed by the new occupant");
        assert!(observed.traffic.is_some());

        let current = &rows[1];
        assert_eq!(current.app, "new.exe");
        assert!(current.running);
        assert!(current.traffic.is_none(), "it borrows no traffic");
    }

    #[test]
    fn observed_processes_missing_from_the_snapshot_are_kept() {
        let seen = [process_row(5, "gone")];
        let rows = merge_processes(&[], &seen);
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].running);
        assert!(rows[0].traffic.is_some());
    }

    #[test]
    fn same_process_compares_the_executable_file_with_its_stem() {
        assert!(same_process("chrome.exe", "chrome"));
        assert!(same_process("Chrome.EXE", "chrome"));
        assert!(same_process("chrome.exe", "chrome.exe"));
        // Only the executable's own extension is stripped, never one inside the stem.
        assert!(same_process("my.app.exe", "my.app"));
        // A file named `my.app` is attributed by `file_stem`, which is `my`.
        assert!(same_process("my.app", "my"));
        assert!(!same_process("chrome.exe", "chromium"));
        assert!(!same_process("firefox.exe", "chrome"));
    }

    #[test]
    fn a_running_process_with_no_traffic_is_never_reported_as_zero_traffic() {
        let idle = merge_processes(&[running(3, "idle.exe")], &[]);
        assert_eq!(traffic_line(&idle[0], false), "No observed traffic");
        // Capture down: dashes, so no figure claims the network is idle.
        let seen = [process_row(7, "busy")];
        let observed = merge_processes(&[], &seen);
        assert_eq!(traffic_line(&observed[0], true), "↑ —   ↓ —   ·   — flows");
        assert_eq!(traffic_line(&idle[0], true), "↑ —   ↓ —   ·   — flows");
        assert!(traffic_line(&observed[0], false).contains("B/s"));
    }

    #[test]
    fn only_flows_of_the_selected_process_are_listed() {
        let selected = process_row(7, "a.exe");
        let other = process_row(8, "b.exe");
        let connections = vec![
            connection(Some(7), Some("a.exe")),
            // Same PID, different app: a reused PID must not borrow another process's flows.
            connection(Some(7), Some("b.exe")),
            connection(Some(8), Some("b.exe")),
            connection(None, None),
        ];
        let listed = connections_for_process(&connections, &selected);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].pid, Some(7));
        assert_eq!(
            listed[0].app.as_ref().map(|app| app.as_str()),
            Some("a.exe")
        );

        let listed = connections_for_process(&connections, &other);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].pid, Some(8));
    }
}
