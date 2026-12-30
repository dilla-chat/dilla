//! Windows (release plan 14b, D10): the update is the release's per-user Inno Setup installer
//! (`dilla-<v>-win-x64-setup.exe`, Task 13). It is downloaded into a fresh staging directory under the user's
//! temporary directory, its size and SHA-512 are checked again right before it runs, and it runs with
//! `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /relaunch=1` while the app exits. The installer replaces the files under
//! `%LOCALAPPDATA%\Programs\Dilla` and, for `/relaunch=1`, starts the new app (Task 13's `[Run]` entry).
//!
//! How a copy is installed ([`decide`], Windows Store plan Task 3):
//!
//! - **Store**: a copy with package identity (the MSIX, `packaging::packaged`). The Store updates it; it never reads the
//!   feed, and its one update row opens the Store page.
//! - **MovedToStore**: the per-user install of a release build once the Store listing is public
//!   (`store-identity.json`'s `listed`), the bridge the last installer brings. It never reads the feed or updates itself
//!   again; its row and a notice at each launch point to the Store page.
//! - **SelfUpdating**: the per-user install of a release build while the listing is not public, as before.
//! - **Manual**: any other copy (a debug build, a copy run from elsewhere) shows the release page instead.

#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use super::{Error, Installed, RELAUNCHED};
use crate::native::packaging;

/// The installer's arguments: silent, no message boxes, no reboot, and start Dilla again when done.
pub const SETUP_ARGS: [&str; 4] = [
    "/VERYSILENT",
    "/SUPPRESSMSGBOXES",
    "/NORESTART",
    "/relaunch=1",
];

/// Whether `exe` is the per-user install's binary: `<local app data>\Programs\Dilla\dilla-desktop.exe`.
pub fn per_user_install(exe: &Path, local_app_data: &Path) -> bool {
    exe.parent()
        .is_some_and(|dir| dir == local_app_data.join("Programs").join("Dilla"))
}

/// How a copy is installed: `packaged` (it has package identity), `per_user` (its binary is the per-user install's),
/// `listed` (the Store listing is public), `debug` (a debug build); a self-updating copy stages under `staging`.
pub fn decide(
    packaged: bool,
    per_user: bool,
    listed: bool,
    debug: bool,
    staging: PathBuf,
) -> Installed {
    if packaged {
        Installed::Store
    } else if !per_user || debug {
        Installed::Manual
    } else if listed {
        Installed::MovedToStore
    } else {
        Installed::SelfUpdating { staging }
    }
}

/// How this copy is installed.
pub fn installed() -> Installed {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let per_user = match (std::env::current_exe(), local) {
        (Ok(exe), Some(local)) => per_user_install(&exe, &local),
        _ => false,
    };
    decide(
        packaging::packaged(),
        per_user,
        packaging::identity().listed,
        cfg!(debug_assertions),
        std::env::temp_dir(),
    )
}

/// The checked installer runs as it is.
pub fn prepare(downloaded: &Path) -> Result<PathBuf, Error> {
    Ok(downloaded.to_owned())
}

/// Starts the installer; the app is already quitting.
pub fn apply(setup: &Path) -> Result<(), Error> {
    Command::new(setup).args(SETUP_ARGS).spawn()?;
    Ok(())
}

/// Starts this copy again (an update that could not be applied: the app comes back as it was).
pub fn relaunch_current() -> std::io::Result<Child> {
    let exe = std::env::current_exe()?;
    Command::new(exe).arg(RELAUNCHED).spawn()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_per_user_install_updates_itself() {
        let local = Path::new("/home/u/AppData/Local");
        assert!(per_user_install(
            &local
                .join("Programs")
                .join("Dilla")
                .join("dilla-desktop.exe"),
            local
        ));
        assert!(!per_user_install(
            &local
                .join("Programs")
                .join("Other")
                .join("dilla-desktop.exe"),
            local
        ));
        assert!(!per_user_install(
            Path::new("/tmp/dilla-desktop.exe"),
            local
        ));
    }

    /// The Windows Store plan's table: a packaged copy is the Store's; an installer copy (a release build in the per-user
    /// folder) self-updates until the listing is public, then is moved to the Store; anything else is manual.
    #[test]
    fn decide_table() {
        let staging = || PathBuf::from("/tmp/staging");
        for per_user in [false, true] {
            for listed in [false, true] {
                for debug in [false, true] {
                    assert_eq!(
                        decide(true, per_user, listed, debug, staging()),
                        Installed::Store,
                        "packaged, per_user {per_user}, listed {listed}, debug {debug}"
                    );
                }
            }
        }
        assert_eq!(
            decide(false, true, true, false, staging()),
            Installed::MovedToStore
        );
        assert_eq!(
            decide(false, true, false, false, staging()),
            Installed::SelfUpdating { staging: staging() }
        );
        assert_eq!(
            decide(false, true, true, true, staging()),
            Installed::Manual
        );
        assert_eq!(
            decide(false, false, true, false, staging()),
            Installed::Manual
        );
        assert_eq!(
            decide(false, false, false, false, staging()),
            Installed::Manual
        );
        assert_eq!(
            decide(false, true, false, true, staging()),
            Installed::Manual
        );
    }

    #[test]
    fn the_installer_runs_silently_and_relaunches() {
        assert_eq!(SETUP_ARGS[0], "/VERYSILENT");
        assert!(SETUP_ARGS.contains(&"/SUPPRESSMSGBOXES"));
        assert!(SETUP_ARGS.contains(&"/relaunch=1"));
    }
}
