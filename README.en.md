<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/xserial-icon-dark.png" />
  <source media="(prefers-color-scheme: light)" srcset="resources/icons/xserial.png" />
  <img src="resources/icons/xserial.png" alt="xSerial" width="72" height="72" />
</picture>

<h1>xSerial</h1>

<p><strong>A native Windows serial workbench for embedded engineers — high-throughput logging, VT100 terminal, real-time Trice decoding, and multi-channel waveform analysis in one app</strong></p>

<p>Rust 2024 · GPUI · Direct3D 11 &nbsp;·&nbsp; Zero Electron Overhead &nbsp;·&nbsp; Portable &amp; Offline-Ready</p>

<p>
  <a href="https://github.com/Hush-xv/xSerial/releases"><img src="https://img.shields.io/github/v/release/Hush-xv/xSerial?include_prereleases&style=flat-square&labelColor=161b22&color=0ea5e9" alt="Release" /></a>
  <a href="https://github.com/Hush-xv/xSerial/actions/workflows/release.yml"><img src="https://img.shields.io/github/actions/workflow/status/Hush-xv/xSerial/release.yml?style=flat-square&labelColor=161b22&label=CI%20%2F%20Release" alt="CI / Release" /></a>
  <img src="https://img.shields.io/badge/Windows-x64-1f2937?style=flat-square&labelColor=161b22" alt="Windows x64" />
</p>

<p>
  <a href="https://github.com/Hush-xv/xSerial/releases"><img src="https://img.shields.io/github/downloads/Hush-xv/xSerial/total?label=Asset%20downloads&amp;color=16a34a&amp;style=flat-square&amp;labelColor=161b22" alt="Total release asset downloads including checksums" /></a>
  <a href="https://github.com/Hush-xv/xSerial/stargazers"><img src="https://img.shields.io/github/stars/Hush-xv/xSerial?label=Stars&amp;color=eab308&amp;style=flat-square&amp;labelColor=161b22" alt="GitHub Stars" /></a>
  <a href="https://github.com/Hush-xv/xSerial/forks"><img src="https://img.shields.io/github/forks/Hush-xv/xSerial?label=Forks&amp;color=64748b&amp;style=flat-square&amp;labelColor=161b22" alt="GitHub Forks" /></a>
</p>

<p>
  <strong><a href="https://github.com/Hush-xv/xSerial/releases">Download Portable</a></strong>
  &nbsp;&nbsp;·&nbsp;&nbsp;
  <a href="#core-capabilities">Capabilities</a>
  &nbsp;&nbsp;·&nbsp;&nbsp;
  <a href="#interface--themes">Screenshots</a>
  &nbsp;&nbsp;·&nbsp;&nbsp;
  <a href="#quick-start">Quick Start</a>
  &nbsp;&nbsp;·&nbsp;&nbsp;
  <a href="#build-from-source">Build</a>
  &nbsp;&nbsp;·&nbsp;&nbsp;
  <a href="README.md">中文</a> / <strong>English</strong>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/01-workspace-trend.png" />
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/03-serial-terminal.png" />
  <img src="docs/screenshots/01-workspace-trend.png" alt="xSerial workspace with live multi-channel trend plot" width="100%" />
</picture>

<sub>Serial log / interactive terminal · 60 s RX/TX throughput monitor · Multi-channel live trend plot (adapts automatically to GitHub Dark / Light theme)</sub>

</div>

---

## Trice performance on an STM32H750

The firmware sends an ID and arguments. xSerial uses the matching `til.json` dictionary to reconstruct text in Rust. With `li.json`, you can trace a message to its source. Plot a numeric argument directly and jump from a spike to the original record.

At **921,600 baud**, the board sent **5,960 vs 3,399 logs/s** with Trice and `my_printf` respectively (**+75.3%**). At 115,200 and 3,000,000 baud the firmware reported **+77.6%** and **+70.3%**.

| Payload | Mean MCU cycles per call, text → Trice | CPU cycles saved |
|---|---:|---: |
| Tick | 7,270 → 2,923 | 59.7% |
| Voltage + current | 9,950 → 3,509 | 64.7% |
| Temperature + voltage + current | 13,725 → 3,949 | 71.2% |

These results apply to [our STM32H750 port at the time of testing](docs/trice-performance.md) at 480 MHz, 8N1, with 10,000 calls per payload. Framing and buffering affect the results. The desktop COBS benchmark measured **1.59 million records/s** in memory, excluding UART and UI.

**Try it without hardware** · Run `.\xserial.exe --virtual-pair --trice-demo` in the extracted release folder.

[Demo and sample data](docs/demo.md) · [Measurements and reproduction](docs/trice-performance.md) · [Contribute](CONTRIBUTING.md) · [Developer guide](docs/development.md)

## Core Capabilities

- **High-Throughput Logging & Fast Navigation**: Native Windows `OVERLAPPED` async serial I/O with hot-plug notifications, zero-allocation UTF-8 / GBK / HEX highlighting, `F2` bookmarks, overview ruler, optional TX→RX latency badges, and layout presets.
- **Native Rust Trice v2.0.0 Decoder**: Runs directly in-process without an external Go binary; auto-detects `COBS / TCOBSv1 / NONE` framing and supports configured XTEA decryption, with live dictionary hot-reload, jump-to-source, pre-trigger fault capture, and dual `.xlog` offline diffing.
- **100k-Point Live Waveforms & FFT Analysis**: Up to 8 parallel channels with extrema-preserving downsampling, device-side clock axis, numeric pre-trigger capture, lossless derived/filtered channels, A/B cursor metrics (Vpp / AC RMS / duty cycle), and on-demand background Radix-2 FFT.
- **Interactive Terminal, Transfers & Multi-Session Lab**: VT100 / xterm true-color terminal with 4 embedded shell presets, cancelable UART hardware `Break`, multi-line paste guard, XMODEM / YMODEM firmware transfers, and TCP / UDP bridging with timeline comparison.

<details>
<summary>View full feature matrix &amp; technical specifications</summary>

| Area | Details |
|---|---|
| **Serial Log & Browsing** | Native Windows `OVERLAPPED` async I/O, hot-plug detection, burst packet coalescing & edge wakeup, idle / fixed-length / delimiter framing, multi-condition filter views, critically damped spring scrolling & smooth low-rate tailing, 10 px magnetic scrollbar overview ruler, minimum log-height guard, two-step clear confirmation, rolling disk archive, and multi-window config conflict merge |
| **Interactive Serial Terminal** | VT100 / xterm-256color / ITU T.416 true color, DEC line-drawing charset, alternate screen, xterm SGR mouse reporting (`Shift` forces local selection), cancelable Win32 hardware `Break`, multi-line paste confirmation & line pacing, 10,000-line scrollback search (`Ctrl+Shift+F`) & `.txt` export, SecureCRT-style select-to-copy / right-click paste, and quick-command bar (`01–07`) |
| **Trice Real-Time Decoding** | Pure-Rust `trice-protocol` engine verified against official `trice v2.0.0`, automatic framing detection, XTEA decryption, manual or CI post-build dictionary registration (`xserial-trice` CLI), conflict-safe hot reload, IDE jump-to-source, pre/post-trigger window snapshots, offline `.xlog` replay, and side-by-side comparison |
| **Waveforms & Signal DSP** | Unified interactions & log-to-plot reverse sync across Trend and Trice scopes, extrema-preserving decimation, multi-threaded anti-aliased rasterization (`BandPool`) with two-stage GPU texture cache, device hardware clock axis, numeric pre-trigger (threshold / hysteresis / slope), lossless derived math & median/EMA filters, cursor metrics (Vpp / AC RMS / P5–P99 percentiles / zero-crossing frequency & duty / step overshoot), and on-demand FFT spectrum |
| **Protocols, Transfers & Joint Lab** | XMODEM-128 / XMODEM-1K / YMODEM / raw binary transfers, 128-slot persistent command library (JSON import/export), auto-reply & smart sequences, binary protocol templates (COBS/SLIP deframing, LUT checksums, linear zero-offset calibration), non-blocking TCP/UDP backpressure handling, guarded serial bridging, and multi-session timeline alignment |

</details>

---

## Interface & Themes

<p align="center">
  <img src="docs/screenshots/05-prism-themes.png" alt="Four Prism themes overview" width="100%" />
  <br />
  <sub>Classic Light / Dark plus 4 Prism themes (Crystal Light · Warm Alabaster · Obsidian Dark · Warm Carbon) with toggleable optical effects and companion</sub>
</p>

<p align="center">
  <img src="docs/screenshots/02-trice-decode.png" alt="Real-time Trice v2.0.0 decoding" width="100%" />
  <br />
  <sub><strong>Native Trice v2.0.0 Decoding</strong> · Auto-framing detection, severity/file filters, jump-to-source, and fault snapshots</sub>
</p>

<details>
<summary>View Settings Center &amp; live theme preview</summary>

<p align="center">
  <img src="docs/screenshots/04-settings-themes.png" alt="Settings center and theme preview" width="100%" />
  <br />
  <sub>Settings Center · Light/dark theme preview cards, 80%–150% UI scaling, online update check, and custom keybindings</sub>
</p>

</details>

---

## Quick Start

- **Ready to Use (Portable ZIP)**: Download `xSerial-*-win-x64.zip` (with `SHA256SUMS.txt`) from [GitHub Releases](https://github.com/Hush-xv/xSerial/releases), extract to any writable folder, and double-click `xserial.exe`. No runtime installer or command line required.
- **Try Without Hardware (`--virtual-pair`)**: No board plugged in? Open a terminal in the extracted folder and launch any built-in demo:

> [!TIP]
> `--virtual-pair` creates an in-memory `VIRT1 <-> VIRT2` loopback pair without touching physical COM ports.

```powershell
# Dual virtual serial loopback (test text / HEX traffic and interactive terminal)
.\xserial.exe --virtual-pair

# Virtual loopback + 3-channel live numeric trend demo (voltage / current / temperature)
.\xserial.exe --virtual-pair --trend-demo

# Built-in Trice v2.0.0 decoding demo (auto-detects TCOBSv1-d16 with multi-level logs)
.\xserial.exe --virtual-pair --trice-demo
```

<details>
<summary>Hardware debugging workflows (terminal presets / Trice dictionaries / waveforms &amp; FFT)</summary>

#### 1. Embedded Shell / U-Boot / Linux Console
1. Select your COM port on the left rail, verify baud rate and `8N1`, click **Open**, and switch the top mode bar to **Terminal**.
2. Open **Terminal Options ▾** on the bottom bar to apply a target preset in one click:
   - **Linux / U-Boot**: no local echo · `\r` · `DEL 0x7F`
   - **RT-Thread / FreeRTOS CLI**: LF→CRLF · `\r\n` · `BS 0x08`
   - **AT Modem**: local echo · `\r\n` · `BS 0x08`
   - **Bare-Metal UART**: local echo · LF→CRLF · `\r\n` · `DEL 0x7F`
3. Frequent actions stay one click away on the bottom bar: `Ctrl+C` interrupt, `Break` (250 ms UART hardware break), `Sync Size` (`stty`), `Quick` command strip, and `Transfer` (XMODEM / YMODEM).

#### 2. Registering a Trice Project Dictionary
- **Manual**: Open **Trice Settings → Dictionary Manager → Add Project**, pick `til.json` (plus optional `li.json` and source root), and enable auto-load & file watching.
- **CI / IDE Post-Build Automation**:

```bat
set "PROJECT_NAME=DemoBoard"
xserial-trice.exe register --til "C:\work\DemoBoard\Tools\trice\til.json"
```

#### 3. Live Waveforms, Derived Channels & FFT
- **Text / Binary Serial**: Open **Monitor → Log Watch → + Numeric**, configure regex or binary protocol templates (COBS/SLIP deframing, linear offset calibration, device clock axis, numeric pre-trigger), and optionally stack derived math or median/EMA filter channels.
- **Trice Logs**: Click any numeric Trice record and choose **Add to Waveform** for pointer-centered zoom, drag pan, `F11` focus mode, `A/B` cursor metrics, and background FFT on frozen intervals.

</details>

<details>
<summary>Keyboard shortcuts (Global / Log / Terminal)</summary>

| Scope | Shortcut | Action |
|---|---|---|
| **Global** | `Ctrl+,` | Open Settings Center (themes, Prism optics, UI scale, updates, keybindings) |
| **Global** | `Ctrl+/` | Open in-app shortcut cheatsheet |
| **Global** | `F11` / `Esc` | Toggle waveform focus mode / close popups & search bar |
| **Log** | `Ctrl+F` / `Ctrl+L` | Find in log / clear log (3 s in-place confirmation when log has data) |
| **Log** | `F2` / `Shift+F2` | Jump to next / previous line bookmark |
| **Log** | `Home` / `PageUp` / `PageDown` | Smooth log paging and navigation |
| **Terminal** | `Ctrl+C` | Send `0x03` interrupt immediately (also aborts queued paste) |
| **Terminal** | `Ctrl+Shift+C` / `V` | Copy selection / paste (prompts confirmation for ≥ 3 lines) |
| **Terminal** | `Ctrl+Shift+F` | Search 10,000-line terminal scrollback (`Enter` / `Shift+Enter`) |
| **Terminal** | `Ctrl+Shift+R` | Reset VT100 terminal state machine |
| **Terminal** | `Shift+PageUp` / `PageDown` / `End` | Browse terminal scrollback / jump to bottom |
| **Terminal** | `Shift+Right-Click` / `Shift+Drag` | Open context menu / force local selection during mouse reporting |

</details>

---

## Build from Source

Requires **Windows 10 / 11 x64**, **Rust (edition 2024, `rust-version = 1.100`)**, and **Visual Studio 2022 C++ Build Tools & Windows SDK** (Python 3.11+ optional for offline release packaging).

```powershell
# Build Release binaries (xserial.exe and xserial-trice.exe)
cargo fetch --locked --target x86_64-pc-windows-msvc
cargo build --locked --offline --release -p xserial-lab --bin xserial --bin xserial-trice

# Run full workspace unit & protocol regression tests
cargo test --locked --offline --release --workspace
```

<details>
<summary>Repository layout &amp; offline release packaging</summary>

```text
xSerial/
├── crates/
│   ├── serial-core/         # Headless core: log document buffer, numeric/DSP/FFT engine, VT100/xterm
│   ├── serial-app/          # Windows OVERLAPPED serial, TCP/UDP transport, hot-plug & background watch
│   ├── trice-protocol/      # Pure-Rust Trice v2.0.0 TREX decoder, COBS/TCOBSv1, XTEA & dictionaries
│   ├── prism/               # Prism optical materials, wallpaper scheduling & companion animations
│   ├── argus-gpui-kit/      # Reusable desktop UI interaction components
│   └── argus-gpui-logic/    # Headless waveform, table layout, selection & search logic
├── src-gpui/                # GPUI desktop host (log, terminal, Trice, scope, XMODEM/YMODEM, automation)
├── resources/               # App icons and Prism media assets
├── packaging/               # Offline Windows x64 packager, presets & third-party license inventory
├── .github/workflows/       # GitHub Actions Windows x64 test & release workflow
└── docs/                    # Guides, screenshots, and changelog
```

Binaries are written to `target\release\xserial.exe` and `target\release\xserial-trice.exe`. To build the verified offline distribution archive (`xSerial-Full-win-x64.zip`, `xSerial-Source.zip`, and `SHA256SUMS.txt`), see [packaging/BUILD.txt](packaging/BUILD.txt) and run `python -I -B packaging/build.py`.

</details>

---

## Documentation

- [Offline Build & Packaging (ZH)](packaging/BUILD.txt) — Offline release packaging and checksum verification
- [Changelog (ZH)](docs/CHANGELOG.md) — Release notes and architectural evolution

---

## License & Credits

xSerial has not granted a separate license for its original work. Third-party code, ports, modifications and assets retain their applicable licenses, credits and notices. This statement does not restrict rights granted under those licenses.

- Desktop framework and UI components are built on **GPUI** and **Argus** (AGPL-3.0 / Apache-2.0; see `packaging/licenses/vendor/` and `packaging/licenses/crates/`).
- Prism optics, wallpapers, and companion interactions are adapted from **Obsidian Prism** (© 2026 RMvdesi) and **Codex Prism** (XiGuaOhh, GPL-3.0; see `packaging/licenses/Codex-Prism/`).
- Trice protocol compatibility and bundled reference tool come from **rokath/trice v2.0.0** (MIT; see `packaging/licenses/Trice/` and `crates/trice-protocol/TRICE-LICENSE.md`).
- Full Rust dependency license inventory is listed in `packaging/licenses/Rust-dependencies.txt`. This project is independently developed and is not affiliated with or endorsed by the upstream authors.
