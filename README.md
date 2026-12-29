<p align="center">
  <img src="assets/icon.png" width="96" alt="">
</p>

<h1 align="center">Thermal Eye</h1>

<p align="center">
  A small, modern temperature monitor for Windows.<br>
  CPU, GPU, RAM, drives and motherboard at a glance, in one tidy widget.
</p>

<p align="center">
  <a href="https://github.com/H3katonkheir/thermal-eye/releases/latest"><strong>Download the latest version</strong></a>
</p>

<p align="center">
  <img src="assets/screenshot.png" width="524" alt="Thermal Eye showing the temperatures and usage of each component, above a history graph">
</p>

## What it does

- **Every component in one place:** average temperature, the hottest and coolest
  sensors now and over time, and current usage, for your CPU, graphics card, RAM,
  drives and motherboard. Each drive also shows its used and free space.
- **History graph:** click the circle at the end of a row to put it on the graph, from
  whole components down to a single core or sensor, over anything from the last minute to
  the last 24 hours. Point at the graph to read out any moment.
- **Every core:** open the CPU row to see how busy each core is, with its clock, and its
  power or temperature, grouped by die.
- **Compact view:** a small window that stays out of the way, and can stay on top.
- **In the tray:** the highest reading sits by the clock, with every component in its
  tooltip. A part that gets too warm takes its place, in amber or red. Click it to bring
  the window back. Windows hides new tray icons at first, so look under **^**, and drag it
  out to keep it in view. Turn it off with **Temperature in tray** in Settings. While the
  icon is there, the window keeps off the taskbar; turn **Hide taskbar button** off to
  give it a button too. With **Close to tray** on, the close button hides the window
  instead, and **Exit** in the icon's menu quits. **Start minimised** opens it out of the
  way at launch.
- **Warnings at a glance:** the bar in each row fills up as a part nears its limit. If it
  stays too warm, the row turns amber or red and names the sensor, its temperature and its
  limit.
- **Updates itself:** one click to install a new version.

<p align="center">
  <img src="assets/screenshot-compact.png" width="273" alt="The compact view of Thermal Eye">
  &nbsp;&nbsp;
  <img src="assets/screenshot-cores.png" width="480" alt="The CPU row opened to show the usage, clock and power of every core">
</p>

## Installing

1. [Download `ThermalEyeSetup`](https://github.com/H3katonkheir/thermal-eye/releases/latest)
   from the latest release and run it.
2. If Windows says it protected your PC, choose **More info**, then **Run anyway**.
   See [Code signing policy](#code-signing-policy) for why.
3. Approve the permission prompt. It won't ask again, including at sign-in.

You need 64-bit Windows 11. Windows 10 should work too, with square corners. There is
nothing else to install first.

> [!WARNING]
> **FACEIT players:** temperatures for the CPU, RAM and motherboard come through a
> driver called [PawnIO](https://pawnio.eu), which the FACEIT anti-cheat blocks. Setup
> offers it as an option, so leave it unticked. You will still see GPU and drive
> temperatures, and usage for everything.

To remove Thermal Eye, use **Installed apps** in Windows Settings. PawnIO stays behind
in case other apps use it, and can be removed the same way.

## Reading the numbers

| Column | Meaning |
| --- | --- |
| **Avg** | The mean of the component's sensors right now |
| **Hot** | The hottest of its sensors right now |
| **Max** | The hottest any of its sensors got during the selected span |
| **Cool** | The coolest of its sensors right now |
| **Min** | The coolest any of its sensors got during the selected span |
| **Usage** | Usage right now |

The bar under the temperatures shows how close the part is to its limit, going by
whichever of its sensors is closest to its own. The gap near the end is where the warning
starts, in the same place for every part, and the small mark is the closest it came during
the selected span. Hover over the bar for the figures.

The span selector, from Live to 24h, controls Max, Min and the graph together. Live has
no span, so Max and Min are left out. Avg always shows; the others can be turned on or off
under **Columns** in Settings (Hot and Max are on at first), and the window narrows to
match. History is kept in memory, so it starts again when the app closes. To start it
again yourself, click the bin after the spans. **Undo** takes its place for ten seconds.

- **CPU temperature:** Hot and Max include Tctl, the value a Ryzen's fans follow. Avg uses
  only the die sensors, because Tctl can read well above them.
- **Core temperature:** Intel CPUs report one for each core. Ryzen CPUs report one for each
  die instead, so it appears on the CCD rows, and each core shows its power.
- **Clock speeds:** these are effective clocks, so idle cores read in MHz.
- **Core usage:** the mean of the core's two threads, so one busy thread reads about 50%.
- **Drive usage:** how busy the drive is reading and writing, as in Task Manager. The
  Storage row shows the busiest drive, not how full the drives are.
- **Motherboard sensors:** the CPU socket sensor is listed, but left out of the System
  figures so that row doesn't just repeat the CPU. Boards the app has no labels for
  show generic names such as `Temperature 1`.
- **Fans:** headers reading 0 RPM are hidden, since most have nothing plugged in.

Everything also works from the keyboard: Tab moves between the controls, Space or Enter
presses them, and Esc leaves Settings. Screen readers such as Narrator can read out every
row.

### Where the limits come from

Every sensor has its own limit, because what is fine for one part is too warm for another.
A reading turns amber from the warning and red from the limit. Once that has lasted ten
seconds, the row names the sensor and the tray shows the part.

| Part | Limit | Warning |
| --- | --- | --- |
| **Intel CPU** | What the CPU reports | 10° below |
| **AMD CPU** | What AMD gives for the model, or else about 95° | 10° below |
| **Graphics card** | About 90° for the core, 105° for the hot spot and memory | 85° and 95° |
| **RAM** | What the module reports, or else about 85° | What it reports, from 65° up |
| **NVMe SSD** | What the drive reports, or else about 80° | What it reports, or else 70° |
| **SATA SSD** | About 70° | 60° |
| **Hard disk** | About 60° | 50° |
| **Motherboard** | About 90° | 70° |

"About" marks what is usual for that kind of part, where the part doesn't say. An NVMe
drive's extra sensors have no limit: they can sit anywhere inside, and the drive's own
figures are for the main one. In an opened row, hover over a sensor's temperatures to see
its limit.

## Updates

Thermal Eye looks for a new version at launch and once a day. New versions download in
the background, then a banner offers **Install**. That takes one permission prompt, and
the widget reopens by itself. **What's new** then shows what changed. Your settings are
kept. To stop checking, turn off **Check for updates** in Settings.

Every update is signed, and the app refuses anything without a valid signature.

## Something not working?

Open Settings (the gear icon), click **Copy details** next to **Diagnostics**, and paste
it into a [new issue](https://github.com/H3katonkheir/thermal-eye/issues/new), along with
what you expected to see.

It lists your hardware, its readings and limits, and recent log messages, so you can read
it first. Your username and PC name are removed, and drive serial numbers are never
collected. The full log is at `%LOCALAPPDATA%\ThermalEye\thermal-eye.log`.

## Privacy

Thermal Eye has no accounts, analytics or tracking, and sends no sensor data anywhere.

It connects to one service by itself: [GitHub](https://github.com), to check for and
download updates, covered by the
[GitHub privacy statement](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement).
Turn off **Check for updates** in Settings and it connects to nothing. **What's new**,
**Get PawnIO** and PawnIO's optional download in setup only happen when you choose them.

Settings and the log stay on your PC. Diagnostics only leave it if you paste them
somewhere yourself.

## Code signing policy

Thermal Eye's installer is not code-signed yet, which is why Windows may warn you about
it. That is separate from the update signature described above, which every update has.

The project plans to sign releases, and this policy applies when it does:

- Signed files are built from this repository by [GitHub Actions](.github/workflows/build.yml),
  never on a personal machine.
- Only files built from this project's own source, and the open-source components in
  [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md), are signed.
- Every signing request is approved by hand.

| Role | Who |
| --- | --- |
| Committers and reviewers | [H3katonkheir](https://github.com/H3katonkheir) |
| Approvers | [H3katonkheir](https://github.com/H3katonkheir) |

## Credits and licence

Thermal Eye is [MIT licensed](LICENSE). Hardware access uses
[LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor) and
[PawnIO](https://pawnio.eu). See [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) for
everything it builds on.

Want to build it yourself or help out? See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).
