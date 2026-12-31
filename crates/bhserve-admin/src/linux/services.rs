//! Databases, caches and Mailpit: services of the system.

use crate::system::{ok, quiet, read, write};
use super::{no, ols, Done};
use bhserve_admin::tasks::unit;

pub fn control(action: &str, key: &str) -> Done {
    if key == "openlitespeed" {
        return ols::control(action);
    }
    let Some(unit) = unit(key) else { return no(format!("{key} is no service")) };
    if quiet("systemctl", &[action, unit]) {
        ok(format!("{key} {action}"));
        Ok(())
    } else {
        no(format!("{key} {action} failed — see: journalctl -u {unit}"))
    }
}

/// What BHServe starts itself, or only when it is wanted, must not come up with the computer and take the port.
pub fn never_alone(unit: &str) {
    quiet("systemctl", &["disable", "--now", unit]);
}

pub const MAILPIT: &str = "/etc/systemd/system/mailpit.service";
/// Mailpit brings no unit. Only this computer reaches it; nginx passes its page on.
pub fn mailpit_unit() -> Done {
    let text = "[Unit]\nDescription=Mailpit (BHServe mail catcher)\nAfter=network.target\n\n[Service]\nType=simple\nExecStart=/usr/local/bin/mailpit --smtp 127.0.0.1:1025 --listen 127.0.0.1:8025\nRestart=on-failure\nDynamicUser=yes\n\n[Install]\nWantedBy=multi-user.target\n";
    if read(MAILPIT).as_deref() != Some(text) {
        write(MAILPIT, text.as_bytes(), 0o644)?;
        quiet("systemctl", &["daemon-reload"]);
    }
    Ok(())
}
pub fn no_mailpit_unit() -> Done {
    never_alone("mailpit");
    crate::system::remove(MAILPIT)?;
    quiet("systemctl", &["daemon-reload"]);
    Ok(())
}
