# Development

How StockStar is built, tested and released. To send a change, read
[Contributing](../CONTRIBUTING.md) as well.

## Set up

You need [Rust](https://rustup.rs) 1.97 or later and a C compiler.

```sh
git clone https://github.com/phravins/StockStar
cd StockStar
cargo run -- --db test.db search tata steel
```

`--db` keeps your own database out of your experiments.

## Layout

| Crate | Job |
| --- | --- |
| [`stockstar-core`](../crates/stockstar-core) | Types, checks and rating; no network or disk access |
| [`stockstar-sources`](../crates/stockstar-sources) | One adapter per data source: Upstox, DoltHub, the SEC, the European Central Bank and XBRL files |
| [`stockstar-store`](../crates/stockstar-store) | SQLite schema, migrations and queries |
| [`stockstar-export`](../crates/stockstar-export) | PDF, Excel and CSV files |
| [`stockstar-tui`](../crates/stockstar-tui) | The `stockstar` program: the commands, and the dashboard in `src/dashboard` |

```
source ──> stockstar-sources ──> checks in stockstar-core ──> stockstar-store
                                                                   │
           terminal, PDF, Excel, CSV <── rating in stockstar-core <┘
```

The dashboard reads the local database only, so its screens never wait. What needs the network
or takes time goes to `worker.rs`, which has threads and database connections of its own and
reports back over a channel. A stored company opens in less than 200 ms; that is the limit for
every change.

## Rules of the code

- **No guesses.** A value that is missing or cannot be right is held back with a reason. It is
  never replaced by an estimate or a zero.
- **Exact numbers.** Amounts are `Decimal`, never floating point numbers.
- **Every value keeps its source**, date and checksum.
- **Only sources that allow it.** No program may collect data from the websites of NSE and BSE.
- **No real prices in the repository.** Tests, pictures and examples use made-up companies,
  because prices in India may not be passed on.
- `unsafe` code is forbidden, and `unwrap` is allowed only in tests.

## Checks

CI runs all of these on every push, the tests on Linux, macOS and Windows:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny --locked check && cargo audit
```

The tests of the dashboard press keys and read the screen that it draws in memory
([`tests.rs`](../crates/stockstar-tui/src/dashboard/tests.rs)). The others talk to stand-ins
for the sources on your own computer. To check the real connection to Upstox with five companies,
run `cargo run -p stockstar-sources --example zz_probe`. With a token it also saves the answers
about their results in `target/upstox-answers`.

### Testing the stars on past years

```sh
cargo run --release -p stockstar-tui --example zz_backtest fetch 120
cargo run --release -p stockstar-tui --example zz_backtest
```

The first command gets companies in the United States and ten years of their prices, which takes
hours. The second rates them on past days with nothing but the results filed by then, and compares
the stars with the year after. Run it before and after a change to the rules, and choose with the
first half of the companies only.

A new command or option has to be described in [`commands.md`](commands.md), or a test fails.

The importer reads untrusted files, so fuzz it after changing it (needs a nightly compiler and
`cargo-fuzz`):

```sh
mkdir -p fuzz/corpus/results_file
cp crates/stockstar-sources/tests/fixtures/*.xml fuzz/corpus/results_file/
cargo +nightly fuzz run results_file -- -max_total_time=300
```

## Packages

| File | Job |
| --- | --- |
| [`install.sh`](../install.sh), [`install.ps1`](../install.ps1) | Install the latest release for one user |
| [`packaging/deb.sh`](../packaging/deb.sh) | Makes the `.deb` file |
| [`packaging/apt.sh`](../packaging/apt.sh) | Turns the files of a release into a signed source for `apt` |
| [`packaging/test-apt.sh`](../packaging/test-apt.sh) | Installs the package with the real `apt`, as a file and by name. Only for computers that can be thrown away |

To build the package on Debian or Ubuntu (needs `musl-tools`):

```sh
rustup target add x86_64-unknown-linux-musl
cargo build --release --locked --package stockstar-tui --target x86_64-unknown-linux-musl
python3 scripts/licenses.py > target/licenses.txt
packaging/deb.sh target/x86_64-unknown-linux-musl/release/stockstar amd64 target/licenses.txt target
```

## Releases

Raise `version` in `Cargo.toml`, run `cargo build` so that `Cargo.lock` follows, and merge to
`main`. GitHub then builds the programs for all systems, tries the installers and publishes
the release.

The release comes out as soon as the programs for Linux and Windows are tested. Those for macOS
are added to it when GitHub has a free Mac. GitHub sometimes has none and cancels the job after 15
minutes. Then open the run under **Actions** and press **Re-run failed jobs**, and they are added
later.

### Turning on `sudo apt install stockstar`

`apt` accepts a source only when its lists are signed. The key belongs to the owner of the
repository, so it is made once by hand. Without it, a release still has the `.deb` files, but
no source for `apt`.

1. Make the key, on Linux, macOS or in Git Bash on Windows:

   ```sh
   export GNUPGHOME="$(mktemp -d)"
   gpg --batch --passphrase '' --quick-generate-key "StockStar packages" ed25519 sign never
   gpg --armor --export-secret-keys > apt-signing-key.asc
   ```

2. On GitHub, open **Settings → Secrets and variables → Actions → New repository secret**. The
   name is `APT_SIGNING_KEY`, and the value is the whole text of `apt-signing-key.asc`.
3. Keep the file in a safe place, such as a password manager, and delete it from the folder.
   Never commit it. With a new key everyone has to add the source again.

The next release then has `stockstar.sources`, and the steps under
[By name](install.md#by-name) work.
