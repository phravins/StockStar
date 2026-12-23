# StockStar

StockStar shows the prices and results of listed companies in your terminal and writes
a PDF, an Excel file and CSV files about each one. It covers every ordinary share on
India's two large exchanges, NSE and BSE, and about 5,700 shares listed in the United
States, among them foreign companies such as Toyota, TSMC and Shell. Companies in India
are also rated from 1 to 5 stars. It needs no account, no API key and no login.

Every number can be traced to its source. When something is missing or cannot be
right, StockStar says so and does not guess.

![Searching for a share, fetching prices and rating four companies](docs/images/fetch-and-rate.png)

> The companies in all pictures are made up, and so are their numbers. StockStar is a
> personal tool. It places no orders, and nothing it shows is investment advice.

## Install

One command downloads the ready-made program for your computer, checks it and
installs it for your user. You need no administrator rights. Run the command again
to update.

### Windows 10 and 11

Open **PowerShell** (press the Windows key and type `PowerShell`), paste this and
press Enter:

```powershell
irm https://raw.githubusercontent.com/phravins/StockStar/main/install.ps1 | iex
```

### MacBook and other Macs

Open **Terminal** (press Cmd+Space and type `Terminal`), paste this and press Enter.
It works on Apple and Intel chips:

```sh
curl -fsSL https://raw.githubusercontent.com/phravins/StockStar/main/install.sh | sh
```

### Linux

The same command works on every distribution, on x86-64 and ARM64:

```sh
curl -fsSL https://raw.githubusercontent.com/phravins/StockStar/main/install.sh | sh
```

### Check that it works

Open a new terminal window and run:

```sh
stockstar --version
stockstar search tata steel
```

If the terminal does not find `stockstar`, close it and open a new one.

<details>
<summary>Install by hand, build it yourself, or remove it</summary>

**By hand:** download the file for your computer from the
[releases page](https://github.com/phravins/StockStar/releases/latest), unpack it, and
put `stockstar` (`stockstar.exe` on Windows) into a folder on your PATH.
`SHA256SUMS` on the same page lists the checksums.

| Computer | File |
| --- | --- |
| Windows | `stockstar-windows-x86_64.zip` |
| Mac with an Apple chip (M1 and later) | `stockstar-macos-aarch64.tar.gz` |
| Mac with an Intel chip | `stockstar-macos-x86_64.tar.gz` |
| Linux on Intel or AMD | `stockstar-linux-x86_64.tar.gz` |
| Linux on ARM64 | `stockstar-linux-aarch64.tar.gz` |

**From the source code:** you need [Rust](https://rustup.rs) 1.97 or later and a C
compiler.

```sh
git clone https://github.com/phravins/StockStar
cd StockStar
cargo install --locked --path crates/stockstar-tui
```

**Remove it:** delete the program and, if you want, your data.

| | Program | Data |
| --- | --- | --- |
| Windows | `%LOCALAPPDATA%\Programs\StockStar` | `%APPDATA%\stockstar` |
| macOS | `~/.local/bin/stockstar` | `~/Library/Application Support/stockstar` |
| Linux | `~/.local/bin/stockstar` | `~/.local/share/stockstar` |

</details>

## First steps

```sh
stockstar search infosys          # 1. find the symbol
stockstar export INFY             # 2. get its prices, and a PDF, Excel and CSV files
stockstar results INFY --open     # 3. for the stars: see which results files are needed
stockstar import                  # 4. read those files from your Downloads folder
stockstar export INFY             # 5. the same files, now with results and rating
```

Steps 3 and 4 are explained under [Results in India](#results-in-india). Companies in
the United States need none of them, because their results come by themselves:

```sh
stockstar search apple            # AAPL
stockstar export AAPL             # prices, results, and all files
```

![Closing prices of NSE and BSE, a share only on BSE, and a company in the United States](docs/images/bse-and-us.png)

## All commands

| Command | What it does |
| --- | --- |
| `stockstar search tata steel` | Finds a share in India or the United States by symbol, name, ISIN or BSE number |
| `stockstar fetch TCS INFY` | Gets 10 years of daily prices, later only the new days |
| `stockstar fetch TCS --from 2000-01-01` | Goes back further, at most to January 2000 |
| `stockstar fetch AAPL TM` | Gets 5 years of daily prices and all results of companies in the United States |
| `stockstar fetch` | Updates every company that you have stored |
| `stockstar fetch --all` | Gets every share on NSE and BSE, which takes over two hours the first time |
| `stockstar prices TCS --days 30` | Shows the latest days, with the closing prices on NSE and on BSE |
| `stockstar results TCS --open` | Says which results are missing, and opens the page of the exchange |
| `stockstar import` | Reads the results files in your Downloads folder |
| `stockstar import FILE` | Reads one file, or all files in a folder |
| `stockstar rate` | Rates all companies, one line each |
| `stockstar rate TCS` | Shows everything behind one rating |
| `stockstar export TCS` | Writes the PDF, Excel and CSV files |
| `stockstar show TCS` | Lists the stored figures with their source files |
| `stockstar filings TCS` | Lists the imported files, their versions and figures held back |
| `stockstar companies` | Lists the stored companies |
| `stockstar inspect FILE` | Shows what a results file contains, without storing it |
| `stockstar verify FILE` | Compares stored figures with ones that you typed in |

`stockstar help COMMAND` explains the options of a command.

A company can be named by its symbol (`TCS`), its ISIN (`INE467B01029`) or its number on
BSE (`532540`). When India and the United States use the same symbol, it means the share
in India; write `US:INFY` for the other one.

![Everything behind the rating of one company](docs/images/rating.png)

## PDF, Excel and CSV

```sh
stockstar export TCS                         # all files, into your Downloads folder
stockstar export TCS --format pdf            # only the PDF; or excel, or csv
stockstar export TCS --format excel,csv --to Reports
```

`export` gets the latest prices first. All files are written from the same tables,
so they always agree.

![Exporting one company into all files](docs/images/export.png)

![Two pages of the PDF of a company in India, and the first one of a company in the United States](docs/images/pdf.png)

- **PDF:** A4 pages with the rating, price chart, results by year and quarter,
  balance sheet, prices, checks and sources.
- **Excel:** real numbers and dates that you can sort, filter and calculate with, on
  sheets for the summary, rating, results, filed values, prices and checks.
- **CSV:** the exact values for other programs, one file each for prices, results and
  rating.

![The summary and the prices in the Excel file](docs/images/excel.png)

## How accurate the data is

### Prices in India

The prices are those of NSE and BSE. They come from the public price history of
[Upstox](https://upstox.com), an Indian stock broker, because both exchanges forbid
programs to collect data from their websites. A share on both exchanges is shown with
its prices on NSE and its closing price on BSE. StockStar checks each price before it is
used:

| Check | What happens |
| --- | --- |
| The market was open on that day | A price from a day without trading is held back |
| Open and close lie between the day's low and high, nothing is zero or negative, and the day has only one price | Such days are held back |
| The price fits the one of the same share on BSE, the other large exchange | Days on a wrong scale, as after a split that was missed on one side, are held back. Other large differences are kept and named |
| The prices belong to this share | Prices from before the company was listed, or of another share, are held back |
| The price does not jump several times up and later back by the same factor | The days in between are held back |
| The past still has the same prices as before | After a split or bonus the whole history is fetched again, so old and new prices never mix |
| No other jump that trading cannot explain, as in a demerger | The last one is named, and earlier prices are left out of the rating |

Measured on 23 December 2026 over ten years of prices of every share on both exchanges:

| | |
| --- | --- |
| Shares with prices | 5,538 of 5,587; the source has none for the other 49 |
| Days of prices kept | 7,323,413 |
| Compared with BSE | 3,855,048 days of 2,526 shares, which is 85% of all days on NSE |
| Close within 1% of the one on BSE | 89% of them; within 5%: 98.8% |
| Far from BSE, kept and named | 6,793 days (0.2%) of 303 shares, mostly ones that hardly trade |
| Held back | 16,829 days of 213 shares |
| Named for a jump that everyday trading cannot explain | 388 shares, half of them only on BSE |

The two exchanges are separate markets, so small differences are normal.

Prices held back are never used, and `stockstar prices` and the exported files name
each of them with the reason. Shares that trade on only one exchange cannot be compared,
so fewer errors are found there.

### Results in India

The exact results of a company are in the files (XBRL) that it sends to the exchange.
No free source offers them for all companies without an account, and the exchanges do
not allow programs to collect them. So you download them yourself, and StockStar makes
that short:

1. `stockstar results SYMBOL --open` lists the quarters that are missing and opens the
   company's page on NSE. For a company that is only on BSE it opens bseindia.com and
   names the number to look up there.
2. Download the XBRL file of each of these quarters. Keep the file names, because they
   hold the filing date.
3. `stockstar import` reads all results files in your Downloads folder.

Values are stored as exact decimals with their file, tag, filing date and checksum. A
figure that a file states in two different ways is held back, an empty one counts as
missing and not as zero, and a restated filing becomes a new version.

The import has been tested with made-up files in the official layout, but not yet with
real filings. To check a company, copy [`accuracy/example.toml`](accuracy/example.toml),
type in numbers from its published results, and run `stockstar verify` with your copy.

### Shares in the United States

**Results** come from the [open data](https://www.sec.gov/search-filings/edgar-application-programming-interfaces)
of the SEC, the market regulator, exactly as the companies filed them. Each figure keeps
its filing, filing date, currency and accounting standard (US GAAP or IFRS). Amounts are
never converted, so Toyota's results are in yen.

- Revenue, profit, earnings per share or total assets of Microsoft, Nvidia, Walmart,
  JPMorgan, Coca-Cola and Toyota were compared with their published results for the last
  full year available. All of them agreed.
- A check for contradictions over 71 large companies and 9,951 of their periods found
  some revenue totals smaller than one of their parts. Such totals are now held back.
- Many foreign companies send a yearly report only, and the newest one is often missing
  from the open data. In December 2026 that was so for TSMC, Sony, Toyota and Infosys,
  for example. StockStar then names the report that is missing.
- A figure that a company files in an unusual way is left out, such as the revenue of
  Novartis.
- Amounts per share are as filed. After a split, only the years in later filings are on
  the new scale.
- About 200 of the shares have no results, mostly new listings, funds, trusts and banks
  that do not file with the SEC. A few more file nothing that is in the open data, such
  as ICICI Bank.

**Prices** come from [post-no-preference/stocks](https://www.dolthub.com/repositories/post-no-preference/stocks),
an open database on DoltHub. StockStar holds back impossible prices and adjusts for the
splits that the database lists, but not for spin-offs, like the one of GE in April 2024.
Symbols are given to other companies again: until January 2022 `META` was a small fund. So
prices from before a pause of more than 30 days are held back too. There is no second open
source to compare the prices with, so they are less certain than those in India.

The database is slow: five years of prices of up to ten shares take about five minutes, and
longer when it is busy. They are stored in steps, the newest first. If some days do not
come, StockStar says so and goes on from there the next time you run `fetch`.

Companies in the United States are not rated yet, because the steps of the rating were
chosen for India. World indices are left out, because the open values differ from the
official closing values.

### Known gaps

- A bonus issued after the latest stored results, but before the first fetch, cannot be
  seen in the prices. P/E and P/B are then too low until the next results are imported.
- Upstox does not document how it adjusts prices. Past prices are adjusted for most
  splits and bonuses, but not for demergers, and it lacks some splits, mostly those of
  small companies that are only on BSE. `stockstar prices` names such a jump; do not
  compare the prices before and after it.
- Results of insurers in India cannot be imported.
- Companies that are listed neither in India nor in the United States are not covered yet.

### What you may do with the data

**Prices in India: private use only.** They are free to use but not open data. The
[usage policy](https://upstox.com/developer/api-documentation/api-usage-policy) of Upstox
allows private use, including keeping the data, and forbids passing it on. So do not
publish your database or the exported files. The policy also says that users need an
Upstox account, although its staff
[say](https://community.upstox.com/t/critical-security-bug-v3-historical-intraday-data-not-protected/14072)
that the price history is open to all. Opening an account settles the question.

**Prices in the United States** are under
[CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/): you may pass them on if
you name the source and keep the licence. **Results from the SEC** are public information.

## How the rating works

Only companies in India are rated so far.

A rating needs the fourth-quarter results (they include the full year) of the
last three years in a row, and one year of daily prices. Five years of both are
used when stored. Results of the latest quarter give the current number of
shares.

| Factor | Weight | Companies | Banks | Other lenders (NBFC) |
| --- | --- | --- | --- | --- |
| Performance | 35% | Revenue growth, profit growth, return on equity | the same, with interest earned as revenue | the same |
| Losses and risk | 25% | Years with a loss, debt to equity, largest price fall | net NPA in place of debt | equity to assets in place of debt |
| Valuation | 20% | P/E, P/B | the same, with stricter steps | as for banks |
| Price trend | 20% | Price against its 200-day average, one-year return | the same | the same |

Each measure earns 1 to 5 points on fixed steps, which are listed in
`crates/stockstar-core/src/rating/rules.rs`. A factor is the average of its
measures, and the stars are the weighted average, rounded.

- A loss in the latest year caps the rating at 2 stars.
- When a figure is missing there is no rating, and the missing figure is named.
- Profit and equity are those of the company's own shareholders.
- P/E and P/B compare the value of all shares with the profit of the latest full
  year and the equity at its end. The one-year return leaves out dividends.

Before anything is rated, the data is checked:

| Check | What it stops or flags |
| --- | --- |
| Identity | Flags an ISIN that was typed in because the file does not state it |
| Basis | Stops amounts that are not in rupees; flags years on different accounting standards. Standalone and consolidated are never mixed |
| Balance sheet | Stops when assets differ from equity plus liabilities by more than rounding |
| Four quarters | Flags quarters that do not add up to the year |
| Revisions | Names restated filings; the latest version is used |
| Number of shares | Stops when it does not fit the filed earnings per share, or when the shares were split or prices rescaled after the last results |
| Splits and bonuses | Stops on a price jump that trading cannot explain within the two years compared; leaves out prices before an older one |
| Freshness | Flags results that are due and days not fetched as STALE; stops when a full year is overdue or the last price is over 30 days old |

Passing them shows that the data is consistent and traceable, not that the
company's figures are true. The weights and steps are starting choices that have
not been tested on past data yet.

## Status

| Phase | Build | State |
| --- | --- | --- |
| 1 | Workspace, core types, store, XBRL import | Built; not yet checked against 5 real companies |
| 2 | Price history for every share on NSE and BSE | Built |
| 3 | Checks and rating | Built; the steps still need testing on past data |
| | PDF, Excel and CSV export; installers | Built |
| 4 | Full-screen terminal interface with charts | Next |
| 5 | Shareholding, announcements, backtest | Not started |
| 6 | SEC EDGAR and global prices | Built for shares listed in the United States; no rating yet |
| 7 | UK, EU and Japan | Not started |

## Development

| Crate | Job |
| --- | --- |
| `stockstar-core` | Types, checks and rating; no network or disk access |
| `stockstar-sources` | One adapter per data source |
| `stockstar-store` | SQLite schema, migrations and queries |
| `stockstar-export` | PDF, Excel and CSV files |
| `stockstar-tui` | The `stockstar` program |

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny --locked check && cargo audit
```

The tests talk to stand-ins for Upstox, DoltHub and the SEC on your own computer. To check
the real connection to Upstox with five companies, run
`cargo run -p stockstar-sources --example zz_probe`.

To publish a release, raise `version` in `Cargo.toml` and merge to `main`. GitHub then
builds the programs for all systems and publishes them.

The importer reads untrusted files, so fuzz it after changing it (needs a nightly
compiler and `cargo-fuzz`):

```sh
mkdir -p fuzz/corpus/results_file
cp crates/stockstar-sources/tests/fixtures/*.xml fuzz/corpus/results_file/
cargo +nightly fuzz run results_file -- -max_total_time=300
```

The PDF uses the font IBM Plex Sans under the
[SIL Open Font License](crates/stockstar-export/fonts/LICENSE.txt).
