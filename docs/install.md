# Installation

| Your computer | How |
| --- | --- |
| Ubuntu, Debian, Linux Mint, Pop!_OS and their relatives | [`sudo apt install`](#ubuntu-debian-and-their-relatives) |
| Fedora, Arch, openSUSE and any other Linux | [Install script](#other-linux-distributions) |
| Windows 10 and 11 | [PowerShell](#windows) |
| macOS 11 or later | [Terminal](#macos) |

There are ready-made programs for x86-64 and ARM64 on Linux, for Apple and Intel chips on
macOS, and for 64-bit Windows.

## Ubuntu, Debian and their relatives

### From a file

Download the package and give it to `apt`:

```sh
wget https://github.com/phravins/StockStar/releases/latest/download/stockstar_$(dpkg --print-architecture).deb
sudo apt install ./stockstar_$(dpkg --print-architecture).deb
```

You can also download it in your browser from the
[releases page](https://github.com/phravins/StockStar/releases/latest). Take
`stockstar_amd64.deb` for Intel and AMD, which most PCs and laptops have, or
`stockstar_arm64.deb` for ARM. `dpkg --print-architecture` says which one yours is. Then run:

```sh
sudo apt install ~/Downloads/stockstar_amd64.deb
```

The `./` or the folder in front of the name matters. Without it `apt` looks for a package
with that name in its own lists.

To update, do the same again with the new file.

If `apt` ends with `dpkg returned an error code (1)`, the reason is in the lines above it:

| What you see | What to do |
| --- | --- |
| `package architecture (arm64) does not match system (amd64)` | This is the file for another processor. Take the one that `dpkg --print-architecture` names |
| `Errors were encountered while processing:` and the name of another package | StockStar is installed. The other package had a problem before; `sudo dpkg --configure -a` tries to finish it |
| `couldn't be accessed by user '_apt'` | Nothing. This is only a note |

### By name

`apt` finds a package by its name only in the sources that it knows, and StockStar is not
part of Debian or Ubuntu. A release that has the file `stockstar.sources` on the
[releases page](https://github.com/phravins/StockStar/releases/latest) is such a source.
Add it once (this needs Ubuntu 22.04, Debian 12 or later):

```sh
sudo wget -P /etc/apt/sources.list.d https://github.com/phravins/StockStar/releases/latest/download/stockstar.sources
sudo apt update
sudo apt install stockstar
```

From then on `sudo apt upgrade` updates StockStar together with everything else. The lists
are signed, and `apt` refuses them if someone changed them.

### Remove it

```sh
sudo apt remove stockstar
sudo rm -f /etc/apt/sources.list.d/stockstar.sources
```

If you installed StockStar with the script before, delete that copy as well, or your
terminal may keep using it: `rm ~/.local/bin/stockstar`.

## Other Linux distributions

The script downloads the program, compares its checksum and puts it into `~/.local/bin`. It
needs no administrator rights. Run it again to update.

```sh
curl -fsSL https://raw.githubusercontent.com/phravins/StockStar/main/install.sh | sh
```

`wget -qO- ADDRESS | sh` works as well if you have no `curl`. The program itself needs
nothing but the root certificates of your system (`ca-certificates`), which almost every
system has.

## Windows

Open **PowerShell** (press the Windows key and type `PowerShell`), paste this and press
Enter. Run it again to update. You need no administrator rights.

```powershell
irm https://raw.githubusercontent.com/phravins/StockStar/main/install.ps1 | iex
```

[Windows Terminal](https://aka.ms/terminal), which is part of Windows 11, shows the logo and
the stars best.

## macOS

Open **Terminal** (press Cmd+Space and type `Terminal`), paste this and press Enter. Run it
again to update.

```sh
curl -fsSL https://raw.githubusercontent.com/phravins/StockStar/main/install.sh | sh
```

## Check that it works

Open a new terminal window and run:

```sh
stockstar --version
stockstar search tata steel
```

If the terminal does not find `stockstar`, close it and open a new one. The next step is the
[tutorial](tutorial.md).

## By hand

Download the file for your computer from the
[releases page](https://github.com/phravins/StockStar/releases/latest), unpack it, and put
`stockstar` (`stockstar.exe` on Windows) into a folder on your PATH. `SHA256SUMS` on the same
page lists the checksums.

| Computer | File |
| --- | --- |
| Windows | `stockstar-windows-x86_64.zip` |
| Mac with an Apple chip (M1 and later) | `stockstar-macos-aarch64.tar.gz` |
| Mac with an Intel chip | `stockstar-macos-x86_64.tar.gz` |
| Linux on Intel or AMD | `stockstar-linux-x86_64.tar.gz` |
| Linux on ARM64 | `stockstar-linux-aarch64.tar.gz` |

## From the source code

You need [Rust](https://rustup.rs) 1.97 or later and a C compiler.

```sh
git clone https://github.com/phravins/StockStar
cd StockStar
cargo install --locked --path crates/stockstar-tui
```

## Where things are

| | Program | Your data |
| --- | --- | --- |
| Linux, with `apt` | `/usr/bin/stockstar` | `~/.local/share/stockstar` |
| Linux, with the script | `~/.local/bin/stockstar` | `~/.local/share/stockstar` |
| macOS | `~/.local/bin/stockstar` | `~/Library/Application Support/stockstar` |
| Windows | `%LOCALAPPDATA%\Programs\StockStar` | `%APPDATA%\stockstar` |

To remove StockStar, delete the program (or use `sudo apt remove stockstar`) and, if you
want, your data. All data is in one file, `stockstar.db`, which you can copy as a backup.
