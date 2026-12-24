//! Finds the proxy Windows would use, including automatic configuration, which HTTP crates skip.

use std::ptr::null;

use url::Url;
use windows_sys::Win32::Foundation::GlobalFree;
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_NAMED_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_AUTO_DETECT_TYPE_DHCP,
    WINHTTP_AUTO_DETECT_TYPE_DNS_A, WINHTTP_AUTOPROXY_AUTO_DETECT, WINHTTP_AUTOPROXY_CONFIG_URL,
    WINHTTP_AUTOPROXY_OPTIONS, WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WINHTTP_PROXY_INFO,
    WinHttpCloseHandle, WinHttpGetIEProxyConfigForCurrentUser, WinHttpGetProxyForUrl, WinHttpOpen,
};

/// The proxy for one request, or `None` to connect directly.
pub(crate) fn for_url(url: &str) -> Option<ureq::Proxy> {
    let url = Url::parse(url).ok()?;
    let host = url.host_str()?;
    if is_loopback(&url) {
        return None;
    }
    if let Some(proxy) = ureq::Proxy::try_from_env() {
        return Some(proxy);
    }
    let settings = user_settings();
    let (servers, bypass) = settings.automatic(&url).unwrap_or(settings.manual)?;
    if bypasses(&bypass, host) {
        return None;
    }
    ureq::Proxy::new(&server(&servers, url.scheme())?).ok()
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(name)) => name == "localhost",
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// A server list and the hosts that skip it, both in Windows' format.
type Servers = Option<(String, String)>;

struct Settings {
    detect: bool,
    script: Option<Vec<u16>>,
    manual: Servers,
}

fn user_settings() -> Settings {
    let mut config = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
    unsafe {
        if WinHttpGetIEProxyConfigForCurrentUser(&mut config) == 0 {
            return Settings {
                detect: false,
                script: None,
                manual: None,
            };
        }
        let script = take(config.lpszAutoConfigUrl);
        let (servers, bypass) = (take(config.lpszProxy), take(config.lpszProxyBypass));
        Settings {
            detect: config.fAutoDetect != 0,
            script: script.map(|script| script.encode_utf16().chain([0]).collect()),
            manual: servers.map(|servers| (servers, bypass.unwrap_or_default())),
        }
    }
}

impl Settings {
    /// `None` when there is no automatic configuration, `Some(None)` when it says to connect directly.
    fn automatic(&self, url: &Url) -> Option<Servers> {
        if !self.detect && self.script.is_none() {
            return None;
        }
        let mut options = WINHTTP_AUTOPROXY_OPTIONS {
            fAutoLogonIfChallenged: 1,
            ..Default::default()
        };
        if self.detect {
            options.dwFlags |= WINHTTP_AUTOPROXY_AUTO_DETECT;
            options.dwAutoDetectFlags =
                WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A;
        }
        if let Some(script) = &self.script {
            options.dwFlags |= WINHTTP_AUTOPROXY_CONFIG_URL;
            options.lpszAutoConfigUrl = script.as_ptr();
        }
        // The script only needs the server. Paths and queries can hold object names and keys.
        let origin: Vec<u16> = format!("{}/", url.origin().ascii_serialization())
            .encode_utf16()
            .chain([0])
            .collect();
        unsafe {
            let session = WinHttpOpen(null(), WINHTTP_ACCESS_TYPE_NO_PROXY, null(), null(), 0);
            if session.is_null() {
                return None;
            }
            let mut info = WINHTTP_PROXY_INFO::default();
            let found =
                WinHttpGetProxyForUrl(session, origin.as_ptr(), &mut options, &mut info) != 0;
            WinHttpCloseHandle(session);
            if !found {
                return None;
            }
            let (servers, bypass) = (take(info.lpszProxy), take(info.lpszProxyBypass));
            Some(if info.dwAccessType == WINHTTP_ACCESS_TYPE_NAMED_PROXY {
                servers.map(|servers| (servers, bypass.unwrap_or_default()))
            } else {
                None
            })
        }
    }
}

/// Copies and frees a string WinHTTP allocated.
///
/// # Safety
/// `text` must be null or an owned, null-terminated string from WinHTTP.
unsafe fn take(text: *mut u16) -> Option<String> {
    if text.is_null() {
        return None;
    }
    unsafe {
        let length = (0..).take_while(|&index| *text.add(index) != 0).count();
        let copy = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        GlobalFree(text.cast());
        Some(copy).filter(|copy| !copy.trim().is_empty())
    }
}

fn entries(list: &str) -> impl Iterator<Item = &str> {
    list.split(|character: char| character == ';' || character.is_whitespace())
        .filter(|entry| !entry.is_empty())
}

/// Picks from `host:port` or `http=host:port;https=host:port`.
fn server(list: &str, scheme: &str) -> Option<String> {
    let chosen = entries(list)
        .find_map(|entry| {
            let (kind, server) = entry.split_once('=')?;
            kind.eq_ignore_ascii_case(scheme).then_some(server)
        })
        .or_else(|| entries(list).find(|entry| !entry.contains('=')))?;
    Some(if chosen.contains("://") {
        chosen.into()
    } else {
        format!("http://{chosen}")
    })
}

fn bypasses(list: &str, host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    entries(list).any(|entry| {
        if entry.eq_ignore_ascii_case("<local>") {
            return !host.contains(['.', ':']);
        }
        let entry = entry.to_ascii_lowercase();
        matches(
            entry.split_once("://").map_or(&*entry, |(_, rest)| rest),
            &host,
        )
    })
}

fn matches(pattern: &str, text: &str) -> bool {
    let Some((start, rest)) = pattern.split_once('*') else {
        return pattern == text;
    };
    let Some(text) = text.strip_prefix(start) else {
        return false;
    };
    (0..=text.len())
        .filter(|&index| text.is_char_boundary(index))
        .any(|index| matches(rest, &text[index..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_server_list_formats() {
        let https = |list| server(list, "https");
        assert_eq!(https("proxy:8080").as_deref(), Some("http://proxy:8080"));
        assert_eq!(
            https("http=a:80;https=b:443").as_deref(),
            Some("http://b:443")
        );
        assert_eq!(https("https=http://b:443").as_deref(), Some("http://b:443"));
        assert_eq!(https("first:1 second:2").as_deref(), Some("http://first:1"));
        assert_eq!(https("socks=a:1080"), None);
        assert_eq!(https(""), None);
    }

    #[test]
    fn bypass_lists_support_wildcards_and_local_names() {
        let list = "<local>;*.corp.example;10.*;https://exact.example";
        for host in ["nas", "a.CORP.example", "10.1.2.3", "exact.example"] {
            assert!(bypasses(list, host), "{host}");
        }
        for host in ["corp.example", "110.1.2.3", "www.exact.example", "[::1]"] {
            assert!(!bypasses(list, host), "{host}");
        }
        assert!(!bypasses("", "nas"));
    }

    #[test]
    fn loopback_never_uses_a_proxy() {
        for url in [
            "http://127.0.0.1:9/a",
            "http://localhost/",
            "http://[::1]:9/",
        ] {
            assert!(for_url(url).is_none());
        }
    }
}
