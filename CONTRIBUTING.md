# Contributing to StockStar

Thank you for helping. Reports of wrong numbers are worth as much as code.

## Report a wrong number

Open an [issue](https://github.com/phravins/StockStar/issues/new) with:

- the company and the command that you ran
- the day or period, and the number that StockStar shows
- the right number, and where it is published
- the output of `stockstar --version`

Do not attach your database or exported files, because
[prices in India may not be passed on](docs/data.md#what-you-may-do-with-the-data). One or two
numbers are enough.

## Report another problem

Say what you did, what you expected and what happened, and name your system. If a results file
cannot be imported, add the output of `stockstar inspect FILE`.

## Suggest a data source

It has to allow programs to use and keep the data, and it should need no account. Please add a
link to its terms. Services that scrape other websites are not used, and neither is Yahoo Finance.

A free source for results of companies in India that says where its numbers come from is wanted
most. [Fincrux](docs/data.md#results-from-fincrux) does not say it, so its results need a key of the
user and are marked as not official.

## Send a change

1. For anything larger than a small fix, open an issue first, so that nobody works for nothing.
2. Fork the repository and make a branch from `main`.
3. Read [Development](docs/development.md), above all the
   [rules of the code](docs/development.md#rules-of-the-code).
4. Add a test that fails without your change.
5. Update the guides in [`docs`](docs/README.md) if something works differently now.
6. Run the checks:

   ```sh
   cargo fmt --all --check
   cargo clippy --workspace --all-targets --locked -- -D warnings
   cargo test --workspace --locked
   ```

7. Open a pull request. Say what changes for the user and how you tested it.

**Commits:** one topic each, with a first line that says what the change does, such as "Hold
back prices from days without trading".

**Rating rules:** a change to the steps or weights needs a reason that others can check, such as
a [test on past years](docs/development.md#testing-the-stars-on-past-years).

## Licence of your work

StockStar is under the [MIT licence](LICENSE). By sending a change you agree that it is
published under the same licence.
