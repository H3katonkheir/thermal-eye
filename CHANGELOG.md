# Changelog

## v0.4.0 (2026-12-30)

### Power and saved readings

- A **Power** row shows what your CPU and graphics card draw together, and what they
  used over the selected span. Open it for each of them, and for the energy of today and
  the last 30 days. Drives, fans, the screen and the rest of the PC have no sensor for it,
  so they are not in it.
- The graph can show watts too, with **Power** next to **Usage**, down to a single core
  on Ryzen CPUs.
- Readings are saved on your PC, a line a minute for 90 days, so that you can look up
  later what a part was doing. **Open folder** next to **Save readings** in Settings shows
  the files, which open in any spreadsheet. The same row turns it off.
- After a restart, the graph, Max, Min and the **Power** row go on from the saved readings
  of the last 24 hours, instead of starting from nothing. Single cores do start afresh.

### Readings

- Intel CPUs show the right temperatures. Their distance to the limit counted as
  a temperature, which kept Avg near 50° whatever the CPU did. Their cores,
  clocks and power are complete now too.
- Older Ryzens show the dies and cores they have, and no longer read up to 27°
  too warm where Tctl has that added for the fans.
- Motherboard inputs without a name are listed, but don't count. One with nothing
  connected could put a red 118° in the tray.
- Many ASUS boards show more sensors, such as the chipset and VRM.
- Graphics cards with several fans show the fastest one, instead of none.
- Without the PawnIO driver, cores show only their usage. They used to read
  0 MHz and 0 W as well.
- The time your PC sleeps is empty in the history, so Max and Min no longer show
  readings from before it as recent.

### Reliability

- The app opens on PCs without Microsoft's Visual C++ runtime. Before, it only
  said that a file was missing.
- When the sensor helper stops or hangs, a new one starts by itself. Until then,
  current readings turn into dashes instead of keeping their last value. Max, Min
  and the graph stay.
- A device that can't be read loses only its own readings. Before, all of them
  stopped.
- A part that takes its time holds up only its own readings: a drive that is busy or
  has to spin up, a graphics card, or memory while the program for its lights is using
  it. Before, all of them stood still until it answered, which could take 10 or 20
  seconds.
- A new graphics driver no longer leaves the card's readings frozen.
- Memory use no longer grows by about 80 MB a day.

### Messages and settings

- An update that is ready no longer waits behind another message.
- The messages about the PawnIO driver and admin access can be closed for good.
  Settings keeps their button. Without admin access, that also ends the prompt at
  every start.
- A message says so when PawnIO is too old, or when no CPU temperature comes in.
- **Report a problem** in Settings copies the details of your PC and opens a form
  for them on GitHub. The details now include every sensor's limit and how the
  cores are laid out, so that someone else can see what you see.
- Setup offers a newer PawnIO when yours is too old, and uninstalling removes the
  settings and the log as well.

### New look

- **Ctrl** with **+** or **−** makes the whole window larger or smaller, **Ctrl** with
  **0** puts it back, and **Zoom** in Settings does the same. The size is remembered.
- Each row has larger numbers over a bar that fills as the part nears its limit,
  in place of the ring. The window is narrower, and an opened CPU row takes less
  than half the room it did.
- Every sensor is judged by its own limit, instead of one for each kind of part:
  what the hardware reports, what AMD gives for the model, or what is usual.
  Hard disks now warn from 50°, and RAM from 65° at the earliest. The README
  lists them all, and pointing at a sensor in an opened row shows its limit.
- A part that stays too warm for ten seconds names the sensor, its temperature
  and its limit, or shows an icon in the compact view. Before, only the colour
  changed.
- The tray shows a part that is too warm in place of the highest reading, which
  can be of a part that is fine. The motherboard only shows there when it is too
  warm.
- Drives have their letters before their names, such as **C:**, and go in that order in
  the opened Storage row. The letters also show on the graph and in warnings.
- Each heading says whether its column is about now or the selected span.
- The graph gives temperatures and usage a scale each, so usage lines are no
  longer dashed. Temperatures run from 20° to 100°, or further when they have to,
  lines are named where they end, and a part's limit appears once the part comes
  near it. **Graph labels** in Settings turns the names off, which leaves the lines
  more room.
- Graph colours stay apart for colour-blind eyes, and taking a row off the graph
  no longer changes the colours of the others. **Hot** and **Avg** now apply to
  single sensors too.
- With nothing selected for the graph, its area shrinks to the buttons and a line on how
  to bring it back.
- Cores show side by side under their die, filling up with their usage. With the
  graph open, click one to graph it. Intel's show their temperature there too,
  in place of a row each.
- The button that clears the history is a bin instead of a refresh arrow, keeps
  the current readings, and offers **Undo** for ten seconds.
- Settings are grouped, with switches that work from anywhere on their row.
- A window in a corner of the screen makes room to grow, and goes back after.
- On a new install, a notification says where the window is the first time it goes
  to the tray.
- Everything works from the keyboard and with screen readers such as Narrator.
- Small text is easier to read, and small buttons are easier to hit.
- Fix: with the screen scaled, such as to 150%, a window on its right or lower part came
  back in the middle at the next start.
- Fix: a setting changed right before minimising could be lost.

## v0.3.4 (2026-12-16)

- **Start minimised** in Settings, off at first, opens the window minimised:
  to the tray icon, or to its taskbar button when it has one.

## v0.3.3 (2026-11-16)

- Usage shows the current reading, like AVG, HOT and COOL, instead of the
  average over the selected span.
- The Storage row shows the busiest drive, as Task Manager does, instead of
  averaging every drive.
- Each drive has a line showing its used and free space.
- Fix: drives no longer read 100% busy for a moment after launch.

## v0.3.2 (2026-11-12)

- Each row leads with AVG, the mean of the component's sensors right now.
- HOT and COOL show the hottest and coolest sensor right now; MAX and MIN show
  the extremes over the selected span. Live leaves out MAX and MIN.
- HOT, MAX, COOL and MIN can be turned on or off under **Show columns** in
  Settings. HOT and MAX are on at first. Column choices from earlier versions
  reset, because MAX and MIN changed meaning.
- The graph key names only the kinds of line on the graph, and hides when
  there is only one kind.

## v0.3.1 (2026-11-08)

- While the temperature is in the tray, the window keeps off the taskbar
  (it stays in Alt+Tab). Turn this off with **Hide taskbar button** in
  Settings. With the tray icon off, the taskbar button always stays.

## v0.3.0 (2026-11-05)

- The hottest reading shows in the tray, coloured amber or red near a part's
  limits. Its tooltip lists every component; clicking it brings the window
  back. Turn it off with **Temperature in tray** in Settings.
- **Close to tray** in Settings makes the close button hide the window
  instead; **Exit** in the tray icon's menu quits.

## v0.2.2 (2026-11-05)

- New Min column for the lowest temperature over the selected span; the
  highest is now called Max. Core rows show the lowest clock the same way.
- Min and Max can be hidden under **Show columns** in Settings, and the window
  narrows to match.
- Dashed usage lines are back, brighter, and the dashes slide with the graph.
- Hovering a heat ring shows where it turns amber and red. Rings have a
  neater edge.
- Settings replace the table while open, with **Done** to go back.
  **Sensor access** comes first.
- A tip under the graph explains its dots, until a dot is used or the tip is
  closed.
- Long names stop short of the ring.
- Fix: hovering the graph with many lines on it no longer crashes the app.

## v0.2.1 (2026-11-05)

- On spans over 5 minutes, the graph slides along instead of changing shape.
- Usage is a fainter solid line instead of dashed.
- Hovering text that ends in `…` shows all of it.
- Live shows one temperature column.
- Fix: a second copy of the app can no longer take over the Start with
  Windows entry.

## v0.2.0 (2026-11-05)

First public release.

- Current, high and average temperature, plus usage, for CPU, GPU, RAM,
  drives and motherboard.
- History graph from the last minute to the last 24 hours, for whole
  components or single cores and sensors.
- Every core's clock, power and usage, grouped by die.
- Compact view that can stay on top.
- Signed automatic updates.
- **Copy details** in Settings, for reporting a problem.
