# Developing Thermal Eye

## Building

You need Rust, the .NET 10 SDK and
[Inno Setup 6](https://jrsoftware.org/isinfo.php) (`winget install JRSoftware.InnoSetup`).

```powershell
cargo test
dotnet run --project tests/sensors
.\build.ps1
```

`build.ps1` puts the app and installer in `dist`. Running `dist\thermal-eye.exe` directly
works too, but it asks for permission each launch, because the scheduled task only
serves the copy in Program Files. Start it with `--no-elevate` to skip the prompt and run
with limited sensors.

Every push is also built and tested by [GitHub Actions](../.github/workflows/build.yml),
which keeps the installer as a downloadable artifact. It then
[updates the latest release](../.github/try-installer.ps1) with it, waits for readings,
crashes and hangs the helper to see it replaced, and uninstalls to see that nothing stays.

## Layout

| Path | Purpose |
| --- | --- |
| `src/app.rs` | The widget: title bar, notices, graph panel, window size |
| `src/app_table.rs` | The table, and what an opened row shows |
| `src/app_power.rs` | The power row, and the energy of each day |
| `src/app_settings.rs` | The settings panel |
| `src/graph.rs` | History plot |
| `src/controls.rs` | Buttons, switches and other things to click |
| `src/theme.rs` | Colours, type sizes, icons and drawing helpers |
| `src/tray.rs` | The temperature in the notification area |
| `src/model.rs` | Turns the raw sensor list into components |
| `src/history.rs` | Time series and statistics |
| `src/energy.rs` | Energy used by day |
| `src/record.rs` | Saves readings and energy on disk |
| `src/past.rs` | Reads the saved readings back at the start |
| `src/day.rs` | Dates |
| `src/bridge.rs` | Keeps the helper running, reads its pipe |
| `src/launcher.rs` | Starts the helper when it runs as administrator |
| `src/autostart.rs` | The scheduled task and Start with Windows |
| `src/letters.rs` | Which letters the drives have |
| `src/driver.rs` | Checks for PawnIO, its version, and a new graphics driver |
| `src/update.rs` | Finds, downloads and starts updates |
| `src/manifest.rs` | The signed description of a release |
| `src/logfile.rs` | The log, and removing personal details from it |
| `src/diagnostics.rs` | The report behind Copy details |
| `src/topology.rs` | Core and L3 layout from Windows |
| `sensors/` | C# helper around LibreHardwareMonitorLib |
| `installer/` | Inno Setup script |
| `examples/release_signing.rs` | Creates the signing key and signs releases |
| `tests/reports/` | What **Copy details** says on other PCs, used by the tests |
| `tests/sensors/` | Tests of how the helper reads devices, with made-up ones |
| `tools/make_icons.py` | Generates the icons from `assets/logo-source.webp` |

Why a C# helper in a Rust app: reading these sensors means knowing the register layouts
of each CPU, Super I/O chip and DIMM sensor, and LibreHardwareMonitor is the maintained
source of that knowledge.

## Security rules

The helper runs as administrator without a prompt, which sets some firm limits:

- **It takes no input from the UI.** Data only flows out of it, over a pipe the UI owns,
  and it exits when the UI closes. The pipe client refuses impersonation.
- **It writes no files.** A file in a user-writable folder can be redirected, so it
  reports problems through the pipe and the UI writes the log.
- **The scheduled task only ever points into Program Files.** Registration refuses to
  run from anywhere else, so ordinary programs cannot replace what it runs.
- **It plays no part in updates.** Installing is always a click and a UAC prompt.

## Hardware you don't have

A report from **Copy details** is enough to see what someone else sees: it names every
sensor with its reading, and says how the cores are laid out. When one comes in:

1. Save it in `tests/reports/`, without anything its owner would rather keep.
2. Add a test to `src/model_tests.rs` that calls `replay` on it, like the ones there, and
   says what the widget should show.
3. Fix `src/model.rs` until it does.

The first three are made up from the sensor names in LibreHardwareMonitor's source, as their
first line says. Replace each when a real one arrives.

A sensor that the app can't name is listed but not counted, because it could be anything: a
distance to the limit, or an input with nothing connected.

## Working on the UI

The UI tests run the real widget headlessly and click through it, in `src/app_tests.rs`.
One of them checks that no text overlaps or leaves the window, in every layout.

A few rules keep the look together:

- **Colour means something.** Amber and red are only for what is too warm or wrong, with
  words or an icon beside them once it lasts. The other colours belong to lines on the graph.
- **Every sensor has its own limit,** which `src/model.rs` takes from the hardware or its
  maker. Where neither gives one it is `typical`, and the UI says "about". Rows and the tray
  go by the sensor closest to its limit, which is not always the hottest.
- **A total names what is in it.** The power row says "CPU and GPU only", because most of a PC
  has no sensor for what it draws.
- **A notice says what is missing and offers what helps.** What people can do without closes
  for good, and leaves its button beside **Sensor access** in Settings. An update has a line
  of its own, so nothing hides it.
- **Colours and sizes come from `src/theme.rs`.** Text there is readable (4.5:1 or better)
  on every background, and the component colours stay apart with any kind of colour vision.
- **Controls come from `src/controls.rs`,** which gives each a name for screen readers and
  an outline when reached with Tab. Text that is only painted needs `read_out` or
  `describe` to be heard.

To run the app without elevating each time, capture real data once from an elevated
prompt and replay it:

```powershell
.\dist\thermal-eye-sensors.exe --record capture.ndjson --seconds 300
.\dist\thermal-eye.exe --replay capture.ndjson
```

`thermal-eye-sensors.exe --dump sensors.txt` lists everything the library can see, and
the `THERMAL_EYE_CONFIG` environment variable points the app at a different settings file.

## Releasing

1. Set the new `version` in `Cargo.toml`, put it with its date at the top of `CHANGELOG.md`,
   and merge that to `prod`. What was listed there as unreleased goes out too, so move it
   under the new version.
2. Wait for GitHub to build and try it.
3. Run `.\release.ps1` on the PC with the signing key.

That takes the installer which GitHub built from `prod`, so that anyone can check what went
into it, signs it for the updater, and publishes it with its part of the changelog.

Installed copies read `update.json` from the latest release, and **What's new** links to
the `v<version>` tag, so keep that name and do not mark it as a pre-release. Keep to plain
numbers too: a copy numbered `1.0.0-rc.1` would never be offered `1.0.0`. The repository
must be public, or installed copies cannot reach it.

### The signing key

Updates are signed with a private key at `%USERPROFILE%\.thermal-eye\update-signing.key`,
and the matching public key is built into the app from `assets/update-public-key.txt`.

- **Keep a backup** somewhere safe and offline. If it is lost, existing installs can no
  longer be updated, and everyone has to reinstall by hand.
- **Never** commit it or add it to CI. Whoever holds it can send code to every user as
  administrator.

To create a key on a new checkout: `cargo run --example release_signing -- keygen`. This
refuses to replace an existing key, because a new key cuts existing users off.

### Testing an update

`THERMAL_EYE_UPDATE_BASE` points the app at another folder of releases, such as a local
web server. Signatures are still required, so this cannot be used to bypass them: with the
signing key present, `build.ps1` writes `dist\update.json` too. The first check happens 30
seconds after launch.
