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
  drives and motherboard. Each drive also shows its letter, and its used and
  free space.
- **History graph:** click the circle at the end of a row to put it on the graph, from
  whole components down to a single core or sensor, over anything from the last minute to
  the last 24 hours. Point at the graph to read out any moment.
- **Power use:** what your CPU and graphics card draw right now, and how much energy they
  used over the selected span and on each of the last 30 days.
- **Every core:** open the CPU row to see how busy each core is, with its clock, and its
  power or temperature, grouped by die.
- **Compact view:** a small window that stays out of the way, and can stay on top.
- **Any size:** press **Ctrl** with **+** or **−** to make the whole window larger or
  smaller, and **Ctrl** with **0** to go back.
- **In the tray:** the highest reading of your CPU, graphics card, RAM and drives sits by
  the clock, with every component in its tooltip. Any part that gets too warm takes its
  place, in amber or red. Click it to bring the window back. Windows hides new tray icons
  at first, so look under **^**, and drag it out to keep it in view. Turn it off with
  **Temperature in tray** in Settings. While the icon is there, the window keeps off the
  taskbar; turn **Hide taskbar button** off to give it a button too. With **Close to tray**
  on, the close button hides the window instead, and **Exit** in the icon's menu quits.
  **Start minimised** opens it out of the way at launch.
- **Warnings at a glance:** the bar in each row fills up as a part nears its limit. If it
  stays too warm, the row turns amber or red and names the sensor, its temperature and its
  limit.
- **A record for later:** a line a minute with what every part did, in files that open in
  any spreadsheet.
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
nothing else to install first. On PCs where Smart App Control is on, Windows blocks the
installer and has [no way to allow a single app](https://support.microsoft.com/windows/smart-app-control-faq-285ea03d-fa88-4d56-882e-6698afdb7003),
so Thermal Eye can't be installed there until it is signed.

### What Setup adds

Windows keeps most temperatures away from ordinary apps, so Setup adds two things:

- **A helper that runs as administrator** whenever Thermal Eye is open, without asking each
  time. It reads the sensors and takes no commands. The window itself has no such rights.
- **[PawnIO](https://pawnio.eu), a kernel driver** that other monitoring apps use too. The
  temperatures of the CPU, RAM and motherboard come through it. You can untick it, and
  still see GPU and drive temperatures, and usage for everything.

Thermal Eye shows a message about what it can't read. Close that, and it stays away.
Settings keeps a button in case you change your mind.

On a Windows account that isn't an administrator, the prompt comes back at each start,
asking for an administrator's password. To do without, cancel it and close the message.

> [!WARNING]
> **FACEIT players:** the FACEIT anti-cheat blocks older versions of PawnIO, and
> [asks for the latest](https://support.faceit.com/hc/en-us/articles/360014237259--Forbidden-driver-error-message-and-blocked-drivers).
> Setup installs 2.2.0, which should be new enough, but that is up to FACEIT and can change.
> To be safe, untick PawnIO in Setup.

To remove Thermal Eye, use **Installed apps** in Windows Settings. Your settings and saved
readings go with it. PawnIO stays behind in case other apps use it, and can be removed the
same way.

### Checked on

So far, one PC: a Ryzen 9 9950X3D and a Radeon RX 9070 XT on a Gigabyte X870E AORUS ELITE
X3D, with Windows 11. For anything else, Thermal Eye goes by the names that
[LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor) gives
its sensors, and is tested with those of Intel CPUs, older Ryzens and GeForce cards.

Is yours different? [Report how it does](https://github.com/H3katonkheir/thermal-eye/issues/new?template=checked.yml),
right or wrong, and it joins this list.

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
match. After a restart they go on from the [saved readings](#saved-readings), with a gap
for the time that Thermal Eye was closed. To start again, click the bin after the spans.
**Undo** takes its place for ten seconds. To leave out the names at the ends of the graph's
lines, turn off **Graph labels** in Settings.

- **CPU temperature:** Hot and Max include Tctl, the value a Ryzen's fans follow. Avg uses
  only the die sensors, because Tctl can read well above them. Some older Ryzens add up to
  27° to Tctl on purpose. They report the real figure as Tdie, so only that one counts.
- **Core temperature:** Intel CPUs report one for each core. Ryzen CPUs report one for each
  die instead, so it appears on the CCD rows, and each core shows its power.
- **Clock speeds:** these are effective clocks, so idle cores read in MHz.
- **Core usage:** the mean of the core's two threads, so one busy thread reads about 50%.
- **Drive usage:** how busy the drive is reading and writing, as in Task Manager. The
  Storage row shows the busiest drive, not how full the drives are.
- **Motherboard sensors:** the CPU socket sensor is listed, but left out of the System
  figures so that row doesn't just repeat the CPU. Inputs with only a number, such as
  `Temperature 1`, are left out too. Nothing says what they measure, and one with nothing
  connected can read 118°. On a board with no other names, the System row shows dashes.
- **Fans:** headers reading 0 RPM are hidden, since most have nothing plugged in. A graphics
  card shows its fastest fan.

Everything also works from the keyboard: Tab moves between the controls, Space or Enter
presses them, Esc leaves Settings, and Ctrl with +, − or 0 zooms. Zooming in stops where the
full view would no longer fit your screen. Screen readers such as Narrator can read out every
row.

### Power and energy

The **Power** row adds up the CPU and the graphics card, going by their own sensors. It is
less than the whole PC uses: drives, fans, the motherboard, the screen and what the power
supply loses have no sensor. The row names what it counts, so without the PawnIO driver it
says **GPU only**. Graphics inside the CPU are part of the CPU's figure, and count by
themselves only while the CPU gives none.

Avg shows the watts right now, Max and Min those of the selected span, and the figure at
the end is the energy used over that span. Like the graph, that starts again when you click
the bin, and Live leaves it out.

Open the row for each part, today, the last 7 and 30 days, and a bar for every day. Those
count whenever Thermal Eye is running. They carry on after a restart, and the bin leaves
them alone. For watts on the graph, turn on **Power** above it.

### Saved readings

Thermal Eye writes a line a minute to a file for each day, with every temperature except
those of single cores, and the usage, power, clocks and fan speeds of each part. A column
is the average of that minute, and one that ends in `max` the highest. When the PC is off or
asleep there are no lines, so the last one says when it stopped.

At the start, Thermal Eye reads the last 24 hours back into the graph, Max, Min and the
**Power** row. What comes back is as precise as the lines: a point a minute, Min is the
lowest average of a minute, and single cores start afresh. The bin leaves the files alone,
but what was saved until then no longer comes back. With **Save readings** off, every start
is a fresh one.

Numbers and columns are written the way your region has them in Windows, which is how Excel
expects them. A day takes up about half a megabyte, and files go after 90 days. To see
them, click **Open folder** next to **Save readings** in Settings, or turn it off there.
The folder is `%LOCALAPPDATA%\ThermalEye\history`. It also holds `energy.json`, the energy
of each day for a year. That is kept with **Save readings** off too: to start it again,
close Thermal Eye and delete the file.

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

Open Settings (the gear icon) and click **Open GitHub** next to **Report a problem**. That
copies the details of your PC and opens a form to paste them into. **Copy details** only
copies them.

The details are plain text, so you can read them first: your hardware, its readings and
limits, and recent log messages. Your username and PC name are removed, and drive serial
numbers are never collected. The full log is at `%LOCALAPPDATA%\ThermalEye\thermal-eye.log`.

### No CPU temperatures?

If the CPU row shows dashes while others have temperatures:

1. Restart the PC, above all if PawnIO was only just installed.
2. Install the [latest PawnIO](https://pawnio.eu) over the one you have.
3. See if an anti-cheat or antivirus says that it blocked PawnIO.
4. Still nothing? Report it as described above. The CPU may be too new for
   LibreHardwareMonitor, which does the reading.

## Privacy

Thermal Eye has no accounts, analytics or tracking, and sends no sensor data anywhere.

It connects to one service by itself: [GitHub](https://github.com), to check for and
download updates, covered by the
[GitHub privacy statement](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement).
Turn off **Check for updates** in Settings and it connects to nothing. Setup gets PawnIO
from GitHub as well, unless you untick it. Buttons such as **What's new** and **Get PawnIO**
open a page in your browser, and only when you click them.

Settings, the log and saved readings stay on your PC. The details for a problem report
only leave it if you paste them somewhere yourself.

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
