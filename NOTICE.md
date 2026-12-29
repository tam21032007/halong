# Where this program comes from

Halong is one program made out of two, combined and changed since December 2026.
The whole is under the GNU General Public License, version 3 only: see
[LICENSE](LICENSE).

| Part | From | Commit | Licence |
|---|---|---|---|
| The frame: the island and its tabs, the dock, Start, Search, Alt+Tab, Settings, the setup | [PixelPerch](https://github.com/Rover1218/PixelPerch) 1.4.2, © 2026 Rover1218 | `c466f14bbb954a341b4c0eb3b2faa852ccf5e8ed` | MIT, word for word in [LICENSES/PixelPerch-MIT.txt](LICENSES/PixelPerch-MIT.txt) |
| The glass and the movement, `crates/core`, and every file that says so at its top | [Smooth](https://github.com/fursonek/smooth) 0.6.0, © 2026 Smooth contributors | `f8599a83c7216d11eca02cb884f4af203839281f` | GPL-3.0-only |
| Clicks passed on to programs made with Electron (`src/notifications/activator.rs`) | Smooth 0.7.1 | `ffea01f380d5bbd9ee13da7d4a54c0feaf9e0148` | GPL-3.0-only |
| `crates/motion` | Smooth 0.6.0 as well | the same as the glass | MIT or Apache-2.0, beside it |

What was changed is in this repository's history: every change is a commit with
its date. A file taken over from Smooth starts with the line
`From Smooth (GPL-3.0-only), changed since.`

The makers of PixelPerch and of Smooth have nothing to do with this version and
don't look after it. Please don't take its faults to them.

## Also in here

- The libraries built into the program: [THIRD-PARTY.txt](THIRD-PARTY.txt).
- The logos in `res/brands`: [res/brands/LICENSE.txt](res/brands/LICENSE.txt).
  They belong to their owners and only point to their services.
- Weather data by [Open-Meteo.com](https://open-meteo.com/), under
  [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

PixelPerch and Smooth have nothing to do with Microsoft, Apple or any of the
services they link to.
