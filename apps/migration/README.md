# Migration between provinces and territories

[Open the dashboard](https://symonyeal.github.io/Canada-Data-Factory/migration/)

An offline dashboard of migration between Canada's 13 provinces and territories. Open [site/index.html](site/index.html) from a local checkout; it needs no network connection.

- **Network and timeline.** Choose a focus region and a direction, then play or scrub through 26 annual periods, 2000/01 to 2025/26.
- **Comparison.** For the focus region and a peer: arrivals, departures and net migration, net migration per 1,000 people, each region's rank of 13 by that rate, and the median rate across all 13. A second table gives the change since a chosen baseline period, in people and in percent; percentage change is undefined when the baseline is zero.
- **Contributions.** A bar chart shows how much each other region added to or removed from the focus region's change in net migration since the baseline. The bars always sum to the total change, and the page says so.
- **Scenario lab.** Reduce selected routes by a share. Both ends of each route are recomputed and nobody is rerouted, so national net migration stays at zero. This is an accounting experiment, not a forecast, and exports label it hypothetical.
- **Exports.** CSV exports carry each value's source and estimate status. The 2025/26 period is preliminary and uses Canada child benefit data; earlier periods use tax data.

## Data

`site/flows.js` is built by `cargo run --release -p migration`, run in this folder. It downloads [17-10-0022-01](https://www150.statcan.gc.ca/t1/tbl1/en/tv.action?pid=1710002201) (interprovincial migrants by origin and destination) and [17-10-0009-01](https://www150.statcan.gc.ca/t1/tbl1/en/tv.action?pid=1710000901) (July 1 population) into `data/raw/`, which is not committed. Downloads are reused; delete `data/raw/` to fetch the current release. The build stops if the release notes, the reporting periods, the units or any route change from what was reviewed. It writes the route matrices, the population and, for each period, every region's arrivals, departures, net migration, rate per 1,000, rank and the median rate (`src/main.rs`). The page reads those measures and computes only what depends on the selection: route contributions and the scenario lab.

`python tests/check.py` drives the page offline in Edge and compares the panels with the measures for two regions across all 26 periods, checks that contributions reconcile and that the four scenario selections keep national net migration at zero, and checks controls, exports and desktop and phone widths.
