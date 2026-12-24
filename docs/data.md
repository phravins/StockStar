# Data and accuracy

**Contents:**
[Where the data comes from](#where-the-data-comes-from) ·
[Prices in India](#prices-in-india) ·
[Results in India](#results-in-india) ·
[The United States](#the-united-states) ·
[Known gaps](#known-gaps) ·
[What you may do with the data](#what-you-may-do-with-the-data)

## Where the data comes from

| | Source | How it gets here |
| --- | --- | --- |
| Prices in India | NSE and BSE, through the public price history of [Upstox](https://upstox.com) | `stockstar fetch` |
| Results in India | The files (XBRL) that companies send to NSE and BSE | You download them, then `stockstar import` |
| The same without files, not official | [Fincrux](https://fincrux.org), a data service, with a free key. **Still switched off** | `stockstar fetch` |
| Prices in the United States | [Twelve Data](https://twelvedata.com), with a free key | `stockstar fetch` |
| The same without a key, and to compare them | [post-no-preference/stocks](https://www.dolthub.com/repositories/post-no-preference/stocks), an open database on DoltHub | `stockstar fetch` |
| Results in the United States | The [open data](https://www.sec.gov/search-filings/edgar-application-programming-interfaces) of the SEC, the market regulator | `stockstar fetch` |
| Exchange rates | The [reference rates](https://www.ecb.europa.eu/stats/policy_and_exchange_rates/euro_reference_exchange_rates/html/index.en.html) of the European Central Bank | With the results that need them |

Only the two services with a key need an account, and StockStar works without them. You enter the
keys in the [dashboard](dashboard.md#keys). NSE and BSE forbid programs to collect data from their
websites, so StockStar does not do that.

Values are stored as exact decimals together with their source, date and checksum.

## Prices in India

A share on both exchanges is shown with its prices on NSE and its closing price on BSE. Each
price is checked before it is used:

| Check | What happens |
| --- | --- |
| The market was open on that day | A price from a day without trading is held back |
| Open and close lie between the day's low and high, nothing is zero or negative, and the day has only one price | Such days are held back |
| The price fits the one of the same share on BSE | Days on a wrong scale, as after a split that was missed on one side, are held back. Other large differences are kept and named |
| The prices belong to this share | Prices from before the company was listed, or of another share, are held back |
| The price does not jump several times up and later back by the same factor | The days in between are held back |
| The past still has the same prices as before | After a split or bonus the whole history is fetched again, so old and new prices never mix |
| No other jump that trading cannot explain, as in a demerger | The last one is named, and earlier prices are left out of the rating |

While the market is open, the dashboard shows the price of today so far. It is not stored and never
used for the stars.

Prices that are held back are never used, and `stockstar prices` and the exported files name
each of them with the reason.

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

The two exchanges are separate markets, so small differences are normal. Shares that trade on
only one exchange cannot be compared, so fewer errors are found there.

## Results in India

No free source offers the exact results of all companies without an account. So you download
the files, and [`stockstar results`](commands.md#results) tells you which ones. The
[tutorial](tutorial.md#5-add-its-results) shows each step.

- A figure that a file states in two different ways is held back.
- An empty figure counts as missing and not as zero.
- A restated filing becomes a new version, and the old one stays.

The import has been tested with made-up files in the official layout, but not yet with real
filings. To check a company yourself, use [`stockstar verify`](commands.md#verify).

### Results from Fincrux

**They are still switched off.** Before StockStar uses them, the results of five companies, as the
service gives them, are compared with their published reports.

Fincrux is a data service and not an official source. It does not say where its results come from,
and it covers only companies on NSE. Its web pages were compared with the reports for March 2026 and
2025 in December 2026:

| | Sales | Profit | Earnings per share |
| --- | --- | --- | --- |
| TCS, Tata Steel | same | same | same |
| Reliance Industries | 1.8% lower, as taxes are taken off | same | same |
| Bajaj Finance | same | same | up to 0.5% lower |
| HDFC Bank | same (2026) | with the part of minority owners | up to 0.3% lower |

So StockStar uses them with care:

- **Official files count more.** As soon as the files of a company are there, only they are used. The
  two are never mixed.
- Every rating from this service says that it does not come from the official filings, also in
  exported files.
- Assets have to equal liabilities, the number of shares has to fit the market value, and the
  earnings per share have to fit the profit. What does not fit is held back with a reason.
- Amounts are rounded to whole crore. An amount that is too small for that is held back.
- The profit of the shareholders is worked out from the earnings per share, and only for years in
  which the number of shares did not change.
- Total assets are not used, because they were up to 1.6% lower than published.
- A key allows 5 requests a day. StockStar asks about a company only when new results can be out, and
  goes on the next day when they are used up.

## The United States

### Results from the SEC

They are exactly as the companies filed them. Each figure keeps its filing, filing date,
currency and accounting standard (US GAAP or IFRS). Amounts are never converted. Only for P/E and
P/B of a company that keeps its books in another currency, the price is converted with the
official rate, and the rating names the rate and its day.

- Revenue, profit, earnings per share or total assets of Microsoft, Nvidia, Walmart,
  JPMorgan, Coca-Cola and Toyota were compared with their published results for the last
  full year available. All of them agreed.
- In December 2026 every yearly figure behind the stars of Apple, Microsoft, Walmart, JPMorgan and
  Alibaba, and the results of SAP, were compared with their announcements and annual reports for
  the latest year. All that these print agreed, the borrowings added up from their parts included.
- A check for contradictions over 71 large companies and 9,951 of their periods found
  some revenue totals smaller than one of their parts. Such totals are now held back.
- Many foreign companies send a yearly report only, and the newest one is often missing
  from the open data. In December 2026 that was so for TSMC, Sony, Toyota and Infosys,
  for example. StockStar then names the report that is missing.
- A figure that a company files in an unusual way is left out, such as the revenue of
  Novartis.
- Debt is filed in many ways. It is used only when one total or all of its parts are there. A
  missing part counts as unknown, never as zero.
- When a filing states the profit without saying whether minority owners have a part of it, it
  counts as the profit of the shareholders only if it gives the filed earnings per share to
  within 1%.
- About 200 of the shares have no results, mostly new listings, funds, trusts and banks
  that do not file with the SEC. A few more file nothing that is in the open data, such
  as ICICI Bank.

### Prices from Twelve Data

With a [key](dashboard.md#keys), ten years of prices of a share come within seconds.

- The symbol, the currency and the exchange in the answer have to be the right ones.
- A day that is not over yet is left out, and impossible prices are held back.
- The closing prices of the last year are compared with those on DoltHub in the background. Days that
  differ by more than 1% are named.
- In December 2026 all 1,270 closing prices of Apple since 2021 agreed in both sources to within
  0.1%.
- Shares that Twelve Data does not have come from DoltHub.

### Prices from DoltHub

Without a key all prices come from here.

- Impossible prices are held back.
- Prices are adjusted for the splits that the database lists, but not for spin-offs, like the
  one of GE in April 2024.
- Symbols are given to other companies again: until January 2022 `META` was a small fund. So
  prices from before a pause of more than 30 days are held back.
- Without a key there is no second source to compare the prices with, so they are less certain than
  those in India. Once a year companies file what the shares of the public are worth. A rating
  needs a price that fits it.
- The database is slow. The newest 13 months, which the stars need, come first and take about a
  minute for up to ten shares. Five years take about three minutes, and longer when it is busy. If
  some days do not come, StockStar says so and goes on from there the next time.

World indices are left out, because the open values differ from the official closing values.

## Known gaps

- Companies that are listed neither in India nor in the United States are not covered yet.
- About half of the companies in the United States have no stars, and StockStar
  [says why](analysis.md#companies-in-the-united-states).
- Results of companies in India have to be downloaded by hand until
  [Fincrux](#results-from-fincrux) is switched on, and always for companies that are only on BSE.
- There are no live prices for the United States.
- Results of insurers in India cannot be imported.
- A bonus issued after the latest stored results, but before the first fetch, cannot be
  seen in the prices. P/E and P/B are then too low until the next results are imported.
- Upstox does not document how it adjusts prices. Past prices are adjusted for most
  splits and bonuses, but not for demergers, and it lacks some splits, mostly those of
  small companies that are only on BSE. `stockstar prices` names such a jump; do not
  compare the prices before and after it.

## What you may do with the data

The [MIT licence](../LICENSE) covers the program, not the data.

**Prices in India: private use only.** They are free to use but not open data. The
[usage policy](https://upstox.com/developer/api-documentation/api-usage-policy) of Upstox
allows private use, including keeping the data, and forbids passing it on. So do not
publish your database or the exported files. The policy also says that users need an
Upstox account, although its staff
[say](https://community.upstox.com/t/critical-security-bug-v3-historical-intraday-data-not-protected/14072)
that the price history is open to all. Opening an account settles the question.

**Prices from Twelve Data** are for your own use only, by the
[terms](https://twelvedata.com/terms) of the free plan. Do not pass on files with them.

**Results from Fincrux** are for personal research, and the service does not say whether it may pass
them on. Keep them to yourself.

**Prices from DoltHub** are under
[CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/): you may pass them on if
you name the source and keep the licence.

**Results from the SEC** are public information.

**Exchange rates** of the European Central Bank are free to use if you name the source.
