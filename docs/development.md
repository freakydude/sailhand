# Development

Build Sailhand, try it without a printer and check a change. How pull requests are handled: [Contributing](https://github.com/freakydude/sailhand/blob/main/CONTRIBUTING.md#pull-requests).

## Build

Development happens on Linux. Install Rust with [rustup](https://rustup.rs) (`rust-toolchain.toml` picks the version)
and on Debian or Ubuntu these libraries:

```bash
sudo apt install libfontconfig1-dev libxkbcommon-dev libinput-dev libudev-dev
cargo build --release -p sailhand
```

On Arch Linux `scripts/setup-linux.sh` checks the environment and names the missing packages.

## Try it without a printer

`fake-moonraker` simulates Moonraker and Klipper on `127.0.0.1`:

```bash
cargo run -p fake-moonraker -- --profile voron --port 7125   # the simulated printer
cargo run -p sailhand -- -m http://127.0.0.1:7125            # the app, in a window
```

Other profiles are for example `basic`, `happy-hare`, `afc` and `toolchanger`;
`cargo run -p fake-moonraker -- --help` lists the options.

## Check

```bash
scripts/verify.sh              # format, Clippy, tests, builds and UI previews
scripts/verify.sh --snapshot   # also renders the screens to PNG, for UI changes
```
