use std::collections::BTreeMap;

use crate::{
    traffic::network::{Connection, Protocol},
    traffic::TrafficSnapshot,
};

/// Persistent state for the Network screen, independent of egui widgets.
#[derive(Default)]
pub(crate) struct NetworkViewModel {
    pub(crate) search: String,
    pub(crate) selected_app: Option<String>,
    pub(crate) action_message: Option<String>,
    pub(crate) pending_relaunch: String,
    pub(crate) process_search: String,
    pub(crate) selected_process: Option<(u32, String)>,
    pub(crate) request_filter: String,
    pub(crate) request_app: Option<String>,
    paused: Option<TrafficSnapshot>,
}

pub(crate) fn relaunch_application(name: &str) -> String {
    crate::inspection::launch::relaunch_application_through_proxy(
        name,
        &format!("http://{}", crate::inspection::ADDRESS),
    )
    .map(|_| format!("Relaunched {name} through the proxy."))
    .unwrap_or_else(|error| error)
}

/// The protocol group a flow is listed under.
pub(crate) fn connection_kind(protocol: &Protocol, remote_port: u16) -> &'static str {
    match (protocol, remote_port) {
        (Protocol::Tcp, 80) | (Protocol::Tcp, 8080) => "TCP :80 / :8080",
        (Protocol::Tcp, 443) => "TCP :443",
        (Protocol::Tcp, _) => "TCP",
        (Protocol::Udp, _) => "UDP",
        (Protocol::Quic, _) => "QUIC (likely)",
    }
}

/// Totals of one protocol group.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ProtocolTotals {
    pub(crate) sent: i64,
    pub(crate) received: i64,
    pub(crate) flows: usize,
}

pub(crate) fn protocol_totals(connections: &[&Connection]) -> BTreeMap<&'static str, ProtocolTotals> {
    let mut totals = BTreeMap::<&'static str, ProtocolTotals>::new();
    for connection in connections {
        let entry = totals
            .entry(connection_kind(
                &connection.flow.protocol,
                connection.flow.remote.port(),
            ))
            .or_default();
        entry.sent += connection.sent;
        entry.received += connection.received;
        entry.flows += 1;
    }
    totals
}

impl NetworkViewModel {
    pub(crate) fn is_paused(&self) -> bool {
        self.paused.is_some()
    }

    pub(crate) fn toggle_pause(&mut self, current: &TrafficSnapshot) {
        self.paused = if self.is_paused() {
            None
        } else {
            Some(current.clone())
        };
    }

    /// Keep warnings live even when the displayed traffic figures are frozen.
    pub(crate) fn display_snapshot(&self, current: TrafficSnapshot) -> TrafficSnapshot {
        match &self.paused {
            None => current,
            Some(paused) => {
                let mut display = paused.clone();
                display.error = current.error;
                display.history_warning = current.history_warning;
                display
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{common::domain::AppName, traffic::AppTrafficRow};

    #[test]
    fn flows_are_grouped_by_protocol_and_port() {
        assert_eq!(connection_kind(&Protocol::Tcp, 443), "TCP :443");
        assert_eq!(connection_kind(&Protocol::Tcp, 8080), "TCP :80 / :8080");
        assert_eq!(connection_kind(&Protocol::Udp, 53), "UDP");
        assert!(protocol_totals(&[]).is_empty());
    }

    fn snapshot_with_sent(sent: i64) -> TrafficSnapshot {
        TrafficSnapshot {
            apps: vec![AppTrafficRow {
                app: AppName::new("browser"),
                sent,
                received: 0,
                upload_rate: 0,
                download_rate: 0,
                connections: 0,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn pause_freezes_figures_but_keeps_warnings_current_and_resume_restores_live_data() {
        let mut vm = NetworkViewModel::default();
        let mut first = snapshot_with_sent(10);
        first.error = Some("first".into());
        vm.toggle_pause(&first);
        let mut latest = snapshot_with_sent(30);
        latest.history_warning = Some("storage".into());
        let display = vm.display_snapshot(latest.clone());
        assert!(vm.is_paused());
        assert_eq!(display.apps[0].sent, 10);
        assert_eq!(display.error, None);
        assert_eq!(display.history_warning.as_deref(), Some("storage"));
        vm.toggle_pause(&latest);
        assert!(!vm.is_paused());
        let resumed = vm.display_snapshot(latest);
        assert_eq!(resumed.apps[0].sent, 30);
    }
}
