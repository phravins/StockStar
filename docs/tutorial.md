# Terminal tutorial

This tutorial takes you from the first start to a rated company with a PDF report. It takes
about ten minutes. You need no experience with terminals.

Every step works in two ways: in the [dashboard](dashboard.md), with a few keys or the mouse, or
with a command. Use what you like better, and mix them as you want.

The company here, Saffron Industries, is made up. Use a real one in its place, such as
`TATASTEEL`, and your terminal shows the real numbers.

**Contents:**
[1 Open a terminal](#1-open-a-terminal) ·
[2 Start StockStar](#2-start-stockstar) ·
[3 Find a company](#3-find-a-company) ·
[4 Get its prices](#4-get-its-prices) ·
[5 Add its results](#5-add-its-results) ·
[6 See the rating](#6-see-the-rating) ·
[7 Write a report](#7-write-a-report) ·
[8 Companies in the United States](#8-companies-in-the-united-states) ·
[9 Every day](#9-every-day) ·
[If something goes wrong](#if-something-goes-wrong)

## 1. Open a terminal

| System | How |
| --- | --- |
| Windows | Press the Windows key, type `Terminal` or `PowerShell`, press Enter |
| macOS | Press Cmd+Space, type `Terminal`, press Enter |
| Ubuntu | Press Ctrl+Alt+T |

You type a command, press Enter, and read the answer below it. In this tutorial a command
starts with `$`. Do not type the `$` itself.

Three keys help everywhere: **↑** brings back the last command, **Tab** completes the name of
a file, and **Ctrl+C** stops a running command. Stopping StockStar loses nothing that it has
already stored.

If StockStar is not on your computer yet, [install it](install.md) first.

## 2. Start StockStar

```console
$ stockstar
```

This opens the dashboard. It is empty at first and says what to do. The line at the bottom
always shows the keys that work, and **q** leaves.

![The dashboard with five companies](images/dashboard-watchlist.png)

For the commands, leave the dashboard and type:

```console
$ stockstar --help
```

![The logo and all commands](images/start.png)

Every command also explains itself, for example with `stockstar help fetch`.

## 3. Find a company

**Dashboard:** press **a** and type a part of the name. Pick the company with **↓** and press
Enter. It is on your watchlist now.

**Command:**

```console
$ stockstar search saffron
Symbol        ID            Traded on       Name
SAFFRONIND    INE034Q01017  NSE and BSE     SAFFRON INDUSTRIES LIMITED
SAFFRONTEX    INE034W01015  NSE and BSE     SAFFRON TEXTILES LIMITED
```

The first column is the **symbol**. You use it in all other commands. Capital letters do not
matter.

## 4. Get its prices

**Dashboard:** nothing to do. The prices of a new company come at once, and later ones each time
you open the dashboard. **Enter** opens the company, and **3** shows its charts.

**Command:**

```console
$ stockstar fetch SAFFRONIND
SAFFRONIND: 2478 days stored, the last is 2026-12-22; up to date to 2026-12-22, 2478 compared with BSE
```

The first time, StockStar gets ten years of prices. Look at the last few days:

```console
$ stockstar prices SAFFRONIND --days 3
SAFFRON INDUSTRIES LIMITED (SAFFRONIND, INE034Q01017)
2478 days of prices in INR, asked for from 2016-12-23 to 2026-12-22
2478 compared with BSE; the market was open on 0 more days without a price here

Day                 Open        High         Low       Close  Close on BSE          Volume  Source
2026-12-18      1,489.10    1,490.40    1,459.00    1,463.80      1,465.25       13,19,086  Upstox, fetched 2026-12-23
2026-12-21      1,462.45    1,481.20    1,461.75    1,473.45      1,473.70       22,36,389  Upstox, fetched 2026-12-23
2026-12-22      1,470.95    1,489.55    1,463.35    1,486.00      1,486.60       19,73,304  Upstox, fetched 2026-12-23
```

`Close` is the price on NSE at the end of the day, and `Close on BSE` the one on the other
exchange. They should be close to each other.

## 5. Add its results

A rating needs the results of the company: revenue, profit, debt and so on. In India the exact
figures are in files that the company sends to the exchange. The exchanges do not let programs
collect them, so you download them yourself. StockStar tells you which ones it needs.

**Dashboard:** open the company and press **4**. The list at the top shows what is missing, and
**o** opens the right pages of the exchange in your browser.

**Command:** `--open` opens the same pages.

```console
$ stockstar results SAFFRONIND --open
SAFFRON INDUSTRIES LIMITED (SAFFRONIND, INE034Q01017)

  MISSING  quarter to 30 September 2026
  MISSING  quarter to 31 March 2026
  MISSING  quarter to 31 March 2025
  MISSING  quarter to 31 March 2024
```

NSE has two pages:

| Quarter | Page on NSE |
| --- | --- |
| March 2025 and later | [Integrated Filing](https://www.nseindia.com/companies-listing/corporate-integrated-filing), under **Integrated Filing - Financials** |
| Before March 2025 | [Financial Results](https://www.nseindia.com/companies-listing/corporate-filings-financial-results) |

There:

1. Find the row of each quarter in the list. Take the **consolidated** row, or the standalone
   one if there is no other.
2. Download its **XBRL** file, which ends in `.xml`. The iXBRL file is for reading only. Do this
   for every quarter in the list.
3. Leave the files in your Downloads folder and **keep their names**, because the names hold
   the filing date.

Then let StockStar read them.

**Dashboard:** press **6**, and then **i** to import all files of your Downloads folder. The list
shows what became of each file.

**Command:**

```console
$ stockstar import
```

It goes through your Downloads folder, takes the results files and leaves everything else
alone. Check that nothing is missing:

```console
$ stockstar results SAFFRONIND
SAFFRON INDUSTRIES LIMITED (SAFFRONIND, INE034Q01017)

  stored   quarter to 30 September 2026, Consolidated, filed 2026-10-24
  stored   quarter to 31 March 2026, Consolidated, filed 2026-05-12
  stored   quarter to 31 March 2025, Consolidated, filed 2025-05-12
  stored   quarter to 31 March 2024, Consolidated, filed 2024-05-12

Everything a rating needs is stored. Run: stockstar rate SAFFRONIND
```

## 6. See the rating

**Dashboard:** the watchlist shows the stars, and Enter opens the company with everything that
they are made of.

![The rating of a company in the dashboard](images/dashboard-overview.png)

**Command:**

```console
$ stockstar rate SAFFRONIND
```

![Everything behind the rating of one company](images/rating.png)

The top line has the stars. Below it are the four parts of the rating with the points of each
measure, the checks that the data passed, and all values with their files.
[Analysing a company](analysis.md) explains how to read them.

`stockstar rate` without a name lists all companies that you have stored.

## 7. Write a report

**Dashboard:** open the company and press **e**.

**Command:**

```console
$ stockstar export SAFFRONIND
SAFFRONIND: 2478 days stored, the last is 2026-12-22; up to date to 2026-12-22, 2478 compared with BSE
Saffron Industries Limited (SAFFRONIND, INE034Q01017)
  /home/you/Downloads/SAFFRONIND-2026-12-23.pdf
  /home/you/Downloads/SAFFRONIND-2026-12-23.xlsx
  /home/you/Downloads/SAFFRONIND-2026-12-23-prices.csv
  /home/you/Downloads/SAFFRONIND-2026-12-23-results.csv
  /home/you/Downloads/SAFFRONIND-2026-12-23-rating.csv
```

The files are in your Downloads folder: a PDF to read, an Excel file to work with, and CSV
files for other programs. This also works without results; the report then has the prices only.

![The summary and the prices in the Excel file](images/excel.png)

## 8. Companies in the United States

These are easier, because their results come by themselves, and the stars with them. In the
dashboard press **a** and type the name or the symbol. In commands, write `US:` in front of the
symbol:

```console
$ stockstar search apple
$ stockstar fetch US:AAPL
$ stockstar rate US:AAPL
$ stockstar export US:AAPL
```

The open source for these prices is slow. In the dashboard the stars come after about a minute, and
the older years follow in the background. A command waits a few minutes for everything, for one
share or for ten, so name several at once: `stockstar fetch US:AAPL US:MSFT US:NVDA`.

With a free key of Twelve Data the prices come within seconds: press **k** in the dashboard and
follow the [three steps](dashboard.md#keys).

About half of the companies there have [no stars](analysis.md#companies-in-the-united-states),
and StockStar says why. Common reasons are fewer than three years of results, no revenue, and
foreign companies whose share stands for an unknown number of their own shares.

![Closing prices of NSE and BSE, a share only on BSE, and a company in the United States](images/bse-and-us.png)

## 9. Every day

**Dashboard:** open it. It fetches what is missing by itself, and marks a company `STALE` when a
new quarter is due. Press **4** on that company to see which file to download.

**Command:**

```console
$ stockstar fetch
$ stockstar rate
```

`fetch` without a name updates every company that you have stored. It asks only for the days
that are missing. After a new quarter, `stockstar results SYMBOL` names the new file to
download.

## If something goes wrong

| What you see | What to do |
| --- | --- |
| The terminal does not find `stockstar` | Close the terminal and open a new one. If that does not help, [install it](install.md) again |
| `no share has the symbol or ISIN …` | Look for the symbol with `stockstar search NAME` |
| `no results are stored for …` | Do [step 5](#5-add-its-results) |
| `no rating` in the list | Run `stockstar rate SYMBOL`. It says what is missing or does not fit |
| `9 of 11 measures` next to the stars | Two measures could not be worked out. `stockstar rate SYMBOL` names them |
| `STALE` next to the stars | New results or prices are due. In the dashboard press `r`, then open the company and press `4`. With commands: `stockstar fetch` and `stockstar results SYMBOL` |
| `the source is busy and gave no prices before …` | What came is stored. Run the same `fetch` later, and it goes on from there |
| Boxes in place of the stars or the logo | Use a newer terminal, on Windows [Windows Terminal](https://aka.ms/terminal) |

If a number looks wrong, see [how to report it](../CONTRIBUTING.md#report-a-wrong-number).

**Next:** [the dashboard](dashboard.md) · [all commands](commands.md) · [analysing a company](analysis.md)
