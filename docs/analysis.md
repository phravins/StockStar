# Analysing a company

This guide shows how to use StockStar to look at a company, how to read each number, and how
the stars are worked out. If you have not used StockStar before, start with the
[tutorial](tutorial.md).

> A rating sums up past numbers with fixed rules. It does not know the news, the management or
> the plans of a company. The rules are starting choices that have not been tested on past
> data yet. It is not investment advice. **Double-check the figures with the company's report before
> you invest.**

## A look at one company in five steps

| Step | Command | Questions to ask |
| --- | --- | --- |
| 1 | `stockstar prices SYMBOL` | Are the prices up to date? Do both exchanges agree? Was anything held back? |
| 2 | `stockstar rate SYMBOL` | Which of the four parts pulls the stars up or down? |
| 3 | The same output, under **Checks** | Is anything flagged or stale? |
| 4 | `stockstar show SYMBOL` | How did revenue, profit and debt change over the years? |
| 5 | `stockstar export SYMBOL` | Read the PDF, or go on calculating in the Excel file |

To compare companies, store all of them and run `stockstar rate`. Compare companies of the same
trade: a P/E that is normal for a software company is high for a steel maker.

![Everything behind the rating of one company](images/rating.png)

## Reading the rating

The stars are the weighted average of four parts, rounded. The number next to them, such as
`3.70 of 5`, is the average before rounding. So look at it as well: 3.49 and 3.51 are almost the
same company, but have 3 and 4 stars.

| Part | Weight | It asks |
| --- | --- | --- |
| Performance | 35% | Does the company grow, and does it earn well on the money of its owners? |
| Losses and risk | 25% | Did it lose money, does it owe much, and how far did the price fall? |
| Valuation | 20% | How much do you pay for the profit and for the equity? |
| Price trend | 20% | Where does the price stand against its past? |

The parts often disagree, and that is worth knowing. A company with 5 points for performance
and 1 for valuation is a good company at a high price.

### The measures

Each measure earns 1 to 5 points on fixed steps, and a part is the average of its measures. The
tables show the value that is needed for 2, 3, 4 and 5 points. Anything worse than the value
for 2 points earns 1 point.

**Performance**, for all companies:

| Measure | How it is worked out | 2 points | 3 | 4 | 5 |
| --- | --- | --- | --- | --- | --- |
| Revenue growth a year | From the oldest stored full year to the latest, three to five years; banks in India: interest earned | 0% | 5% | 10% | 15% |
| Profit growth a year | The same with the profit | 0% | 5% | 10% | 20% |
| Return on equity | Profit of the latest year as a part of the equity at its end | 5% | 10% | 15% | 20% |
| Cash behind the profit | Cash from the business over the same years, as a part of the profit. Not for banks and other lenders, whose cash goes out as loans | 50% | 80% | 100% | 120% |

**Losses and risk**; the third row depends on the kind of company:

| Measure | How it is worked out | 2 points | 3 | 4 | 5 |
| --- | --- | --- | --- | --- | --- |
| Years with a loss | In the last three to five full years | 2 | 1 | | 0 |
| Largest price fall | From a high to a later low, in up to five years | 60% | 45% | 35% | 25% |
| Companies: debt to equity | All borrowings against the equity | 2 | 1 | 0.5 | 0.25 |
| Banks: net NPA | Loans that are not paid back, after provisions, as a part of all loans | 6% | 3% | 1% | 0.5% |
| Other lenders: equity to assets | Own money as a part of everything the lender has | 8% | 11% | 15% | 20% |

**Valuation**:

| Measure | How it is worked out | 2 points | 3 | 4 | 5 |
| --- | --- | --- | --- | --- | --- |
| P/E | Value of all shares against the profit of the latest full year | 50 | 30 | 20 | 12 |
| P/E of lenders | | 40 | 25 | 15 | 10 |
| P/B | Value of all shares against the equity at the end of that year | 8 | 4 | 2 | 1 |
| P/B of lenders | | 5 | 3 | 2 | 1 |

**Price trend**:

| Measure | How it is worked out | 2 points | 3 | 4 | 5 |
| --- | --- | --- | --- | --- | --- |
| Against 200-day average | Latest close against the average of the last 200 days | −10% | 0% | 5% | 15% |
| One-year return | Latest close against the one a year ago, without dividends | −20% | 0% | 10% | 25% |

Profit and equity are those of the company's own shareholders, without the part of minority
owners. A few cases have a fixed result:

- A loss in the latest year caps the rating at 2 stars.
- Without a profit, P/E earns 1 point. When the company owes more than it owns, the measures
  that need its equity earn 1 point.
- Growth from a loss has no percentage. Back to a profit earns 3 points, and no profit in
  either year 1 point.
- Cash without a profit over the years earns 3 points, and neither of them 1 point.

The steps are in
[`rules.rs`](../crates/stockstar-core/src/rating/rules.rs).

### What a rating needs

- The fourth-quarter results of the last three years in a row. They include the full year. Up
  to five years are used when they are stored.
- The results of the latest quarter, for the current number of shares.
- One year of daily prices. Up to five years are used.

When a figure is missing, there is no rating, and the missing figure is named. Three measures may
be left out instead: debt to equity, net NPA, and cash behind the profit. The part is then the
average of its other measures, and the rating says so, as in `9 of 11 measures`, with the reason.
Two companies with different measures left out cannot be compared as closely.

## Reading the checks

Before anything is rated, StockStar checks the data. `passed` is good, a flag means that you
should look, and a check that stops means no rating.

| Check | What it stops or flags |
| --- | --- |
| Identity | Flags an ISIN that was typed in because the file does not state it |
| Basis | Stops amounts in a currency without an official exchange rate; flags years on different accounting standards. Standalone and consolidated are never mixed |
| Balance sheet | Stops when assets differ from equity plus liabilities by more than rounding |
| Four quarters | Flags quarters that do not add up to the year. Only in India: companies in the United States file no fourth quarter |
| Revisions | Names restated filings; the latest version is used |
| Number of shares | Stops when it does not fit the filed earnings per share, when the shares were split or prices rescaled after the last results, or when the price does not fit the filed value of the public's shares |
| Splits and bonuses | Stops on a price jump that trading cannot explain within the two years compared; leaves out prices before an older one |
| Source | Flags results that come from a data service and not from the official filings, and names what was held back |
| Freshness | Flags results that are due and days not fetched as STALE; stops when a full year is overdue or the last price is over 30 days old |

Passing them shows that the data is consistent and can be traced, not that the company's
figures are true.

## Useful questions and how to answer them

**What was known on a certain day?** `stockstar show SYMBOL --as-of 2025-06-30` uses only
filings made up to then, in the version of that day.

**Consolidated or standalone?** Consolidated figures include the companies that a company owns
and are usually the ones to look at. `--basis standalone` shows the company alone, if you have
imported those files.

**Were results changed later?** `stockstar filings SYMBOL` lists all versions.

**Can I trust a price jump?** `stockstar prices SYMBOL` names the last jump that everyday trading
cannot explain. It can be a demerger, or a split that the source missed. Do not compare
the prices before and after it.

**Can I check the numbers myself?** Yes. Type a few from the published results into a file and
run [`stockstar verify`](commands.md#verify).

## Companies in the United States

They are rated by the same rules, from what they file with the SEC. In a sample of 300 of them,
chosen by lot in December 2026, 141 had what a rating needs. The others have no stars, for one of
these reasons:

| No stars for | Why |
| --- | --- |
| Foreign companies such as SAP and Infosys | One share there can stand for several of their own shares, or for a part of one. The list of the exchange has to say how many. For Alibaba it does: eight |
| Foreign companies whose newest report is missing, such as Toyota | It is not in the open data of the SEC yet |
| Companies without revenue, mostly young drug makers | There is no growth to judge |
| Companies with fewer than three years of results | Growth over so short a time says little |
| Companies whose number of shares does not fit | Profit divided by shares has to give the filed earnings per share, and the count on the cover page has to be near the average. Otherwise P/E and P/B would be guesses |
| Property trusts, funds and shell companies | Their profit does not show what they earn |

When you read the numbers of the others:

- Amounts are in the currency of the filing, such as yuan for Alibaba, and the price is in US
  dollars. For P/E and P/B the price is converted with the official rate of the European Central
  Bank, which the check **Basis** names.
- Amounts per share are as filed. After a split, only later filings are on the new scale.
- Debt to equity is left out for about every third company, because its filing does not state all
  borrowings in a way that can be added up.
- Banks are judged without their bad loans, which are not in the open data in one form.
- P/B leaves out the equity of preferred shareholders when it is filed, but return on equity
  counts it. For banks this makes a small difference.
- Prices are compared with the value of the public's shares that companies file once a year, and with
  a [key](dashboard.md#keys) also with a second source. A price jump is flagged and does not stop the rating, because
  prices there have no daily limits.

## Working in Excel

`stockstar export SYMBOL --format excel` writes real numbers and dates, so you can go on from
there: sort the prices, draw your own charts, or work out other ratios on the sheet
**Results**. The sheet **Filed values** has the file and filing date of each number.
