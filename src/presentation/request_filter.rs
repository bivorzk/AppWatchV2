use crate::inspection::{Entry, Inspection};

pub(crate) fn snapshot(inspection: &Inspection) -> Vec<RequestSummary> {
    inspection
        .state
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .entries
        .iter()
        .filter(|entry| !entry.method.is_empty())
        .map(RequestSummary::from)
        .collect()
}

/// The requests that survive the application search and the field filter, grouped by app.
pub(crate) struct RequestGroups {
    pub(crate) matched: Vec<RequestSummary>,
    /// Distinct applications of `matched`, sorted.
    pub(crate) apps: Vec<String>,
    /// The selected app if it still has requests, else the first one.
    pub(crate) active: Option<String>,
    /// Whether a search or filter is hiding requests.
    pub(crate) narrowed: bool,
}

pub(crate) fn group_requests(
    entries: &[RequestSummary],
    search: &str,
    filter: &str,
    selected: Option<&str>,
) -> RequestGroups {
    let query = search.trim().to_lowercase();
    let matched: Vec<RequestSummary> = entries
        .iter()
        .filter(|entry| {
            entry.process.to_lowercase().contains(&query) && matches_filter(entry, filter)
        })
        .cloned()
        .collect();
    let mut apps: Vec<String> = matched.iter().map(|entry| entry.process.clone()).collect();
    apps.sort();
    apps.dedup();
    let active = selected
        .filter(|selected| apps.iter().any(|app| app == selected))
        .map(str::to_owned)
        .or_else(|| apps.first().cloned());
    RequestGroups {
        matched,
        apps,
        active,
        narrowed: !query.is_empty() || !filter.trim().is_empty(),
    }
}

#[derive(Clone)]
pub(crate) struct RequestSummary {
    pub(crate) at: i64,
    pub(crate) process: String,
    pub(crate) method: String,
    pub(crate) url: String,
    pub(crate) status: Option<u16>,
    /// Host part of the request target: the URL authority, or the Host header when the URL has none.
    pub(crate) host: String,
    /// The port written on the request, or the default for its scheme.
    pub(crate) port: Option<u16>,
    /// Lowercase scheme: the URL's when it carries one, otherwise the connection's.
    pub(crate) protocol: String,
    pub(crate) ja4: Option<String>,
}

impl From<&Entry> for RequestSummary {
    fn from(entry: &Entry) -> Self {
        let (host, port, protocol) =
            request_target(&entry.url, &entry.headers, entry.websocket, entry.tls);
        Self {
            at: entry.at,
            process: entry.process.clone(),
            method: entry.method.clone(),
            url: entry.url.clone(),
            status: entry.status,
            host,
            port,
            protocol,
            ja4: entry.ja4.clone(),
        }
    }
}

/// Host, port and scheme of a captured request: from the URL when it carries an authority,
/// from the Host header when it does not, and from the connection when neither does.
pub(crate) fn request_target(
    url: &str,
    headers: &[(String, String)],
    websocket: bool,
    tls: bool,
) -> (String, Option<u16>, String) {
    let scheme = url_scheme(url).unwrap_or_default();
    let (url_host, url_port) = url_authority(url).map(split_authority).unwrap_or_default();
    let (header_host, header_port) = header_value(headers, "host")
        .or_else(|| header_value(headers, ":authority"))
        .map(|value| split_authority(value.trim()))
        .unwrap_or_default();
    let host = if url_host.is_empty() {
        header_host
    } else {
        url_host
    };
    let protocol = protocol_for(scheme, websocket, tls);
    let port = url_port.or(header_port).or_else(|| default_port(&protocol));
    (host, port, protocol)
}

fn url_scheme(url: &str) -> Option<&str> {
    let (scheme, _) = url.split_once("://")?;
    let valid = !scheme.is_empty()
        && scheme.starts_with(|character: char| character.is_ascii_alphabetic())
        && scheme.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
        });
    valid.then_some(scheme)
}

fn url_authority(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    (!authority.is_empty()).then_some(authority)
}

/// Splits `user@host:port`, with bracketed IPv6, into a host and an explicit port.
fn split_authority(authority: &str) -> (String, Option<u16>) {
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, tail)| tail);
    if let Some(rest) = host_port.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').unwrap_or((rest, ""));
        return (
            host.to_owned(),
            tail.strip_prefix(':').and_then(|port| port.parse().ok()),
        );
    }
    match host_port.split_once(':') {
        Some((host, port)) => (host.to_owned(), port.parse().ok()),
        None => (host_port.to_owned(), None),
    }
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// The scheme of a tunnelled or origin-form request, which carries no URL scheme of its own:
/// the TLS handshake proves HTTPS, and an upgrade header proves a websocket.
pub(crate) fn protocol_for(scheme: &str, websocket: bool, tls: bool) -> String {
    let base = if scheme.is_empty() {
        if tls { "https" } else { "http" }
    } else {
        scheme
    };
    let base = base.to_lowercase();
    if websocket {
        return match base.as_str() {
            "https" | "wss" => "wss",
            _ => "ws",
        }
        .to_owned();
    }
    base
}

fn default_port(protocol: &str) -> Option<u16> {
    match protocol {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        _ => None,
    }
}

/// Fields the request filter understands, in the order they are offered.
const FILTER_KEYS: [&str; 8] = [
    "process", "host", "method", "status", "protocol", "ip", "port", "ja4",
];

/// Rejects a filter the request list cannot honour, so a typo is reported instead of hiding everything.
pub(crate) fn validate_filter(filter: &str) -> Result<(), String> {
    for token in filter
        .split_whitespace()
        .filter(|token| token.contains(':'))
    {
        let (key, value) = token.split_once(':').unwrap_or_default();
        if !FILTER_KEYS.contains(&key.to_lowercase().as_str()) {
            let keys = FILTER_KEYS
                .iter()
                .map(|key| format!("{key}:"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!("Unknown filter ‘{key}’. Try {keys}."));
        }
        if matches!(key.to_lowercase().as_str(), "status" | "port") && value.parse::<u16>().is_err()
        {
            return Err(format!("‘{value}’ is not a valid {key} number."));
        }
    }
    Ok(())
}

/// Every whitespace-separated term must hold; a term without a field searches the whole request.
pub(crate) fn matches_filter(entry: &RequestSummary, filter: &str) -> bool {
    if filter.trim().is_empty() {
        return true;
    }
    let status = entry
        .status
        .map_or_else(String::new, |status| status.to_string());
    let searchable = format!(
        "{} {} {} {} {} {} {}",
        entry.process,
        entry.method,
        entry.url,
        entry.host,
        entry.protocol,
        status,
        entry.ja4.as_deref().unwrap_or_default()
    )
    .to_lowercase();
    filter.split_whitespace().all(|token| {
        let token = token.to_lowercase();
        let Some((key, value)) = token.split_once(':') else {
            return searchable.contains(&token);
        };
        match key {
            "process" => entry.process.to_lowercase().contains(value),
            "host" => entry.host.to_lowercase().contains(value),
            "method" => entry.method.eq_ignore_ascii_case(value),
            "status" => entry
                .status
                .is_some_and(|status| status.to_string() == value),
            "protocol" => entry.protocol.contains(value),
            // A request records no resolved remote IP, so ip: only matches a host the
            // request itself wrote as an address, in its URL or its Host header.
            "ip" => {
                entry.host.parse::<std::net::IpAddr>().is_ok()
                    && entry.host.to_lowercase().contains(value)
            }
            "port" => entry.port.is_some_and(|port| port.to_string() == value),
            "ja4" => entry
                .ja4
                .as_ref()
                .is_some_and(|ja4| ja4.to_lowercase().contains(value)),
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn summary() -> RequestSummary {
        let (host, port, protocol) = request_target(
            "https://example.com:8443/api?v=1",
            &headers(&[("host", "example.com:8443")]),
            false,
            true,
        );
        RequestSummary {
            at: 1_700_000_000,
            process: "Discord.exe".to_owned(),
            method: "GET".to_owned(),
            url: "https://example.com:8443/api?v=1".to_owned(),
            status: Some(200),
            host,
            port,
            protocol,
            ja4: Some("t13d1516h2_0123_4567".to_owned()),
        }
    }

    #[test]
    fn request_target_reads_the_url_authority_and_falls_back_to_the_host_header() {
        let (host, port, protocol) =
            request_target("https://user@example.com:8443/a?b=1", &[], false, true);
        assert_eq!(host, "example.com");
        assert_eq!(port, Some(8443));
        assert_eq!(protocol, "https");

        // An origin-form request carries neither scheme nor authority in its URL.
        let (host, port, protocol) = request_target(
            "/api",
            &headers(&[("Host", "example.com:8080")]),
            false,
            false,
        );
        assert_eq!(host, "example.com");
        assert_eq!(port, Some(8080));
        assert_eq!(protocol, "http");

        // Without an explicit port, the scheme's default is the port that was dialled.
        let (host, port, protocol) =
            request_target("/api", &headers(&[("host", "example.com")]), false, true);
        assert_eq!(host, "example.com");
        assert_eq!(port, Some(443));
        assert_eq!(protocol, "https");

        let (host, port, protocol) = request_target("http://[::1]/x", &[], false, false);
        assert_eq!(host, "::1");
        assert_eq!(port, Some(80));
        assert_eq!(protocol, "http");
    }

    #[test]
    fn protocol_falls_back_to_the_connection_when_the_url_has_no_scheme() {
        assert_eq!(protocol_for("", false, true), "https");
        assert_eq!(protocol_for("", true, true), "wss");
        assert_eq!(protocol_for("", true, false), "ws");
        assert_eq!(protocol_for("", false, false), "http");
        assert_eq!(protocol_for("https", true, true), "wss");
    }

    #[test]
    fn filter_combines_field_terms_and_rejects_unusable_ones() {
        let entry = summary();
        assert!(validate_filter("process:Discord.exe method:get status:200").is_ok());
        let unknown = validate_filter("owner:me").unwrap_err();
        assert!(unknown.contains("Unknown filter"));
        assert!(unknown.contains("ja4:"));
        assert!(validate_filter("status:not-a-number").is_err());
        assert!(validate_filter("port:not-a-number").is_err());

        assert!(matches_filter(
            &entry,
            "process:discord method:get status:200 port:8443 protocol:https host:example ja4:t13"
        ));
        assert!(!matches_filter(&entry, "method:post"));
        assert!(!matches_filter(&entry, "status:500"));
        assert!(!matches_filter(&entry, "port:443"));
        assert!(!matches_filter(&entry, "owner:me"));
        // A term without a field searches the request as a whole.
        assert!(matches_filter(&entry, "discord.exe"));
        assert!(matches_filter(&entry, "/api"));
        assert!(matches_filter(&entry, ""));
    }

    #[test]
    fn ip_filter_matches_only_hosts_written_as_addresses() {
        let mut entry = summary();
        assert!(!matches_filter(&entry, "ip:93.184"));
        entry.host = "93.184.216.34".to_owned();
        assert!(matches_filter(&entry, "ip:93.184"));
        assert!(!matches_filter(&entry, "ip:192.168"));
    }

    #[test]
    fn pending_status_matches_no_status_filter() {
        let mut entry = summary();
        entry.status = None;
        assert!(!matches_filter(&entry, "status:200"));
        assert!(!matches_filter(&entry, "status:"));
        entry.status = Some(503);
        assert!(matches_filter(&entry, "status:503"));
    }

    #[test]
    fn a_tunnelled_request_classified_from_the_connection_flag_keeps_its_tls_scheme() {
        // `Entry::tls` reaches this classification, so a TLS tunnel without a URL scheme
        // must still be reported as https, and the same request without it as http.
        let (_, _, protocol) =
            request_target("/api", &headers(&[("host", "example.com")]), false, true);
        assert_eq!(protocol, "https");
        let (_, _, protocol) =
            request_target("/api", &headers(&[("host", "example.com")]), false, false);
        assert_eq!(protocol, "http");
        // A websocket upgrade wins over the scheme, as it does for a request with one.
        let (_, _, protocol) = request_target("", &headers(&[("host", "example.com")]), true, true);
        assert_eq!(protocol, "wss");
    }

    #[test]
    fn grouping_keeps_the_selected_app_only_while_it_still_has_requests() {
        let mut other = summary();
        other.process = "Alpha.exe".to_owned();
        let entries = [summary(), other];
        let all = group_requests(&entries, "", "", Some("Discord.exe"));
        assert_eq!(all.apps, ["Alpha.exe", "Discord.exe"]);
        assert_eq!(all.active.as_deref(), Some("Discord.exe"));
        assert!(!all.narrowed);
        let narrowed = group_requests(&entries, "alpha", "", Some("Discord.exe"));
        assert_eq!(narrowed.matched.len(), 1);
        assert_eq!(narrowed.active.as_deref(), Some("Alpha.exe"));
        assert!(narrowed.narrowed);
    }
}
