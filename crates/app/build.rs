fn main() {
    println!("cargo:rerun-if-env-changed=WINSHOT_VERSION");
    let version =
        std::env::var("WINSHOT_VERSION").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").into());
    let numeric = version.split(['-', '+']).next().unwrap();
    let parts: Vec<u16> = numeric
        .split('.')
        .map(|v| {
            v.parse()
                .expect("Version components must fit a Windows file version")
        })
        .collect();
    assert_eq!(parts.len(), 3, "Expected major.minor.patch");
    let file_version =
        (u64::from(parts[0]) << 48) | (u64::from(parts[1]) << 32) | (u64::from(parts[2]) << 16);
    println!("cargo:rustc-env=WINSHOT_VERSION={version}");
    let art = "../../src/Winshot/Resources/Images/AppIcon.ico";
    let manifest = "../../src/Winshot/app.manifest";
    println!("cargo:rerun-if-changed={art}");
    println!("cargo:rerun-if-changed={manifest}");
    winresource::WindowsResource::new()
        .set("ProductName", "Winshot")
        .set("FileDescription", "Winshot")
        .set("FileVersion",&version)
        .set("ProductVersion",&version)
        .set_version_info(winresource::VersionInfo::FILEVERSION,file_version)
        .set_version_info(winresource::VersionInfo::PRODUCTVERSION,file_version)
        .set("OriginalFilename", "Winshot.exe")
        .set("LegalCopyright", "GPLv3 · Based on macshot by sw33tLie")
        .set_icon(art)
        .set_manifest_file(manifest)
        .compile()
        .expect("The Windows SDK resource compiler is required to embed Winshot's DPI manifest and icon");
}
