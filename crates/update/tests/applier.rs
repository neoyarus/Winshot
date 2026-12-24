//! The real WinshotRust-Apply.exe, which trusts only the embedded release key.

use std::path::Path;
use std::process::Command;

#[test]
fn the_applier_refuses_an_unsigned_stage_and_records_why() {
    let temp = tempfile::tempdir().unwrap();
    let (stage, install) = (
        temp.path().join("work/update-1"),
        temp.path().join("install"),
    );
    std::fs::create_dir_all(&stage).unwrap();
    std::fs::create_dir(&install).unwrap();
    std::fs::write(install.join("Winshot.exe"), "old").unwrap();
    std::fs::write(
        stage.join("winshot-rust-update.json"),
        r#"{"manifest": "{}", "signature": "AAAA"}"#,
    )
    .unwrap();

    let apply = |arguments: &[(&str, &Path)]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_WinshotRust-Apply"));
        for (name, value) in arguments {
            command.arg(name).arg(value);
        }
        command.status().unwrap().code()
    };
    assert_eq!(
        apply(&[("--stage", &stage), ("--install", &install)]),
        Some(1)
    );
    let result = std::fs::read_to_string(temp.path().join("work/last-update.json")).unwrap();
    assert!(result.contains("improperly signed"), "{result}");
    assert_eq!(std::fs::read_dir(&install).unwrap().count(), 1);
    assert_eq!(apply(&[("--stage", &stage)]), Some(2));
}
