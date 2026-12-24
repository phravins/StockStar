# Commands

```
stockstar [--db FILE] COMMAND [OPTIONS]
```

| Get data | | Look at it | | Check it | |
| --- | --- | --- | --- | --- | --- |
| [`search`](#search) | Find a share | [`prices`](#prices) | Daily prices | [`filings`](#filings) | Files and versions |
| [`fetch`](#fetch) | Prices, and US results | [`rate`](#rate) | Stars | [`inspect`](#inspect) | What a file contains |
| [`results`](#results) | Which files are needed | [`show`](#show) | Results with sources | [`verify`](#verify) | Compare with published numbers |
| [`import`](#import) | Read results files | [`companies`](#companies) | What is stored | | |
| | | [`export`](#export) | PDF, Excel, CSV | | |

`stockstar` alone opens the [dashboard](dashboard.md), where all of this works with the mouse or
a few keys. `stockstar --help` lists the commands, and `stockstar help COMMAND` explains one.

![Searching for a share, fetching prices and rating four companies](images/fetch-and-rate.png)

## Naming a company

Wherever a command takes a company, you can write any of these:

| | Example |
| --- | --- |
| Symbol | `TCS` |
| ISIN | `INE467B01029` |
| Number on BSE | `532540` |
| `US:` and the symbol, for a share in the United States | `US:AAPL` |

A symbol without `US:` means the share in India if there is one, and otherwise the one in the
United States. So `INFY` is Infosys in India and `US:INFY` its share in New York, and `AAPL`
works too.

## Options for every command

| Option | What it does |
| --- | --- |
| `--db FILE` | Uses another database file. The environment variable `STOCKSTAR_DB` does the same |
| `-h`, `--help` | Explains the command |
| `-V`, `--version` | Prints the version (only `stockstar --version`) |

Dates are written as `YYYY-MM-DD`. Set the environment variable `NO_COLOR` to `1` for output
without colours.

---

## dashboard

Opens the [dashboard](dashboard.md), as `stockstar` alone does. It needs a terminal window of at
least 64 x 18 characters.

```sh
stockstar dashboard --offline
```

| Option | What it does |
| --- | --- |
| `--offline` | Shows what is stored, and fetches nothing until you press `r` or add a company |

Where there is no terminal, as in a script, `stockstar` alone prints the help.

The keys of data services are entered in the dashboard. Scripts can set them with the environment
variables `STOCKSTAR_TWELVEDATA_KEY` and `STOCKSTAR_FINCRUX_KEY`.

## search

Finds shares in India and the United States by symbol, name, ISIN or BSE number.

```sh
stockstar search tata steel
stockstar search INE467B01029
```

```console
$ stockstar search saffron
Symbol        ID            Traded on       Name
SAFFRONIND    INE034Q01017  NSE and BSE     SAFFRON INDUSTRIES LIMITED
SAFFRONTEX    INE034W01015  NSE and BSE     SAFFRON TEXTILES LIMITED
```

## fetch

Gets the daily prices that are missing and, for companies in the United States, their results and
the exchange rates that some of them need. With a [key](dashboard.md#keys) prices in the United
States come within seconds.

```sh
stockstar fetch TCS INFY                # these companies
stockstar fetch US:AAPL US:TM           # five years of prices, and all results
stockstar fetch TCS --from 2000-01-01   # go back further
stockstar fetch                         # update every company that is stored
stockstar fetch --all                   # every share on NSE and BSE
```

| Option | What it does |
| --- | --- |
| `--from DATE` | Goes back to this date, in India at most to January 2000. Without it the first fetch gets 10 years, and 5 in the United States without a key |
| `--all` | Fetches every share on NSE and BSE. This takes over two hours the first time |

A later fetch asks only for new days. After a split or bonus it gets the whole history again.

## prices

Shows the latest stored prices, how many days were compared with the other exchange, and
everything that was held back.

```sh
stockstar prices TCS
stockstar prices TCS --days 30
```

| Option | What it does |
| --- | --- |
| `--days NUMBER` | How many of the latest days to show. The default is 10 |

## results

Says which results a rating still needs, and where to get them.

```sh
stockstar results TCS --open
```

| Option | What it does |
| --- | --- |
| `--open` | Opens the pages of the exchange in your browser |

## import

Reads results files (XBRL) of companies in India. Files that are stored already are not read
twice, and a corrected filing becomes a new version.

```sh
stockstar import                  # all results files in your Downloads folder
stockstar import FILE FOLDER      # these files, and all files in this folder
```

| Option | What it does |
| --- | --- |
| `--isin ISIN` | The ISIN of the company, if the file does not state it |
| `--filed DATE` | The day of the filing, if the file name does not show it |
| `--form FORM` | The layout, if it is detected wrongly: `ind-as`, `nbfc`, `banking` or `non-ind-as` |
| `--replace` | Reads a stored file again, to correct its ISIN or layout |

## rate

Rates companies from 1 to 5 stars, or says what is missing. A measure that had to be left out is
named with the reason.

```sh
stockstar rate            # all companies, one line each
stockstar rate TCS        # everything behind one rating
```

```console
$ stockstar rate
Symbol        Rating     Points  Year to     Prices to   Remarks
BANYANSTL     no rating       -  2026-03-31  -           No daily prices are stored
MONSOONBNK    ★★★★☆        3.75  2026-03-31  2026-12-22
NEEMSOFT      ★★★★☆        3.70  2026-03-31  2026-12-22
SAFFRONIND    ★★★★☆        3.82  2026-03-31  2026-12-22
```

| Option | What it does |
| --- | --- |
| `--basis BASIS` | `standalone` or `consolidated`. The default is consolidated, if it is stored |

[Analysing a company](analysis.md) explains the rating.

## export

Gets the latest prices and writes everything about one company into files.

```sh
stockstar export TCS
stockstar export TCS --format pdf
stockstar export TCS --format excel,csv --to Reports
```

| Option | What it does |
| --- | --- |
| `--format FORMAT` | `pdf`, `excel` or `csv`, or several with commas. The default is all three |
| `--to FOLDER` | Where to put the files. The default is your Downloads folder |
| `--basis BASIS` | `standalone` or `consolidated` |
| `--offline` | Uses the stored prices and does not go online |

![The files that one export writes](images/export.png)

- **PDF:** A4 pages with the rating, a price chart, results by year and quarter, the balance
  sheet, prices, checks and sources.
- **Excel:** real numbers and dates that you can sort, filter and calculate with, on the sheets
  Summary, Rating, Results, Filed values, Prices, Prices by year and Checks.
- **CSV:** the exact values for other programs, one file each for prices, results and rating.

All files are written from the same tables, so they always agree.

## show

Lists the stored figures of a company. Each one has its filing date, version and file.

```sh
stockstar show TCS
stockstar show TCS --as-of 2025-06-30
```

| Option | What it does |
| --- | --- |
| `--basis BASIS` | `standalone` or `consolidated` |
| `--as-of DATE` | Uses only filings made on or before this date, so you see what was known then |

## filings

Lists the imported files of a company with their versions and checksums, and the figures that
were held back with the reason.

```sh
stockstar filings TCS
```

## companies

Lists all stored companies with their kind, number of filings and the latest results.

```sh
stockstar companies
```

## inspect

Shows what a results file contains, without storing anything.

```sh
stockstar inspect FILE
```

| Option | What it does |
| --- | --- |
| `--form FORM` | Reads the file with this layout: `ind-as`, `nbfc`, `banking` or `non-ind-as` |
| `--raw` | Lists every tag and value, also of a file that cannot be imported |

## verify

Compares stored figures with published ones that you typed in, to check the data yourself.

1. Copy [`accuracy/example.toml`](../accuracy/example.toml).
2. Type in numbers from the published results of the company.
3. Run:

```sh
stockstar verify my-company.toml
```

For a company in the United States, write `share = "US:AAPL"` in place of the ISIN. The file can
use these names: `revenue`, `interest_earned`, `interest_expended`, `other_income`,
`total_income`, `finance_costs`, `depreciation`, `total_expenses`, `gross_profit`,
`operating_profit`, `profit_before_tax`, `tax_expense`, `net_profit`, `net_profit_owners`,
`net_profit_minority`, `net_profit_ordinary`, `basic_eps`, `diluted_eps`, `total_assets`,
`total_equity`, `equity_owners`, `equity_minority`, `equity_preferred`, `total_liabilities`,
`equity_and_liabilities`, `reserves_and_surplus`, `borrowings_non_current`,
`borrowings_current`, `borrowings`, `deposits`, `advances`, `gross_npa`, `net_npa`,
`paid_up_equity`, `face_value`, `cash_from_operations`, `shares_outstanding`, `average_shares`
and `public_float`.

---

## For scripts

| Exit code | Meaning |
| --- | --- |
| 0 | Everything worked |
| 1 | Something is missing, did not match or went wrong. The output says what |
| 2 | The command was typed wrongly |
