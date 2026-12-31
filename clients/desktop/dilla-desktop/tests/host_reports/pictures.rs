//! What the page looks like, held to GPUI-only goldens (`native/host-reports-*`): the web client never had it.

use std::path::Path;

use dilla_desktop::strings::t;
use dilla_parity::Driver;

use crate::live_support::press;

fn golden(fixture: &str, name: &str, prepare: impl FnOnce(&mut Driver)) {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../parity/fixtures/user-settings");
    let path = fixtures.join(format!("{fixture}.json"));
    let golden = format!("host-reports-{name}");
    dilla_parity::screen::assert_native_screen(&path, &golden, prepare)
        .unwrap_or_else(|e| panic!("{golden} differs from its golden shot: {e}"));
}

macro_rules! pictures {
    ($($(#[$doc:meta])* $test:ident => $fixture:literal, $name:literal, $prepare:expr;)*) => {$(
        $(#[$doc])*
        #[test]
        #[cfg_attr(
            not(any(target_os = "linux", target_os = "macos")),
            ignore = "references are Linux and macOS only"
        )]
        fn $test() {
            golden($fixture, $name, $prepare);
        }
    )*};
}

pictures! {
    /// q05: the list, and nothing opened.
    native_host_reports_list => "host-reports", "list", |_| {};
    /// q09: two files and a link preview.
    native_host_reports_open => "host-reports", "open", |app| press(app, "Lin");
    /// q08, from a conversation this device is not in: the words wait.
    native_host_reports_not_confirmed => "host-reports", "not-confirmed", |app| press(app, "Björn");
    /// q11 with the words asked for: the line that says why stays above them.
    native_host_reports_shown => "host-reports", "shown", |app| {
        press(app, "Björn");
        press(app, t("hostReports.message.showReported"));
    };
    /// The message was edited since: the button shows the words of the report.
    native_host_reports_edited => "host-reports-edited", "edited", |app| press(app, "Mira");
    native_host_reports_list_900 => "host-reports-900", "list-900", |_| {};
    /// The report takes the list's place.
    native_host_reports_open_900 => "host-reports-900", "open-900", |app| press(app, "Lin");
}
