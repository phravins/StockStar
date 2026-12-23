## Which file do I need?

Most PCs and laptops have an Intel or AMD processor. If you are not sure about Linux, run `dpkg --print-architecture` or `uname -m`.

| Your computer | File |
| --- | --- |
| **Ubuntu, Debian, Mint on Intel or AMD** (`amd64`, `x86_64`) | `stockstar_amd64.deb` |
| Ubuntu, Debian, Raspberry Pi OS (64-bit) on ARM (`arm64`, `aarch64`) | `stockstar_arm64.deb` |
| Other Linux on Intel or AMD | `stockstar-linux-x86_64.tar.gz` |
| Other Linux on ARM | `stockstar-linux-aarch64.tar.gz` |
| **Windows 10 and 11** | `stockstar-windows-x86_64.zip` |
| Mac with an Apple chip (M1 and later) | `stockstar-macos-aarch64.tar.gz` |
| Mac with an Intel chip | `stockstar-macos-x86_64.tar.gz` |

The files for Macs may follow a little later than the others.

On Ubuntu, Debian and Mint, these two commands take the right file by themselves:

```sh
wget https://github.com/phravins/StockStar/releases/latest/download/stockstar_$(dpkg --print-architecture).deb
sudo apt install ./stockstar_$(dpkg --print-architecture).deb
```

The [installation guide](https://github.com/phravins/StockStar/blob/main/docs/install.md) has all other systems.
