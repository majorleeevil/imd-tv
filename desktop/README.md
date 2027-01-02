# IMD TV for Windows, macOS and Linux

The desktop app. To install it, see [Install on your computer](../README.md#install-on-your-computer).

It is written in Rust, with [Slint](https://slint.dev) for its screens and [mpv](https://mpv.io) for playing. `core` holds
playlists, guides, recordings and sync, `player` the connection to mpv, and `app` the screens.

## Build it

You need Rust, and mpv's library: `libmpv-dev` on Debian and Ubuntu, `mpv` on Arch and with Homebrew.

```sh
cargo run --release -p imd-tv
cargo test --workspace
app/tests/use.sh            # uses the app as a person would, against a pretend provider
```

`package/linux.sh`, `package/macos.sh` and `package/windows.ps1` make the packages. Linux packages run on systems as new as
the one they are made on, so releases are made on Ubuntu 24.04. The **Desktop packages** workflow makes all of them.

## Release it

1. Put the version in `app/Cargo.toml` and its changes in `CHANGES.md`.
2. Run the **Desktop packages** workflow and try what it makes.
3. Publish exactly those files as `desktop-v` and the version, **never as the latest release**: TV boxes update to that one.
   `gh release create desktop-v0.1.2 --latest=false --title "IMD TV 0.1.2 for Windows, macOS and Linux" FILES`

The app finds its updates by that tag and those file names (`app/src/updates.rs`).
