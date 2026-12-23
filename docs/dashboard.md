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
[Connecting Upstox](#connecting-upstox) ·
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
| `↑` `↓` or `k` `j`, `PgUp` `PgDn`, `Home` `End` | Move in a list |
| `n` `p` | Next or previous company, on the screens 2 to 5 |
| `Esc` | Back to the watchlist |
| `l` | Messages: everything that was done in the background |
| `u` | [Connect Upstox](#connecting-upstox) |
| `q` or `Ctrl+C` | Leave |

## The mouse

| Mouse | What it does |
| --- | --- |
| Click a screen's name in the top line | Go to that screen |
| Click the search field | Start a search |
| Click a row | Pick it |
| Double-click a row | Open the company, add the share you found, or import the file |
| Click a key in the bottom line | The same as pressing it. Of two arrows, as in `↑↓ move`, the first letter is the first arrow and the rest is the second |
| Turn the wheel | Move in a list or in the messages, and day by day along the chart |
| Click or drag on the chart | Show the price of that day |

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
| New prices, No prices yet | Press `r` |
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

| Key | What it does |
| --- | --- |
| `↑` `↓` | Another company |
| `s` | The sources of the numbers |
| `e` | Write a PDF, an Excel file and CSV files into your Downloads folder |
| `r` | Fetch new prices |
| `b` | Switch between standalone and consolidated results, if both are stored |
| `o` | Open the pages of the exchange with the missing results |

## 3 Charts

![The charts of one company](images/dashboard-charts.png)

The closing price with its average of 200 days, how far the price was below its highest value
until then, and revenue and profit of up to five years.

| Key | What it does |
| --- | --- |
| `y` `t` `m` | One year, three years, or everything |
| `←` `→`, `PgUp` `PgDn` | Move along the chart, by one day or by 20. The top line shows the day, the price and the average |
| `End` | Back to the latest day |

After a split or bonus that the source has not worked into the older prices, the charts begin
on that day and say so.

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

When the dashboard opens, it shows the stored data at once and then fetches what is missing. You
can go on working, and also leave at any time: what has come is stored, and the rest comes the
next time. Prices from the United States take a few minutes the first time, because their open
source is slow.

`stockstar dashboard --offline` fetches nothing until you ask for it.

## Connecting Upstox

Upstox also has results of companies in India, for people with an account there. StockStar can
save the free token for them and test it. It does not use the results yet, because their numbers
still have to be compared with published ones. Until then a company in India needs the
[files of the exchange](tutorial.md#5-add-its-results).

1. Press `u`, and then `Tab` to open the page of Upstox.
2. Log in, open **Analytics**, choose **Generate Token** and copy the token.
3. Paste it into the field with `Ctrl+V`, or `Cmd+V` on a Mac, and press Enter. It shows as dots.

StockStar asks Upstox at once whether the token is accepted, and saves it only then. It is kept in
a file of its own in your user folder, which other programs that you run could read. It is never
in the database, in exported files or in messages, and goes to Upstox only. The environment
variable `STOCKSTAR_UPSTOX_TOKEN` counts more than the file.

## Window and colours

The window needs at least 64 x 18 characters. In a small one some columns are left out; 120 x 36
shows everything.

Set the environment variable `NO_COLOR` to `1` to work without colours. If you see boxes or
question marks in place of stars and charts, use a newer terminal, on Windows
[Windows Terminal](https://aka.ms/terminal).
