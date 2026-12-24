fn main() {
    println!("cargo:rerun-if-env-changed=WINSHOT_VERSION");
    let version =
        std::env::var("WINSHOT_VERSION").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").into());
    println!("cargo:rustc-env=WINSHOT_VERSION={version}");
    let numbers: Vec<u16> = version
        .split(['-', '+'])
        .next()
        .unwrap()
        .split('.')
        .map(|part| part.parse().expect("Invalid Windows version"))
        .collect();
    assert_eq!(numbers.len(), 3);
    let numeric = numbers.iter().fold(0u64, |v, n| (v << 16) | u64::from(*n)) << 16;
    let icon = "../../src/Winshot/Resources/Images/AppIcon.ico";
    let manifest = "../../src/Winshot/app.manifest";
    println!("cargo:rerun-if-changed={icon}");
    println!("cargo:rerun-if-changed={manifest}");
    let manifest = std::fs::read_to_string(manifest)
        .unwrap()
        .replace("Winshot.app", "WinshotRust.Elevated");
    // asInvoker is intentional. Only the consented setup verb and the
    // per-user scheduled task start this executable at high integrity.
    winresource::WindowsResource::new()
        .set("ProductName", "Winshot")
        .set("FileDescription", "Winshot administrator helper")
        .set("OriginalFilename", "WinshotRust-Elevated.exe")
        .set("FileVersion", &version)
        .set("ProductVersion", &version)
        .set_version_info(winresource::VersionInfo::FILEVERSION, numeric)
        .set_version_info(winresource::VersionInfo::PRODUCTVERSION, numeric)
        .set_icon(icon)
        .set_manifest(&manifest)
        .compile()
        .expect("Windows resource compiler");
}
