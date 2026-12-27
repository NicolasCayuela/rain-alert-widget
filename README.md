# Rain alert widget

A Windows widget that warns you before it rains where you are. It covers France and most of Europe, and needs no account or API key.

![The widget in dark and light, the map to choose a place, and the settings](docs/screens.png)

*Simulated shower over Paris.*

## What it does

Alerts:

- A notification before the rain, with its strength and arrival time. When it is not sure, it says "Maybe rain" and puts a question mark on the logo.
- Snow, hail, the end of the rain, and orange and red Météo-France warnings.
- Fewer notifications on rainy days: once it keeps raining, it only tells you what changes.
- Your commute and lunch break: give the times, and it suggests a dry moment to leave.

On screen:

- A radar map of the past hour, with an estimate of the next one.
- The forecast for the next hours and days.
- A click on the icon by the clock opens it like a menu, above the other windows. It can also stay on the desktop, or be pinned in front.
- Places found by address or picked on the map.
- Light and dark themes, in English and French.

## Install

1. Download `rain-widget.exe` from the [latest release](https://github.com/NicolasCayuela/rain-alert-widget/releases/latest).
2. Put it in a folder of its own and run it. It is not signed, so SmartScreen may complain.
3. Click the place name to set where you are. The gear has the other settings, language included.

The source here is version 0.1.2. The latest release is still 0.1.1, without the menu by the clock, the pin, the themes, the map to pick a place and the calmer rainy days. To have them now, build it yourself.

Only tested on Windows 11.

## Build

You need [Rust](https://rustup.rs) 1.90 or later with the MSVC toolchain.

```
cargo build --release
target\release\pluie-widget.exe --simulate
```

`--simulate` plays a shower, to see the alerts without waiting for rain.

## Accuracy

It still gets things wrong, and there is a trade-off: the fewer false alerts, the more rains go untold. So there are two levels, tested on radar archives of 2023 and 2024 in France (80,000 rains) that were not used to build it:

| | False | Rains announced |
|---|---|---|
| "Maybe rain", the early notification | 20 % | 86 % |
| Confirmed alert, radar alone very sure | 0.6 % | 28 % |

The confirmed alert also goes out a little earlier when Météo-France or a second radar agrees. That case could not be tested on the archives; without the second opinion it would be 4 % false for 57 % of the rains. Archives are cleaner than live pictures, which also come a few minutes late, so expect somewhat worse in real use. It has not been measured live yet.

Showers that form on the spot can't be seen coming, hail is a guess, and parts of eastern Europe have no radar. Météo-France data comes from an unofficial interface that could stop working.

This is a hobby project. If your safety depends on the weather, use [vigilance.meteofrance.fr](https://vigilance.meteofrance.fr).

## Privacy

No telemetry. Your settings stay in files next to the program. The coordinates of your places go to Météo-France, Open-Meteo and, in and around Germany, Bright Sky. The map and radar servers (RainViewer, IGN, BKG, EUMETSAT, ECMWF) can tell roughly where you are from what is downloaded. Searches go to Météo-France, IGN, Open-Meteo and sometimes Photon. A spot you pick on the map goes to IGN or Photon, to find its name. Updates are checked on GitHub.

## Credits

- Forecast and warnings: [Météo-France](https://meteofrance.com), [Open-Meteo](https://open-meteo.com) ([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), DWD ICON and Météo-France AROME models)
- Radar: [RainViewer](https://www.rainviewer.com), [EUMETNET OPERA](https://www.eumetnet.eu/) (CC BY 4.0, cropped and resampled), [DWD](https://www.dwd.de) (CC BY 4.0) through [Bright Sky](https://brightsky.dev), [Radar-DPC](https://radar.protezionecivile.it), Protezione Civile ([CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/), cropped and resampled; derived pictures keep that licence)
- Radar archives used to tune the alerts: [Météo-France](https://meteo.data.gouv.fr) ([Etalab 2.0](https://www.etalab.gouv.fr/licence-ouverte-open-licence/)), [DWD](https://opendata.dwd.de) (CC BY 4.0)
- Maps: [IGN / Géoplateforme](https://geoservices.ign.fr), © [BKG](https://www.bkg.bund.de) (2026) [dl-de/by-2-0](https://www.govdata.de/dl-de/by-2-0), [data sources](https://sgx.geodatenzentrum.de/web_public/gdz/datenquellen/datenquellen_topplusopen.html), colours changed
- Search: [Open-Meteo geocoding](https://open-meteo.com/en/docs/geocoding-api) with [GeoNames](https://www.geonames.org), [Photon](https://photon.komoot.io), © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright)
- Interface: the crates in `crates/` come from [Smooth](https://github.com/fursonek/smooth) (MIT or Apache-2.0), slightly modified

Not affiliated with any of them.

## Licence

Copyright (C) 2026 Nicolas Cayuela. Under the [GNU GPL, version 3](LICENSE): you may use, change and share it, but what you distribute has to stay open under the same licence, with its source. It comes without any warranty. The crates in `crates/` keep their own licence (MIT or Apache-2.0). The first versions were published under MIT.
