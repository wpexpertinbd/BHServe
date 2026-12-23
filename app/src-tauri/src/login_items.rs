//! macOS: System Settings › Login Items can block BHServe from starting at login, silently (a macOS
//! upgrade has done it). Our own login file is still there then, so only macOS itself can tell.
use objc2::{class, msg_send};
use objc2_foundation::{NSString, NSURL};

#[link(name = "ServiceManagement", kind = "framework")]
extern "C" {}

/// SMAppServiceStatusRequiresApproval
const REQUIRES_APPROVAL: isize = 2;

/// Start at login is on in BHServe, but switched off in macOS.
pub fn blocked() -> bool {
    let Some(home) = std::env::var_os("HOME") else { return false };
    let plist = std::path::Path::new(&home).join("Library/LaunchAgents/com.biswashost.bhserve.login.plist");
    plist.is_file() && status(&plist.to_string_lossy()) == REQUIRES_APPROVAL
}

fn status(plist: &str) -> isize {
    let url = NSURL::fileURLWithPath(&NSString::from_str(plist));
    // SAFETY: +[SMAppService statusForLegacyURL:] (macOS 13; we need 14) takes an NSURL, returns an NSInteger.
    unsafe { msg_send![class!(SMAppService), statusForLegacyURL: &*url] }
}

pub fn open_settings() {
    // SAFETY: a class method without arguments or result (macOS 13).
    unsafe { msg_send![class!(SMAppService), openSystemSettingsLoginItems] }
}

#[cfg(test)]
mod tests {
    #[test]
    fn macos_answers_for_a_file_it_does_not_know() {
        // 0 = not registered, 3 = not found: a real answer, and not "blocked".
        assert!(matches!(super::status("/nonexistent/com.biswashost.none.plist"), 0 | 3));
    }
}
