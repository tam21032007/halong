# Footprint measurements

TM memory = private working set (what Task Manager shows). Private bytes = committed memory incl. graphics driver. CPU = average over the run, as % of all logical CPUs.

| Label | Date | Seconds | Avg TM memory MB | Max TM memory MB | Avg private bytes MB | Avg CPU % |
|---|---|---|---|---|---|---|
| T3 collapsed idle | 2026-12-06 15:08 | 60 | 24.6 | 24.6 | 48.1 | 0 |
| T4 collapsed idle (after expand) | 2026-12-06 15:19 | 60 | 34.8 | 35.2 | 62.3 | 0.009 |
| T5 idle (poll 100ms, hooks) | 2026-12-06 15:33 | 60 | 29.4 | 29.4 | 53.1 | 0.015 |
| T7 idle, music playing (slim) | 2026-12-06 15:53 | 30 | 37.6 | 38.3 | 63.9 | 0.008 |
| T10 idle (notch shape, restyle) | 2026-12-06 16:23 | 20 | 42.8 | 43.2 | 71.1 | 0 |
| 2.0.2 with the dock, a trial copy at rest (2.0.1 the same way: 40.3 MB and 60.1 private after 35 s, 32 threads instead of 18) | 2026-12-29 21:34 | 110 | 34.5 | 37.4 | 53.6 | 0.036 |
| 2.0.3 with the dock, a trial copy at rest, no music. What Start and Settings leave behind, offscreen: 52.8 and 46.1 MB private before, 41.3 and 38.8 now | 2026-12-29 23:36 | 35 | 30.5 | 32.9 | 49.1 | 0 |
