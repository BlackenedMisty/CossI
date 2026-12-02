// SPDX-License-Identifier: MPL-2.0

//! Desktop notifications through `org.freedesktop.Notifications`.

use notify_rust::{Notification, Urgency};

pub const APP_ICON: &str = "dev.nicky.CossI";

/// Fire a desktop notification. Never blocks the UI for long; the D-Bus call is
/// quick, but we still guard against a missing notification daemon.
pub fn send(summary: &str, body: &str, critical: bool) -> bool {
    let mut notification = Notification::new();
    notification
        .appname("CossI")
        .summary(summary)
        .body(body)
        .icon(APP_ICON)
        .timeout(notify_rust::Timeout::Milliseconds(6000));

    if critical {
        notification.urgency(Urgency::Critical);
    }

    notification.show().is_ok()
}

/// Whether a desktop notification should be shown for the given policy.
pub fn allowed(policy: crate::config::NotifyPolicy, window_focused: bool) -> bool {
    use crate::config::NotifyPolicy;
    match policy {
        NotifyPolicy::Always => true,
        NotifyPolicy::Unfocused => !window_focused,
        NotifyPolicy::Never => false,
    }
}
