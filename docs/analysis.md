# Analysing a company

This guide shows how to use StockStar to look at a company, how to read each number, and how
the stars are worked out. If you have not used StockStar before, start with the
[tutorial](tutorial.md).

> A rating sums up past numbers with fixed rules. It does not know the news, the management or
> the plans of a company. The rules are starting choices that have not been tested on past
> data yet. It is not investment advice.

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
| Revenue growth | Latest full year against the one before; banks: interest earned | 0% | 5% | 10% | 15% |
| Profit growth | The same with the profit | 0% | 5% | 10% | 20% |
| Return on equity | Profit of the year as a part of the equity at its end | 5% | 10% | 15% | 20% |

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

The steps are in
[`rules.rs`](../crates/stockstar-core/src/rating/rules.rs).

### What a rating needs

- The fourth-quarter results of the last three years in a row. They include the full year. Up
  to five years are used when they are stored.
- The results of the latest quarter, for the current number of shares.
- One year of daily prices. Up to five years are used.

When a figure is missing, there is no rating, and the missing figure is named.

## Reading the checks

Before anything is rated, StockStar checks the data. `passed` is good, a flag means that you
should look, and a check that stops means no rating.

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

They have prices, results and all exports, but no stars yet, because the steps above were
chosen for India. When you read their numbers:

- Amounts are in the currency of the filing, such as yen for Toyota, while the price is in US
  dollars. So do not divide one by the other.
- One share in the United States can stand for several shares of a foreign company.
- Amounts per share are as filed. After a split, only later filings are on the new scale.

## Working in Excel

`stockstar export SYMBOL --format excel` writes real numbers and dates, so you can go on from
there: sort the prices, draw your own charts, or work out other ratios on the sheet
**Results**. The sheet **Filed values** has the file and filing date of each number.
