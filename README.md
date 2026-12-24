<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/logo-dark.svg">
    <img src="docs/images/logo-light.svg" alt="Stock⭐" height="110">
  </picture>
</p>

<p align="center">
  <b>Prices, results and ratings of listed companies, in your terminal.</b><br>
  India (NSE and BSE) and the United States. No account, no API key.
</p>

<p align="center">
  <a href="https://github.com/phravins/StockStar/releases/latest"><img src="https://img.shields.io/github/v/release/phravins/StockStar?label=release" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-blue" alt="Licence: MIT"></a>
  <img src="https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-grey" alt="Windows, Linux and macOS">
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="docs/tutorial.md">Tutorial</a> ·
  <a href="docs/commands.md">Commands</a> ·
  <a href="docs/README.md">All guides</a>
</p>

![The dashboard with a watchlist of five companies, their stars and prices](docs/images/dashboard-watchlist.png)

<p align="center"><sub>The companies in all pictures are made up, and so are their numbers.</sub></p>

## What it does

- **A dashboard in the terminal** with your watchlist, ratings and price charts, worked with
  the mouse or a few keys. Everything is also a command, for scripts.
- **All shares on NSE and BSE** and about 5,700 listed in the United States, with daily
  prices of many years. In India there are prices for 5,538 of 5,587 shares.
- **Ratings from 1 to 5 stars** for companies in India and the United States, from fixed rules
  that you can [read](docs/analysis.md#the-measures) and with every number behind them.
- **PDF, Excel and CSV files** about each company.
- **Numbers that you can trace.** Each one keeps its source. A price that cannot be right is
  held back, and when a figure is missing, StockStar says so and does not guess.

## Install

**Ubuntu, Debian, Linux Mint** and their relatives:

```sh
wget https://github.com/phravins/StockStar/releases/latest/download/stockstar_$(dpkg --print-architecture).deb
sudo apt install ./stockstar_$(dpkg --print-architecture).deb
```

**Windows 10 and 11**, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/phravins/StockStar/main/install.ps1 | iex
```

**macOS**, on Apple and Intel chips, in Terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/phravins/StockStar/main/install.sh | sh
```

The [installation guide](docs/install.md) has other Linux distributions, updating, removing
and building from source.

## First steps

```sh
stockstar
```

opens the [dashboard](docs/dashboard.md). Press `a`, type the name of a company and press
Enter: its prices come by themselves. Enter opens it, `3` shows its chart, `k` takes a
[free key](docs/dashboard.md#keys) for faster prices, `e` writes a PDF,
an Excel file and CSV files, and `q` leaves.

| Rating | Charts |
| --- | --- |
| ![The rating of a company and what it is made of](docs/images/dashboard-overview.png) | ![Candles, volume, fall from the highest price, revenue and profit](docs/images/dashboard-charts.png) |

The same with commands:

```sh
stockstar search tata steel    # find the symbol of a company
stockstar fetch TATASTEEL      # get its prices
stockstar export TATASTEEL     # write a PDF, an Excel file and CSV files
stockstar export US:AAPL       # the same for a company in the United States
```

A company in the United States then has its stars, if its filings hold what a rating needs. A
company in India also needs its results. The [tutorial](docs/tutorial.md) shows how to add them
in a few minutes.

The files that `e` and `stockstar export` write:

![Two pages of the PDF of a company in India, and the first one of a company in the United States](docs/images/pdf.png)

## Guides

| Guide | What is in it |
| --- | --- |
| [Installation](docs/install.md) | Every system, updating, removing, building from source |
| [Terminal tutorial](docs/tutorial.md) | From the first start to a rated company, step by step |
| [Dashboard](docs/dashboard.md) | The six screens and all keys |
| [Commands](docs/commands.md) | Every command and option, with examples |
| [Analysing a company](docs/analysis.md) | How to read prices, results and the rating, and how the stars are worked out |
| [Data and accuracy](docs/data.md) | Where the data comes from, how it is checked, what is missing, and what you may do with it |
| [Development](docs/development.md) | How the code is built, tested and released |
| [Contributing](CONTRIBUTING.md) | How to report a wrong number or send a change |

## Status

Prices, results, rating, export and the dashboard work today. Not done yet: results of companies
in India without downloading files, and shares that are listed only in the UK, the EU or Japan.
The import of Indian results has been tested with made-up files, but not yet with real filings.
More under [known gaps](docs/data.md#known-gaps).

## Licence

StockStar is under the [MIT licence](LICENSE). The data is not part of it and has
[rules of its own](docs/data.md#what-you-may-do-with-the-data): prices in India are for
private use only.

StockStar places no orders, and nothing it shows is investment advice.
