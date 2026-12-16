# Canada Atlas

Explore annual migration between Canada's 13 provinces and territories. The interactive preview runs offline with no accounts, paid services, API keys or build step.

Open [index.html](index.html) from a local checkout in a browser. Keep atlas.css, atlas.js and flows.js beside it. Select a region, change direction or play the timeline.

## Comparative analytics

Compare two regions over 26 annual periods. The table shows arrivals, departures and net migration in people. The gap is the first region minus the second. Use the route table or export the selected period as CSV. Positions are schematic. Line width scales with the square root of the flow. The latest estimate is preliminary and uses a different data source.

## Scope

The [design and port inventory](DESIGN.md) describes the proposed free Canadian data library, efficient local storage, hypergraph indexing and scenario experiments. This checkout implements the migration preview and a small storage experiment. The network displays aggregate movements. No individual records are involved.

## Reproduce

- Run `python refresh.py` to download the free table and rebuild flows.js. The script stops on changed period coverage or release notes requiring review.
- Run `python gate.py` with Python, Playwright and Chrome for offline browser checks.
- Run `python storage_check.py` with PyArrow for the in-memory encoding comparison. The published measurement used PyArrow 24.0.0.

## Data and terms

Adapted from [Statistics Canada, Estimates of interprovincial migrants by province or territory of origin and destination, annual](https://www150.statcan.gc.ca/t1/tbl1/en/tv.action?pid=1710002201), 2000/2001 to 2025/2026. This does not constitute an endorsement by Statistics Canada of this product. [Statistics Canada Open Licence](https://www.statcan.gc.ca/en/terms-conditions/open-licence).

The repository code has no public licence grant.
