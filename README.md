# Canada Data Factory

Three dashboards about Canadian places, built from free public data, a library and command line for the same sources, and the shared code that retrieves that data. Nothing needs an account, an API key or a paid service.

| App | Question it answers | Data | Built by |
| --- | --- | --- | --- |
| [Migration](apps/migration/README.md) ([live](https://symonyeal.github.io/Canada-Data-Factory/migration/)) | Who moves between the 13 provinces and territories, and how each region's balance changed since a chosen year | Statistics Canada 17-10-0022 and 17-10-0009, 2000/01 to 2025/26, shipped with the page | Rust (`apps/migration`) |
| [Regional profiles](apps/regions/README.md) ([live](https://symonyeal.github.io/Canada-Data-Factory/regions/)) | How a province, region, metro area or community compares with similar places on population, jobs, income and housing | Statistics Canada and OECD, queried by the page when a view opens | JavaScript; boundaries by Rust (`apps/regions/tools/boundaries`) |
| [Renter cost burden](apps/rent/README.md) ([live](https://symonyeal.github.io/Canada-Data-Factory/rent/)) | Where renters spend 30 % or more of income on shelter, and how rents, vacancies and housing need differ | 12 Statistics Canada and CMHC tables, Census 2016 and 2021 | Rust (`apps/rent`) |
| [Library](apps/library/README.md) | Fetch, store and replay Canadian public data from a script, a terminal or SQL | Bank of Canada, Statistics Canada, Health Canada, CKAN portals, ECCC and others | Rust (`apps/library`) |

The apps are served by GitHub Pages from the `gh-pages` branch, which `python pages.py` assembles from `main` (the rent site with only the data generation its manifest names); `git push origin gh-pages` publishes it. Regional profiles and renter cost burden came from their own repositories, whose full history and tags are imported here.

## Layout

Each app is a folder `apps/<name>/` with its `README.md`, its page in `site/` (published apps only) and its checks in `tests/`. Code is in `src/` for the Rust apps and the library, and in `tools/boundaries/` for the regions boundary builder. [apps.py](apps.py) lists the apps, their gate checks and which are published; `gate.py` and `pages.py` both read it, so a new app is one entry there.

## Shared code

- `crates/statcan` (Rust): HTTP with retries, a download cache that validates a file before accepting it and records its hash and retrieval time, a streaming reader for Statistics Canada full-table CSV downloads, and paged, cached queries against the 2021 cartographic boundary map service. The migration and rent builds read their tables through it, and the regions and rent boundary builders fetch their geometry through it.

## Checks

`python gate.py` runs every check and is run by the pre-push hook: Rust format, lints and tests for the workspace (the library's tests and source ledger among them), then each app's checks from `apps.py`: the migration dashboard in an offline browser against its computed measures; the regional profiles' 81 Node tests; a rebuild of the regions' neighbour files, which must match the committed ones; and two rent builds, which must produce the same manifest byte for byte. With the migration tables cached in `apps/migration/data/raw`, it also rebuilds `site/flows.js` and requires it unchanged.

## Data and terms

Statistics Canada data are used under the [Statistics Canada Open Licence](https://www.statcan.gc.ca/en/terms-conditions/open-licence); CMHC and OECD terms are listed in each app's sources. This does not constitute an endorsement by Statistics Canada of this product. [apps/library/tests/fixtures/SOURCES.md](apps/library/tests/fixtures/SOURCES.md) gives the terms for each library test fixture.
