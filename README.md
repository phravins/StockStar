# StockStar

StockStar is a Rust terminal app that will rate a listed company from 1 to 5
stars, using only data whose source can be traced. It starts with NSE equities.

It is a personal tool. It places no orders, and nothing it shows is investment
advice.

## Status

| Phase | Build | State |
| --- | --- | --- |
| 1 | Workspace, core types, store, XBRL import | Built; not yet checked against 5 real companies |
| 2 | Kite login and price history | Built; not yet run against a real Kite account |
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

Prices come from [Kite Connect](https://kite.trade), Zerodha's paid API. Create
an app at developers.kite.trade with `http://127.0.0.1` as its redirect address,
then:

```sh
stockstar login                   # once a day; asks for the API key and secret once
stockstar fetch                   # every stored company, 10 years on the first run
stockstar fetch SYMBOL --from 2010-01-01
stockstar prices SYMBOL           # the latest days, each with its source
stockstar logout                  # --forget-app also removes the key and secret
```

- `fetch` asks only for days that are not stored yet. With nothing missing it
  sends no request. Today counts as complete from 18:00, India time.
- Each request also covers the last stored day. If its price has changed, as
  after a split or bonus, the whole history is fetched again, so old and new
  prices are never mixed. A shorter history never replaces a longer one.
- Kite does not give ISINs, so a company is matched by its symbol. The first
  fetch prints the name Kite uses; check that it is the same company.
- The API key, secret and login are kept in your system keyring and nowhere
  else. On Linux that needs GNOME Keyring, KWallet or KeePassXC.
- Requests are spaced to stay within Kite's limit of three a second.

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

Prices are stored as Kite sends them. Kite does not document whether they are
adjusted for splits and bonuses, so they are not ready for rating until the
validation gate of phase 3 checks them.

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

The tests talk to a stand-in for Kite on your own computer. One more test checks
the real system keyring, under a name of its own:

```sh
cargo test -p stockstar-tui -- --ignored system_keyring
```

The importer reads untrusted files, so fuzz it after changing it (needs a
nightly compiler and `cargo-fuzz`):

```sh
mkdir -p fuzz/corpus/results_file
cp crates/stockstar-sources/tests/fixtures/*.xml fuzz/corpus/results_file/
cargo +nightly fuzz run results_file -- -max_total_time=300
```
