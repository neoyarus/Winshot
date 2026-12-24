# Winshot third-party notices

The [packaged notices and license texts](scripts/packaging/THIRD-PARTY-NOTICES.txt) cover Phosphor Icons, ONNX Runtime, DirectML, the Microsoft Visual C++ runtime, FFmpeg, and the ISNet, YOLOX-S, RetinaFace, PP-OCRv5 and YuNet models. The [Phosphor license](src/Winshot/Resources/Icons/PHOSPHOR-LICENSE.txt) also accompanies the embedded icons.

The release build copies the native components' notices into the installer and collects Rust dependencies from [Cargo.lock](Cargo.lock). The [license collection script](scripts/packaging/rust-licenses.ps1) writes the library names, versions and available license texts to `licenses\RUST-CRATES.txt` in the packaged application. The FFmpeg folder under `licenses` identifies the bundled build and its source.

See [NOTICE.md](NOTICE.md) for the original macshot attribution and [LICENSE](LICENSE) for Winshot's license.
