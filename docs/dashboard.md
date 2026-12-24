# Dashboard

The dashboard shows everything that StockStar knows, in the whole terminal window. You work it
with the keyboard or the [mouse](#the-mouse).

```sh
stockstar
```

opens it, and `q` leaves. The line at the bottom always shows the keys of the current screen.

**Contents:**
[Screens](#the-six-screens) ·
[Mouse](#the-mouse) ·
[Watchlist](#1-watchlist) ·
[Overview](#2-overview) ·
[Charts](#3-charts) ·
[Filings](#4-filings) ·
[Sources](#5-sources) ·
[Import](#6-import) ·
[Data in the background](#data-in-the-background) ·
[Keys](#keys) ·
[Window and colours](#window-and-colours)

## The six screens

| Key | Screen | What it answers |
| --- | --- | --- |
| `1` | Watchlist | Which companies do I follow, and what are their stars and prices? |
| `2` | Overview | Why does this company have these stars? |
| `3` | Charts | How did its price, revenue and profit develop? |
| `4` | Filings | Which results are stored, and which are missing? |
| `5` | Sources | Where does each number come from, and which checks did it pass? |
| `6` | Import | Which results files are on my computer? |

These keys work on every screen:

| Key | What it does |
| --- | --- |
| `1` to `6`, `Tab`, `Shift+Tab` | Go to a screen, the next one or the one before |
| `↑` `↓`, `PgUp` `PgDn`, `Home` `End` | Move in a list |
| `n` `p` | Next or previous company, on the screens 2 to 5 |
| `Esc` | Back to the watchlist |
| `l` | Messages: everything that was done in the background |
| `k` | [Keys](#keys) of data services, for faster prices and more results |
| `q` or `Ctrl+C` | Leave |

## The mouse

| Mouse | What it does |
| --- | --- |
| Click a screen's name in the top line | Go to that screen |
| Click the search field | Start a search |
| Click a row | Pick it |
| Double-click a row | Open the company, add the share you found, or import the file |
| Click a key in the bottom line | The same as pressing it. Of two arrows, as in `↑↓ move`, the first letter is the first arrow and the rest is the second |
| Turn the wheel | Move in a list or in the messages, and zoom in the [chart](#3-charts) |
| Click, drag, or drag with the right button in the chart | Show a day, move through time, or measure |

The dashboard takes the clicks that the terminal would use itself. To mark text for copying, hold
`Shift` while you drag; some terminals on a Mac use `Option` or `Fn`. Where a right click used to
paste, use `Ctrl+V`, or `Cmd+V` on a Mac. After you leave the dashboard, the mouse works in the
terminal as before.

## 1 Watchlist

![The watchlist](images/dashboard-watchlist.png)

| Key | What it does |
| --- | --- |
| `a` or `/` | Search all shares in India and the United States by name, symbol, ISIN or BSE number. Enter opens a company of your list, or adds another one to it |
| `Enter` | Open the company |
| `d` | Take it off the list. Its data stays stored |
| `r` | Fetch new prices of all companies on the list |

A company also comes onto the list when you import its results, or use `stockstar fetch SYMBOL`
or `stockstar export SYMBOL`.

The last column says how good the data is:

| Data | Meaning |
| --- | --- |
| All checks passed | Nothing to do |
| STALE: new data due | Results of a newer quarter are out: press `4` to see which |
| Prices on their way | They are being fetched, and the stars follow |
| New prices, No prices yet | Press `r` |
| Not official results | They come from a [data service](data.md#results-from-fincrux) and not from the filings |
| Results missing | A rating needs results that are not stored: press `4` |
| No results to rate | The results of this company cannot be rated: `2` says why |
| 9 of 11 measures | The other two could not be worked out: `2` and `5` say why |
| Loss: capped at 2 stars | The latest year ended with a loss |
| 1 figure held back | A number in a file cannot be right and is not used: `4` shows which |
| Check failed, Note | One of the checks found something: `5` shows what |

## 2 Overview

![The overview of one company](images/dashboard-overview.png)

The stars, the four parts they are made of, and the strong and weak points behind them.
[Analysing a company](analysis.md) explains every measure. A measure that had to be left out is
named with the reason. Without a rating, this screen says why there is none.

When you open a company with stars, a red notice reminds you to double-check before you invest. It
closes after 10 seconds, or with any key or click. A red line stays below the stars, and is also in
the PDF and the Excel file.

While the exchanges in India are open, the price of today so far stands below the last closing
price, with its time. It is new every minute, is not final, and never counts for the stars.

| Key | What it does |
| --- | --- |
| `↑` `↓` | Another company |
| `s` | The sources of the numbers |
| `e` | Write a PDF, an Excel file and CSV files into your Downloads folder |
| `r` | Fetch new prices |
| `b` | Switch between standalone and consolidated results, if both are stored |
| `o` | Open the pages of the exchange with the missing results |

## 3 Charts

![The chart of one company](images/dashboard-charts.png)

The price as candles, with its volume below, and revenue and profit of up to five years. It is drawn
from the exact prices that are stored.

| Mouse | What it does |
| --- | --- |
| Turn the wheel | Zoom in and out. The day below the mouse stays where it is |
| Drag | Move through time |
| Click | Show the date, open, high, low, close, change and volume |
| Drag with the right button | Measure between two days: the change in price and in percent, and the days |
| Click `1M` to `All`, or a switch | Show that range, or turn something on or off |

| Key | What it does |
| --- | --- |
| `[` `]` | A shorter or a longer range. `y` shows one year, `t` three years and `0` everything |
| `+` `-` | Zoom |
| `←` `→` | Go from candle to candle with the cross-hair |
| `PgUp` `PgDn` | Move through time |
| `Home` `End` | The first candle that is shown, or the latest day |
| `x` | Start to measure at the cross-hair; then move it with `←` `→` |
| `c` | Candles or a line |
| `d` `w` `m` | One candle a day, a week or a month |
| `a` | The average of 200 days, those of 20, 50 and 200 days, or none |
| `i` | RSI over 14 days: above 70 the price rose fast, and below 30 it fell fast |
| `f` | How far the price is below its highest close until then |
| `g` | Even steps in percent, so that a rise by 10% looks the same at every price |
| `Esc` | Take away the cross-hair, then back to the watchlist |

- **No day is left out.** When there are more days than columns, one candle stands for a week or a
  month, and the upper edge says so.
- **`R`** marks a day on which results were filed, and **`S`** a split or a new scale. After a
  split or bonus that the source has not worked into the older prices, compare only the days since.
- **The candle of today** is dim while the market is open, because it is not final.
- In a small window there is room for either RSI or the fall. The one that you asked for last is
  shown.

## 4 Filings

The quarters that a rating needs, stored or missing, and every results file with its date and
version. `o` opens the pages of the exchange with the missing files.

## 5 Sources

The [checks](data.md) of the data, where the prices came from, and the file, date and checksum
of every single figure. `b` switches between standalone and consolidated.

## 6 Import

Lists the results files (XBRL) in your Downloads folder.

| Key | What it does |
| --- | --- |
| `i` | Import all of them. Files without results do no harm, and nothing is stored twice |
| `Enter` | Import only the picked one |
| `f` | Type another folder or file |
| `r` | Look again, after a new download |

The [tutorial](tutorial.md#5-add-its-results) shows where to download them.

## Data in the background

When the dashboard opens, it shows the stored data at once and then fetches what is missing. It
looks for new days and results again every hour. You can go on working, and also leave at any time:
what has come is stored, and the rest comes the next time.

Prices from the United States come within seconds with a [key](#keys). Without one they come from a
slow open source: the newest 13 months first, which is what the stars need, in about a minute, and
the older years after that.

`stockstar dashboard --offline` fetches nothing until you ask for it.

## Keys

StockStar works without any key. Two free ones make it better:

| Service | What you get | Free limit | Where |
| --- | --- | --- | --- |
| [Twelve Data](data.md#prices-from-twelve-data) | Prices in the United States within seconds, checked with a second source | 800 requests a day, 8 a minute | [twelvedata.com/register](https://twelvedata.com/register) |
| [Fincrux](data.md#results-from-fincrux) | Results of companies on NSE without downloading files. They are not official | 5 requests a day | [fincrux.org](https://fincrux.org), under **API Keys** |

**Fincrux is still switched off in this version.** You can save its key, but its results are not used
until those of five companies were compared with their published reports.

1. Press `k`, and pick the service with `↑` `↓` or a click. `Tab` opens its page.
2. Sign up there and copy the key.
3. Paste it into the field with `Ctrl+V`, or `Cmd+V` on a Mac, and press Enter. It shows as dots.

StockStar asks the service at once whether it accepts the key, and saves it only then. `Delete`
removes a saved key. Each one is kept in a file of its own in your user folder, which other programs
that you run could read. It is never in the database, in exported files or in messages, and goes to
its own service only.

For scripts, the environment variables `STOCKSTAR_TWELVEDATA_KEY` and `STOCKSTAR_FINCRUX_KEY` count
more than the files.

## Window and colours

The window needs at least 64 x 18 characters. In a small one some columns are left out; 120 x 36
shows everything.

Set the environment variable `NO_COLOR` to `1` to work without colours. If you see boxes or
question marks in place of stars and charts, use a newer terminal, on Windows
[Windows Terminal](https://aka.ms/terminal).
