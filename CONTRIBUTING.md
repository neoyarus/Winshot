# Contributing to Winshot

Winshot follows the workflow and interaction design of [macshot](https://github.com/sw33tLie/macshot). The `rustshot` branch implements the Windows app in Rust. Keep changes focused and describe which user workflow they improve.

## Get started

1. Install Rust for `x86_64-pc-windows-msvc`, Visual Studio C++ Build Tools and the Windows SDK.
2. Put FFmpeg and ffprobe on PATH, or set `WINSHOT_FFMPEG_DIR` to their directory.
3. Run `cargo build --locked -p winshot`. Launch the debug build with `cargo run --locked -p winshot -- --settings`.
4. For comparisons you can clone the original project to `reference/macshot`. That directory is ignored and has its own Git history.

For changes to capture or editing, read [the development guide](docs/development/PORTING.md). [Release instructions](docs/development/RELEASING.md) cover the models, DLLs and installer.

## Changes and tests

- Submit focused bug fixes directly. For a new behavior specific to Windows, describe the difference and the reason in an issue before making a large change. Propose shared features upstream first.
- Follow existing controls, dimensions, keyboard behavior and Windows terminology. Use `winshot_resources::tr` or `tr_format` with the original localization key.
- Add tests in the affected crate. Favor synthetic images, local fixtures and loopback servers. Keep private screenshots, credentials, personal recordings and signing keys out of the repository.
- Check capture geometry on displays with different scaling and negative coordinates. If hardware testing is unavailable, say which devices or configurations still need verification.
- Keep project files readable across versions. Include a round-trip or recovery test when a format changes.

## Before submitting

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
powershell -ExecutionPolicy Bypass -File scripts\test-ui.ps1
```

Include the changes you made, how to reproduce the issue, and which tests you ran. For a UI change, include an image made with synthetic content. Report security issues through [the private reporting process](SECURITY.md).
