// On Windows a release build is a GUI program: no console window opens beside Dilla (one did, titled "Dilla", with the
// log lines in it, and closing it closed the app). A debug build keeps its console for development. The command-line
// paths that print and exit borrow the parent's console instead (`cli_console`); the Windows packaging checks the
// binary's PE subsystem (scripts/desktop-gpui-package-win.ps1).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::io::Write;

use dilla_client::instances::Instances;
use dilla_client::seams::InstanceId;
use dilla_desktop::{Launch, native, windows};

/// What the command line asks for. `--instance=<n>` opens only instance `n` (a dev flag: a second copy of the app on
/// another instance beside the first); `--allow-loopback` admits `http://localhost` instances (a debug build only);
/// `--version` / `-V` prints [`version_line`] and exits before any window or display is touched (the release
/// packages' smoke tests run it in containers with no display); `--self-check` prints the Store package's check
/// ([`native::packaging::SelfCheck::line`], booleans only) and exits the same way.
#[derive(Debug, PartialEq, Eq)]
struct Args {
    instance: Option<InstanceId>,
    allow_loopback: bool,
    version: bool,
    self_check: bool,
}

/// `Dilla <version> (<commit>)`: the crate version (equal to the release tag's) and the first 12 characters of the
/// commit the release workflow stamps through `DILLA_BUILD_SHA`, or `dev` for any other build.
fn version_line(build_sha: Option<&str>) -> String {
    let sha = build_sha
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or("dev", |s| s.get(..12).unwrap_or(s));
    format!("Dilla {} ({sha})", env!("CARGO_PKG_VERSION"))
}

/// The `--instance` error. It does not echo the value: stderr reaches the journal on Linux.
const INSTANCE_USAGE: &str = "--instance takes a number from 0 to 31";

/// An argument that is not a known flag is ignored (the platform adds its own); a malformed `--instance` is an error.
fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut parsed = Args {
        instance: None,
        allow_loopback: false,
        version: false,
        self_check: false,
    };
    for arg in args {
        if let Some(n) = arg.strip_prefix("--instance=") {
            let id: u8 = n.parse().map_err(|_| INSTANCE_USAGE.to_owned())?;
            if usize::from(id) >= dilla_client::instances::MAX_INSTANCES {
                return Err(INSTANCE_USAGE.to_owned());
            }
            parsed.instance = Some(InstanceId(id));
        } else if arg == "--allow-loopback" {
            parsed.allow_loopback = cfg!(debug_assertions);
        } else if arg == "--self-check" {
            parsed.self_check = true;
        } else if arg == "--version" || arg == "-V" {
            parsed.version = true;
        }
    }
    Ok(parsed)
}

/// Which standard stream a command-line path is about to write.
#[derive(Clone, Copy)]
enum Stream {
    Out,
    Err,
}

/// Before a command-line path prints and exits (`--version`, an argument error): when `stream` has no handle, attach
/// to the console of the process that started this one, so `dilla-desktop --version` typed in cmd or PowerShell shows
/// its line. A redirected stream (CI's `$(…)`, PowerShell's capture) is a valid handle and is written as it is; a
/// normal launch never comes here, so the app never takes a console. Elsewhere, and in a debug build (a console
/// program), it does nothing.
#[cfg(all(windows, not(debug_assertions)))]
#[allow(unsafe_code)] // Two console calls on plain values; their SAFETY note is at the call.
fn cli_console(stream: Stream) {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    };
    let which = match stream {
        Stream::Out => STD_OUTPUT_HANDLE,
        Stream::Err => STD_ERROR_HANDLE,
    };
    // SAFETY: GetStdHandle and AttachConsole take plain values and touch no memory of ours. AttachConsole fails
    // harmlessly when there is no parent console (a launch from Explorer); std's writes then go nowhere.
    unsafe {
        let handle = GetStdHandle(which);
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

#[cfg(not(all(windows, not(debug_assertions))))]
fn cli_console(_stream: Stream) {}

fn main() {
    #[cfg(feature = "automation")]
    {
        // The test driver's check that the binary it is about to launch is an automation build (final fix wave C5).
        if std::env::args().any(|arg| arg == "--automation-marker") {
            println!("{}", dilla_desktop::automation::AUTOMATION_MARKER);
            return;
        }
        if std::env::args().any(|arg| arg == "--automation") {
            dilla_desktop::automation::run(std::env::args().collect());
            return;
        }
    }
    // A build without the interface asked to be driven (a test launched a plain build, e.g. one another cargo build put
    // at the automation build's path): refuse loudly, before the single-instance lock could hand the launch to a
    // running Dilla and end here without a word (final fix wave C5).
    // The flag is matched without the contiguous test marker in the binary (scripts/check-desktop-release-binary.sh
    // refuses a release that holds `--automation`): a fixed `--` prefix next to `automation` is folded by LLVM into
    // that one constant at -O3; trimming a variable run of `-` is not (checked on Linux, macOS arm64, Windows objects).
    #[cfg(not(feature = "automation"))]
    if std::env::args()
        .any(|arg| arg.starts_with('-') && arg.trim_start_matches('-').starts_with("automation"))
    {
        cli_console(Stream::Err);
        let _ = writeln!(
            std::io::stderr().lock(),
            "dilla-desktop: this build has no test interface (build it with --features automation)"
        );
        std::process::exit(2);
    }
    let argv: Vec<String> = std::env::args().collect();
    let args = match parse_args(argv.iter().skip(1).cloned()) {
        Ok(args) => args,
        Err(e) => {
            cli_console(Stream::Err);
            let _ = writeln!(std::io::stderr().lock(), "dilla-desktop: {e}");
            std::process::exit(2);
        }
    };
    if args.version {
        cli_console(Stream::Out);
        // Not `println!`, which panics when the reader has closed the pipe (PowerShell's `&` does not wait for a GUI
        // program); the line is best effort, the exit code stays 0.
        let _ = writeln!(
            std::io::stdout().lock(),
            "{}",
            version_line(option_env!("DILLA_BUILD_SHA"))
        );
        return;
    }
    if args.self_check {
        // The Store package's check (Windows Store plan Task 2), run through the `dilla.exe` alias by CI: booleans only
        // (`SelfCheck::line`), before the logger, so it never logs and leaves no log file.
        cli_console(Stream::Out);
        let line = native::packaging::SelfCheck::current().line();
        let _ = writeln!(std::io::stdout().lock(), "{line}");
        return;
    }
    // The logger before anything else that can log (stderr and the OS log file, src/logging.rs). After `--version`
    // only, so the packages' smoke tests leave no log file behind.
    dilla_desktop::logging::install();
    // One process for all instances: a second launch hands its arguments to the running app and ends here.
    let startup = match native::claim(&argv) {
        native::Claimed::Primary(startup) => startup,
        native::Claimed::HandedOver => return,
    };
    let hidden = startup.hidden;
    // The icons are served from the binary (dilla-desktop-ui theme::Assets).
    let app = gpui_platform::application().with_assets(dilla_desktop_ui::theme::Assets);
    native::prepare(&app);
    app.run(move |cx| {
        // Videos handed to the system player are wiped when the app quits (Task 12); what is typed is kept and
        // live calls are left, with one bounded wait (Task 28 item 3).
        cx.on_app_quit(|cx| {
            windows::on_quit(cx);
            dilla_desktop::screens::attachments::ui::on_quit(cx);
            async {}
        })
        .detach();
        #[cfg(target_os = "linux")]
        native::signals::install(cx);
        // Each instance window opens in Task 8's start shape (`open_main_window_with` on a shipping launch) and
        // takes the authentication and workspace shapes from there; one window and one client per instance (27).
        let launch = Launch::os();
        // The OS shell (tray, badge, notifications, links, quit guards) is in place before the first window.
        native::install(
            startup,
            native::Host {
                launch: launch.clone(),
                allow_loopback: args.allow_loopback,
            },
            cx,
        );
        // An autostart (`--hidden`) opens no window, but only with a tray to come back from. Its instances connect
        // all the same (without a keychain prompt), so rings and messages notify from the tray.
        if hidden && native::NativeShell::stays_in_background(cx) {
            windows::start_headless_clients(cx);
            return;
        }
        let listed = launch
            .root
            .as_deref()
            .and_then(|root| Instances::load(root).ok())
            .map(|list| list.list().to_vec())
            .unwrap_or_default();
        // `--instance=<n>` opens that instance's window alone; otherwise one window per listed instance, and the
        // manager when there is none (the shell's start-up: `for (instance of instances) openInstance`, then
        // `if (windows.size === 0) showManager()`).
        let wanted: Vec<_> = match args.instance {
            Some(id) => listed.into_iter().filter(|c| c.id == id).collect(),
            None => listed,
        };
        let mut opened = false;
        for cfg in wanted {
            match windows::open_instance(cx, &launch, cfg, None, args.allow_loopback) {
                Ok(()) => opened = true,
                Err(_) => log::warn!("dilla-desktop: an instance did not open"),
            }
        }
        if !opened {
            match windows::open_manager(cx, &launch, args.allow_loopback) {
                Err(windows::OpenError::StartsAgain) => return,
                manager => manager.expect("the manager window opens"),
            };
        }
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args, String> {
        parse_args(args.iter().map(|s| (*s).to_owned()))
    }

    #[test]
    fn instance_flag_takes_zero_to_thirty_one() {
        assert_eq!(parse(&[]).unwrap().instance, None);
        assert_eq!(
            parse(&["--instance=0"]).unwrap().instance,
            Some(InstanceId(0))
        );
        assert_eq!(
            parse(&["--instance=31"]).unwrap().instance,
            Some(InstanceId(31))
        );
        for bad in [
            "--instance=32",
            "--instance=",
            "--instance=-1",
            "--instance=x",
        ] {
            assert!(parse(&[bad]).is_err(), "{bad}");
        }
    }

    #[test]
    fn unknown_arguments_are_ignored() {
        let args = parse(&["--other", "-psn_0_1"]).unwrap();
        assert_eq!(args.instance, None);
        assert!(!args.version);
    }

    #[test]
    fn version_flag_is_recognised_in_both_spellings() {
        assert!(parse(&["--version"]).unwrap().version);
        assert!(parse(&["-V"]).unwrap().version);
        assert!(parse(&["--other", "--version"]).unwrap().version);
        assert!(!parse(&["--versions", "-v"]).unwrap().version);
    }

    #[test]
    fn self_check_flag_is_recognised() {
        assert!(parse(&["--self-check"]).unwrap().self_check);
        assert!(!parse(&["--version"]).unwrap().self_check);
        assert!(!parse(&["--self-check=1"]).unwrap().self_check);
    }

    #[test]
    fn version_line_names_the_crate_version_and_a_short_commit() {
        let v = env!("CARGO_PKG_VERSION");
        assert_eq!(version_line(None), format!("Dilla {v} (dev)"));
        assert_eq!(version_line(Some("")), format!("Dilla {v} (dev)"));
        assert_eq!(
            version_line(Some("0123456789abcdef0123456789abcdef01234567")),
            format!("Dilla {v} (0123456789ab)")
        );
        assert_eq!(version_line(Some("abc123")), format!("Dilla {v} (abc123)"));
    }
}
