# AppWatch v2

> A Windows app-activity tracker, per-process network monitor and local
> HTTP(S) inspection tool built with Rust, egui, WinDivert, hudsucker and SQLite.

AppWatch stores activity and captured request metadata locally. Requests sent
through its proxy are forwarded to their destination servers.

![AppWatch app activity screenshot](assets/apps.png)

## Features

- Track foreground time, running time and sessions per application
- View activity as a 24-hour timeline, or for today, the last 7 days or all time
- Monitor network traffic by running process, with live upload and download rates
- Observe TCP, UDP and QUIC traffic and browse saved connections
- Inspect HTTP requests and, with a trusted local certificate, HTTPS requests
- Use a persistent local certificate authority (CA)
- Calculate JA4 TLS fingerprints, and flag or hide those that differ from a
  process's first fingerprint
- Launch or relaunch an application through the proxy, including Chromium,
  Electron, CEF, Qt WebEngine and WebView2 apps
- Pause the request list, filter it (`process:`, `host:`, `method:`, `status:`,
  `protocol:`, `ip:`, `port:`, `ja4:`) and reopen saved request history
- Browse the SQLite schema as an interactive diagram and copy it as Mermaid
- Read Windows boot, shutdown and application-crash events
- Tray icon: closing the window hides it instead of quitting, until you choose Quit

## Screenshots

### Timeline

![Activity timeline](assets/timeline.png)

### Request inspection

![Request inspection](assets/requests.png)

### Database

![Database diagram](assets/database.png)

The activity and database screenshots use generated sample data. The Requests
screenshot shows example proxy traffic and the certificate path on the machine
used to capture it. The network screenshot is left out because live capture
needs administrator rights.

## How It Works

AppWatch combines foreground-window tracking, packet capture and a local
HTTP(S) proxy.

The activity tracker samples the foreground window and input state once a
second. Idle time is excluded from active time, and long gaps split sessions.
WinDivert captures
network packets and AppWatch associates them with running Windows processes, so
per-process traffic statistics work without applications using the proxy.

HTTP(S) inspection is separate. An application must use the AppWatch proxy
before its requests and responses can be inspected.

```text
Target application
        |
        +-- Raw network traffic --> WinDivert --> Process attribution
        |
        +-- HTTP(S) traffic -----> AppWatch proxy --> Remote server
                                      |
                                      +--> Request and response inspection

Foreground window + input state --> Activity tracker --+
Process attribution ---------------------------------+--> SQLite (local)
Request metadata ------------------------------------+
```

## Requirements

- Windows 10 or 11
- Administrator privileges for WinDivert packet capture
- A Rust toolchain when building from source
- The AppWatch CA certificate trusted for HTTPS inspection

## Usage

1. Launch AppWatch. Activity tracking and the request proxy start right away.
   Start it as administrator to enable TCP, UDP and QUIC packet capture.
2. Open **Apps** and **Timeline** to see how you spend your time, and
   **Network** for per-process traffic.
3. Open **Requests** and choose **Trust HTTPS certificate...** after reading the
   security warning.
4. Point the target application at the proxy, `http://127.0.0.1:8888`, or
   relaunch it through the proxy from the Requests tab.

### Command Line

Applications can also be launched through the proxy from the command line:

```powershell
AppWatchV2.exe launch "C:\Path\To\app.exe" [args...]  # launch an executable through the proxy
AppWatchV2.exe relaunch <pid>                          # restart a running process through the proxy
```

The AppWatch GUI must be running for the proxy to be online; the command line
only configures and starts the target application.

## Chromium-based Applications

When relaunching an application through the proxy, AppWatch checks the
executable's directory and its immediate subdirectories for Chromium, Electron
or CEF files. Detected applications receive `--proxy-server` and
`--disable-quic` command-line switches.

Qt WebEngine is detected through `Qt5WebEngineCore.dll` or `Qt6WebEngineCore.dll`
and receives its flags through `QTWEBENGINE_CHROMIUM_FLAGS`. WebView2 is detected
through `WebView2Loader.dll` and receives them through
`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`.

Detection is best-effort because applications can package or configure these
runtimes differently.

## HTTPS Inspection

AppWatch uses a locally generated CA to inspect HTTPS traffic passing through
its proxy. The CA's private key is encrypted with Windows user-bound DPAPI and
stored, together with the public certificate, under `%LOCALAPPDATA%\AppWatch`
so the trusted certificate stays valid after a restart.

The CA must be explicitly trusted from the Requests tab. Trusting it allows
AppWatch to decrypt HTTPS traffic for the current Windows user. Only enable
this on a device you control, and remove the certificate from the Windows
trusted root store when you no longer use HTTPS inspection.

Applications using certificate pinning may reject the generated certificates
and cannot be inspected through this proxy.

## Privacy

- Activity and captured request metadata are stored in the local database at
  `%LOCALAPPDATA%\AppWatch\appwatch.db`; the local CA files are stored alongside it
- Requests sent through the proxy still go to their intended remote servers
- Request URLs and other metadata are saved; headers and body previews stay in
  memory only and may contain sensitive data
- Common credential headers are redacted, but query strings, other headers and
  bodies can still contain passwords, tokens or personal data. Clear the list
  when you are done.
- The proxy listens only on localhost, but other local processes can connect to
  it while it is running

## Limitations

- Windows only
- Live traffic capture needs administrator rights
- HTTP/3 and QUIC payloads cannot be decrypted
- HTTPS inspection requires the target application to use the AppWatch proxy
- JA4 fingerprints exist only for TLS connections that reach the proxy
- WebSocket text and binary messages are shown as bounded, in-memory previews;
  connections passed through without interception cannot be inspected
- Applications using certificate pinning may reject intercepted HTTPS traffic
- Some applications ignore proxy configuration
- Relaunching force-closes the process and starts it without its original
  arguments; save any work first
- Protocols other than HTTP(S) can be observed at the network level, but their
  application payloads are not decoded

## Project Layout

AppWatch follows MVVM with a repository layer, so the UI never touches the
database directly.

```text
src/
  ui/            egui drawing only, one file per tab
  presentation/  view models: state and behaviour of each tab
  common/        domain types and the repository traits (ports)
  storage/       SQLite repositories, the only code that uses rusqlite
  activity/      foreground, idle and running-app tracking
  traffic/       packet capture, flows and per-process attribution
  inspection/    local proxy, CA trust, launch through proxy, request history
  platform/      Windows APIs: event log, sockets, icons, tray
```

## Building

```powershell
git clone https://github.com/bivorzk/AppWatchV2.git
cd AppWatchV2
cargo build --release
cargo run --release
```

Run the tests with `cargo test`.
