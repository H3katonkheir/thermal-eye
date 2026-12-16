# Changelog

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
