# StockStar

StockStar is a Rust terminal app that will rate a listed company from 1 to 5
stars, using only data whose source can be traced. It starts with NSE equities.

It is a personal tool. It places no orders, and nothing it shows is investment
advice.

## Status

| Phase | Build | State |
| --- | --- | --- |
| 1 | Workspace, core types, store, XBRL import | Built; not yet checked against 5 real companies |
| 2 | Price history | Built |
| 3 | Validation gate and rating engine | Not started |
| 4 | Ratatui screens and charts | Not started |
| 5 | Shareholding, announcements, backtest | Not started |
| 6 | SEC EDGAR and global prices | Not started |
| 7 | UK, EU and Japan | Not started |

## Try it

You need Rust 1.97 or later and a C compiler (SQLite is built in).

```sh
cargo install --path crates/stockstar-tui
stockstar --help
```

Download a company's financial results from the exchange as an XBRL (`.xml`)
file, then:

```sh
stockstar inspect FILE            # look at it without storing anything
stockstar import FILE             # store it
stockstar show SYMBOL             # figures, each with its source file
stockstar show SYMBOL --as-of 2025-06-30
stockstar filings SYMBOL          # versions, hashes and figures held back
```

StockStar never downloads from the NSE website, whose terms do not allow
automated collection. Keep the original file name: it holds the filing date. If
a file lacks the ISIN or the date, the import asks for `--isin` or `--filed`.

Data is kept in `stockstar.db` in your data folder. Use `--db` or
`STOCKSTAR_DB` to put it elsewhere.

## Daily prices

Prices come from the public price history of [Upstox](https://upstox.com), an
Indian stock broker. They are free, need no login, and go back to January 2000.

```sh
stockstar fetch                   # every stored company, 10 years on the first run
stockstar fetch SYMBOL --from 2000-01-01
stockstar prices SYMBOL           # the latest days, each with its source
```

- `fetch` asks only for days that are not stored yet. With nothing missing it
  sends no request. A day can be fetched once it is over in India.
- Companies are matched by ISIN, not by name or symbol. A share gets a new ISIN
  after a split, so an old filing may hold one that Upstox no longer knows.
- Each request also covers the last stored day. If its price has changed, as
  after a split or bonus, the whole history is fetched again, so old and new
  prices are never mixed. A shorter history never replaces a longer one.
- Only shares on NSE are covered, at one request a second.

These prices are free to use but not open data. The
[usage policy](https://upstox.com/developer/api-documentation/api-usage-policy)
allows private use, including keeping the data, and forbids passing it on. So do
not publish your database or show the prices to others. The policy also says
that users need an Upstox account, although its staff
[say](https://community.upstox.com/t/critical-security-bug-v3-historical-intraday-data-not-protected/14072)
that the price history is open to all. Opening an account settles the question.

## Checking accuracy

Phase 1 is finished when imported figures match the published results of five
companies. For each one, copy [`accuracy/example.toml`](accuracy/example.toml),
type in numbers from the company's own results statement, and run:

```sh
stockstar verify accuracy/*.toml
```

Your copies are ignored by git.

Some tag names in `crates/stockstar-sources/src/india/tags.rs` are marked as not
yet confirmed against a real filing. A wrong name leaves a figure missing; it
does not give a wrong one. `stockstar inspect --raw FILE` lists the real tags.

## How data is handled

- Values are stored as exact decimals in full rupees, with the currency,
  accounting standard, tag, file hash, filing date and import time.
- A file that contradicts itself is not guessed at. The figure is held back
  with a reason, or the whole file is refused.
- An empty value is missing, not zero.
- Standalone and consolidated figures are never mixed.
- A restated filing becomes a new version, and `--as-of` shows what was known
  on an earlier date.

Not supported yet: insurers, a single equity figure for banks, and joining a
company's history when its ISIN changes.

Prices are stored as Upstox sends them. Upstox does not document whether they
are adjusted for splits and bonuses. They were for the two events checked, the
Reliance bonus of 2024 and the HDFC Bank split of 2019, but prices are not ready
for rating until the validation gate of phase 3 checks each company.

## Layout

| Crate | Job |
| --- | --- |
| `stockstar-core` | Types and rules; no network or disk access |
| `stockstar-sources` | One adapter per data source |
| `stockstar-store` | SQLite schema, migrations and queries |
| `stockstar-tui` | The `stockstar` program |

## Development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny --locked check && cargo audit
```

The tests talk to a stand-in for Upstox on your own computer. To check the real
connection, run `cargo run -p stockstar-sources --example zz_probe`.

The importer reads untrusted files, so fuzz it after changing it (needs a
nightly compiler and `cargo-fuzz`):

```sh
mkdir -p fuzz/corpus/results_file
cp crates/stockstar-sources/tests/fixtures/*.xml fuzz/corpus/results_file/
cargo +nightly fuzz run results_file -- -max_total_time=300
```
