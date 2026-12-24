use crate::{host::Host, preferences::Prefs};
use anyhow::{Result, ensure};
use chrono::{DateTime, Days, Utc};
use std::{mem::size_of, path::Path};
use windows::{
    Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_ITEMS},
        System::EventLog::*,
    },
    core::{HSTRING, w},
};

const BLOCKLIST: &str = "hardwareVideoEncoderBlocklist";
const LAST_SCAN: &str = "hardwareVideoEncoderCrashScan";

fn blocklist(prefs: &Prefs) -> Vec<String> {
    prefs.get(BLOCKLIST).unwrap_or_default()
}

pub fn apply(prefs: &Prefs) {
    winshot_recording::set_hardware_encoder_blocklist(blocklist(prefs));
}

pub fn start(app: &mut Host) {
    apply(&app.prefs);
    let now = Utc::now();
    let since = cutoff(app.prefs.text(LAST_SCAN, ""), now);
    app.job(
        move || Ok(scan(since)),
        move |app, result| {
            match result {
                Ok(added) => {
                    if !added.is_empty() {
                        let mut list = blocklist(&app.prefs);
                        for entry in added {
                            if !list.iter().any(|old| old.eq_ignore_ascii_case(&entry)) {
                                list.push(entry);
                            }
                        }
                        app.prefs.set(BLOCKLIST, list);
                        apply(&app.prefs);
                    }
                    app.prefs.set(LAST_SCAN, now.to_rfc3339());
                }
                Err(error) => crate::diagnostics::report(
                    log::Level::Debug,
                    "Encoder crash scan skipped",
                    &error,
                ),
            }
            Ok(())
        },
    );
}

fn cutoff(saved: &str, now: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(saved)
        .map(|time| time.to_utc())
        .unwrap_or(now - Days::new(30))
}

fn crashed_encoder(
    app: &str,
    path: &str,
    module: &str,
    version: &str,
    exe: &Path,
) -> Option<String> {
    let name = exe.file_name()?.to_str()?;
    if !app.eq_ignore_ascii_case(name) || !path.eq_ignore_ascii_case(exe.to_str()?) {
        return None;
    }
    let module = module.to_ascii_lowercase();
    let prefixes = [
        "amdh264enc",
        "amdhevcenc",
        "amdh265enc",
        "amdav1enc",
        "nvencmft",
        "mfx_mft_h264ve",
        "mfx_mft_h265ve",
        "mfx_mft_hevcve",
        "mfx_mft_av1ve",
        "mfx_mft_enc",
        "qcvidenc",
    ];
    if !module.ends_with(".dll") || !prefixes.iter().any(|prefix| module.starts_with(prefix)) {
        return None;
    }
    let parts = version
        .split('.')
        .map(str::parse::<u16>)
        .collect::<std::result::Result<Vec<_>, _>>()
        .ok()?;
    let [a, b, c, d] = parts.as_slice() else {
        return None;
    };
    Some(format!("*:{a}.{b}.{c}.{d}"))
}

struct Handle(EVT_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { EvtClose(self.0) };
    }
}

fn scan(since: DateTime<Utc>) -> Result<Vec<String>> {
    let exe = std::env::current_exe()?;
    let since = since.format("%Y-%m-%dT%H:%M:%S%.3fZ");
    let query = HSTRING::from(format!(
        "*[System[Provider[@Name='Application Error'] and (EventID=1000) and TimeCreated[@SystemTime>='{since}']]]"
    ));
    let query =
        Handle(unsafe { EvtQuery(None, w!("Application"), &query, EvtQueryChannelPath.0)? });
    let paths = [
        w!("Event/EventData/Data[@Name='AppName']"),
        w!("Event/EventData/Data[@Name='AppPath']"),
        w!("Event/EventData/Data[@Name='ModuleName']"),
        w!("Event/EventData/Data[@Name='ModuleVersion']"),
    ];
    let context =
        Handle(unsafe { EvtCreateRenderContext(Some(&paths), EvtRenderContextValues.0)? });
    let mut added = Vec::new();
    loop {
        let mut events = [0];
        let mut count = 0;
        match unsafe { EvtNext(query.0, &mut events, 1000, 0, &mut count) } {
            Err(error) if error.code() == ERROR_NO_MORE_ITEMS.to_hresult() => return Ok(added),
            result => result?,
        }
        if count == 0 {
            return Ok(added);
        }
        let event = Handle(EVT_HANDLE(events[0]));
        let [app, path, module, version] = fields(&context, &event)?;
        if let Some(entry) = crashed_encoder(&app, &path, &module, &version, &exe)
            && !added.contains(&entry)
        {
            log::warn!(target: "winshot_diagnostics", "Winshot crashed inside a vendor video encoder; hardware video encoding is disabled for {entry}");
            added.push(entry);
        }
    }
}

fn fields(context: &Handle, event: &Handle) -> Result<[String; 4]> {
    let mut bytes = 0;
    let mut count = 0;
    let flag = EvtRenderEventValues.0;
    match unsafe {
        EvtRender(
            Some(context.0),
            event.0,
            flag,
            0,
            None,
            &mut bytes,
            &mut count,
        )
    } {
        Err(error) if error.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() => {}
        result => result?,
    }
    let mut buffer =
        vec![EVT_VARIANT::default(); (bytes as usize).div_ceil(size_of::<EVT_VARIANT>())];
    unsafe {
        EvtRender(
            Some(context.0),
            event.0,
            flag,
            bytes,
            Some(buffer.as_mut_ptr().cast()),
            &mut bytes,
            &mut count,
        )?
    };
    ensure!(
        count == 4 && buffer.len() >= 4,
        "Unexpected application error event layout"
    );
    Ok(std::array::from_fn(|index| {
        let value = &buffer[index];
        if value.Type == EvtVarTypeString.0 as u32 {
            // The string is owned by the render buffer and valid while it lives.
            let text = unsafe { value.Anonymous.StringVal };
            if !text.is_null() {
                return unsafe { text.to_string() }.unwrap_or_default();
            }
        }
        String::new()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_encoder_faults_from_this_executable_are_learned() {
        let exe = Path::new(r"C:\Rust\Winshot.exe");
        let scan = |app, path, module, version| crashed_encoder(app, path, module, version, exe);
        for module in [
            "amdh264enc64.dll",
            "nvEncMFT64.dll",
            "mfx_mft_hevcve_64.dll",
            "qcvidenc.dll",
        ] {
            assert_eq!(
                scan("winshot.exe", r"c:\rust\winshot.exe", module, "32.0.123.4").as_deref(),
                Some("*:32.0.123.4")
            );
        }
        assert_eq!(
            scan(
                "Winshot.exe",
                r"C:\WPF\Winshot.exe",
                "amdh264enc64.dll",
                "32.0.123.4"
            ),
            None
        );
        assert_eq!(
            scan(
                "Other.exe",
                r"C:\Rust\Winshot.exe",
                "amdh264enc64.dll",
                "32.0.123.4"
            ),
            None
        );
        assert_eq!(
            scan(
                "Winshot.exe",
                r"C:\Rust\Winshot.exe",
                "mf.dll",
                "32.0.123.4"
            ),
            None
        );
        assert_eq!(
            scan("Winshot.exe", r"C:\Rust\Winshot.exe", "qcvidenc.dll", ""),
            None
        );
    }

    #[test]
    fn scan_uses_the_saved_cursor_or_thirty_days() {
        let now = DateTime::parse_from_rfc3339("2026-10-31T18:20:21Z")
            .unwrap()
            .to_utc();
        assert_eq!(cutoff("bad", now), now - Days::new(30));
        assert_eq!(
            cutoff("2026-10-31T18:20:20.0000000Z", now),
            now - chrono::TimeDelta::seconds(1)
        );
    }
}
