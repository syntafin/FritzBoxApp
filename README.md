# FritzBoxApp

FritzBoxApp is a Windows desktop application built with Tauri 2, Rust, and Vue 3 for monitoring and managing a FRITZ!Box on your local network.

This repository is a standalone clone of [Syntafin's original FritzBoxApp project](https://github.com/syntafin/FritzBoxApp). It is not a GitHub fork. The original project and its creator are credited below; changes described here are maintained in this repository.

## Credit and origin

The original application was created by [Syntafin](https://github.com/syntafin). This clone builds on that project's application structure and features. Please refer to the [original repository](https://github.com/syntafin/FritzBoxApp) for its history and upstream changes.

## Features

- **Internet and traffic:** Connection status, public IP address, uptime, line capacity, live throughput (every two seconds), and long-term statistics stored locally in SQLite (day, week, month, three months, and year).
- **Home network and Wi-Fi:** Known and active devices, search and filters, Wake-on-LAN, controls for the 2.4 GHz, 5 GHz, and guest Wi-Fi networks, and a scannable Wi-Fi QR code.
- **Smart Home:** Device cards for DECT ULE, HAN-FUN, and Zigbee devices, with controls and readings for switch state, temperature, current power, total energy, line voltage, and battery level where supported.
- **Telephony:** Live call notifications through the optional Call Monitor (port `1012`), searchable call history, phone book, and answering-machine messages with playback and message management.
- **DNS ad blocking:** Manage the FRITZ!Box DNS filter entirely in the app: enable or disable filtering, add, rename, enable/disable, or remove blocklist URLs (the box fetches them automatically), set the automatic update interval, review query statistics, and maintain allowed/blocked domain exceptions.
- **System:** FRITZ!Box information, FRITZ!OS update status, searchable event log, and an optional recurring router restart schedule in hours. Scheduled restarts are off by default and require a FRITZ!Box user with configuration permission.
- **Application monitoring:** Per-application traffic and change tracking, with local history and optional desktop notifications.
- **Desktop integration:** System tray, Windows startup option, password storage in the Windows Credential Manager through `keyring`, and light or dark appearance based on the system setting.
- **English interface:** The application UI is presented in English.

## Changes in this standalone clone

Compared with the upstream project, this repository includes an English-first interface, a DNS ad-blocking view, and compatibility fixes for FRITZ!Box responses that close TLS connections without a conventional response body. It also includes the recurring router restart schedule and application traffic and change monitoring.

The compatibility work has been checked against a **FRITZ!Box 6660 Cable running FRITZ!OS 8.51**. Some FRITZ!Box interfaces are undocumented or vary by model and firmware, so individual features may behave differently on other devices or software versions.

## FRITZ!Box requirements

1. **Enable TR-064:** In the FRITZ!Box interface, open *Home Network → Network → Network Settings* and enable **Allow access for applications**.
2. **Grant user permissions:** The FRITZ!Box user configured in the app needs the permissions required by the features you use, such as FRITZ!Box settings, Smart Home, and telephony or voicemail.
3. **Enable live call monitoring (optional):** Dial `#96*5*` once from a connected phone. To disable it, dial `#96*4*`.
4. **Automatic router restart (optional):** The configured FRITZ!Box user must have permission to change FRITZ!Box settings. The schedule is disabled by default. The app must be running when a restart is due; if it is closed at that time, that restart is skipped and the schedule resumes when the app is opened again. The network will be unavailable while the router reboots.

## Local development

Requirements: [Rust stable](https://rustup.rs/) and [Node.js 22 or later](https://nodejs.org/).

```powershell
npm install
npm run tauri dev
```

If PowerShell blocks the `npm.ps1` script, use `npm.cmd` instead.

### Build and checks

```powershell
npm run build
cargo check --workspace
```

The GitHub Actions CI workflow also runs the Rust unit tests for `fritz-api` and `fritz-store`.

## Keeping this clone up to date

Add the original repository as an `upstream` remote, fetch its changes, review them, and merge when appropriate:

```powershell
git remote add upstream https://github.com/syntafin/FritzBoxApp.git
git fetch upstream
git log --oneline HEAD..upstream/main
git merge upstream/main
```

Review each upstream change before merging because this clone contains custom changes that may conflict with later upstream work.

## Releases and app updates

The repository includes three GitHub Actions workflows:

- **CI** (`.github/workflows/ci.yml`) builds and type-checks the frontend, runs Rust unit tests, and checks the Rust workspace on pushes to `main` and pull requests.
- **Collector image** (`.github/workflows/docker-server.yml`) builds and publishes the 24/7 collector server for `linux/amd64` and `linux/arm64` to GitHub Container Registry when relevant files change on `main`, or when manually started.
- **Release** (`.github/workflows/release.yml`) builds Windows NSIS and MSI installers when a `v*` tag is pushed, or when manually started. Signed Tauri updater artifacts require the `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` repository secrets.

The current Tauri updater configuration still points to Syntafin's signed upstream release feed. Installing an upstream update replaces this clone's application binary with the upstream build, so it will not include this repository's custom changes. Publishing updates for this clone requires configuring its own release endpoint, public key, and signing secrets. Private GitHub releases also need an update delivery method that can authenticate to the repository.
