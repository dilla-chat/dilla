//! The Microsoft Store package (Windows Store plan, Task 2; spec "Packaged runtime").
//!
//! - **Identity**: [`identity`], read from `clients/desktop/packaging/windows/store-identity.json`, the one place the
//!   Store reservation's values live.
//! - **Packaged**: [`packaged`], whether this process has package identity (`GetCurrentPackageFullName`). Off Windows
//!   it is always false, so Linux and macOS take none of the branches below.
//! - **Choices that follow**: the data root ([`data_root`], inside the package's `LocalState`, never the unpackaged
//!   Roaming root), the logs (`logging::log_dir`), the window and notification identity ([`crate::window_app_id`]), the
//!   consent-store key (`permissions::consent_keys`) and the autostart backend (`autostart`, the StartupTask).
//! - **`--self-check`**: [`SelfCheck`], booleans only. Nothing here logs or prints an id, a name, a path or the AUMID.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use dilla_client::instances::{DATA_DIR_ENV, real_root, root_from};
use dilla_client::store::StoreError;
use serde::Deserialize;

/// The Store reservation (Task 1's file). A bad file is a build defect: [`identity`] panics on it, and the tests read it.
const IDENTITY_JSON: &str = include_str!("../../../packaging/windows/store-identity.json");

/// The Store reservation: the package identity's name, publisher and family, the manifest's application id, the Store
/// product id, and whether the listing is public (`listed`, flipped by Jonas after the first certification).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoreIdentity {
    pub name: String,
    pub publisher: String,
    pub publisher_display_name: String,
    pub family_name: String,
    pub app_id: String,
    pub product_id: String,
    pub listed: bool,
}

impl StoreIdentity {
    /// The packaged app's AppUserModelID: `<family>!<app id>`.
    pub fn aumid(&self) -> String {
        format!("{}!{}", self.family_name, self.app_id)
    }

    /// The Store app's product page.
    pub fn store_page(&self) -> String {
        format!("ms-windows-store://pdp/?productid={}", self.product_id)
    }

    /// The Store's web page for the product.
    pub fn web_page(&self) -> String {
        format!("https://apps.microsoft.com/detail/{}", self.product_id)
    }
}

/// The Store reservation, parsed once.
pub fn identity() -> &'static StoreIdentity {
    static IDENTITY: OnceLock<StoreIdentity> = OnceLock::new();
    IDENTITY.get_or_init(|| {
        serde_json::from_str(IDENTITY_JSON).expect("store-identity.json is a valid Store identity")
    })
}

/// The package AUMID as a `&'static str` (made once), for [`crate::window_app_id`].
pub fn package_aumid() -> &'static str {
    static AUMID: OnceLock<String> = OnceLock::new();
    AUMID.get_or_init(|| identity().aumid())
}

/// The window and notification identity: [`crate::LINUX_APP_ID`] on Linux, else the package AUMID when packaged
/// (`packaged_aumid`), else [`crate::APP_ID`].
pub fn select_app_id(linux: bool, packaged_aumid: Option<&'static str>) -> &'static str {
    if linux {
        crate::LINUX_APP_ID
    } else {
        packaged_aumid.unwrap_or(crate::APP_ID)
    }
}

/// Whether this process runs with package identity (installed from the MSIX). Asked once.
pub fn packaged() -> bool {
    static PACKAGED: OnceLock<bool> = OnceLock::new();
    *PACKAGED.get_or_init(imp::packaged)
}

/// `ERROR_SUCCESS` (Win32).
const ERROR_SUCCESS: u32 = 0;
/// `ERROR_INSUFFICIENT_BUFFER` (Win32).
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

/// What `GetCurrentPackageFullName`'s `status` (asked with a zero-length buffer) says: packaged only on
/// `ERROR_INSUFFICIENT_BUFFER` (or `ERROR_SUCCESS`). `APPMODEL_ERROR_NO_PACKAGE` and any unexpected error count as
/// not packaged, so an installer copy never moves to the package's data root and looks like a new device.
pub fn packaged_from_status(status: u32) -> bool {
    matches!(status, ERROR_SUCCESS | ERROR_INSUFFICIENT_BUFFER)
}

/// The package's own data folder: `<local app data>\Packages\<family>\LocalState`.
pub fn packaged_data_dir(local_app_data: &Path, family: &str) -> PathBuf {
    local_app_data
        .join("Packages")
        .join(family)
        .join("LocalState")
}

/// The data root: `$DILLA_DATA_DIR` when set; packaged, `<LocalState>\Dilla Preview`; else the OS data dir's
/// `Dilla Preview` (`dilla_client::instances::default_root`), with every link on the way resolved ([`real_root`]). A packaged
/// copy never falls back to the Roaming root.
pub fn data_root() -> Result<PathBuf, StoreError> {
    let data_dir = if packaged() {
        dirs::data_local_dir().map(|lad| packaged_data_dir(&lad, &identity().family_name))
    } else {
        dirs::data_dir()
    };
    root_from(std::env::var_os(DATA_DIR_ENV), data_dir).map(real_root)
}

/// Whether the package's StartupTask launched this process (a login start: hidden, as `--hidden`). Off the package,
/// false.
pub fn startup_activated() -> bool {
    packaged() && imp::startup_activated()
}

/// What `--self-check` reports. Each field says that a packaged choice is the one in effect, so inside the installed
/// package every field is true, also on a fresh machine (Task 4's CI smoke asserts all five), and outside it every
/// field is false:
///
/// - `packaged`: the process has package identity ([`packaged`]).
/// - `aumid`: the window and notification identity ([`crate::window_app_id`]) equals the package AUMID.
/// - `root_in_package`: the data root ([`data_root`]) lies inside `<local app data>\Packages\<family>\LocalState`.
/// - `startup_api`: packaged, so autostart goes through the StartupTask API, and the manifest's task was found (its
///   state does not matter: a fresh install's task is off).
/// - `consent_packaged`: the consent store's key that is read is the package's (`ConsentStore\<cap>\<family>`), not
///   `NonPackaged`. The key need not exist (a fresh install has none).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SelfCheck {
    pub packaged: bool,
    pub aumid: bool,
    pub root_in_package: bool,
    pub startup_api: bool,
    pub consent_packaged: bool,
}

/// What [`SelfCheck::decide`] judges: the choices the process made.
#[derive(Debug, Clone, Copy)]
pub struct Inputs<'a> {
    pub packaged: bool,
    /// The window and notification identity in use.
    pub app_id: &'a str,
    /// The data root in use, if any.
    pub root: Option<&'a Path>,
    /// The local app data folder (`FOLDERID_LocalAppData`), if known.
    pub local_app_data: Option<&'a Path>,
    /// `StartupTask::GetAsync` found the manifest's task.
    pub startup_task_found: bool,
    /// The package family the consent-store key is read for (`None`: `NonPackaged`).
    pub consent_family: Option<&'a str>,
}

impl SelfCheck {
    /// The rules of the fields (see [`SelfCheck`]), applied to `inputs` for the reservation `id`.
    pub fn decide(inputs: Inputs<'_>, id: &StoreIdentity) -> Self {
        let root_in_package = match (inputs.root, inputs.local_app_data) {
            (Some(root), Some(lad)) => root.starts_with(packaged_data_dir(lad, &id.family_name)),
            _ => false,
        };
        let consent_key =
            &crate::native::permissions::consent_keys("microphone", inputs.consent_family)[2].1;
        Self {
            packaged: inputs.packaged,
            aumid: inputs.app_id == id.aumid(),
            root_in_package,
            startup_api: inputs.packaged && inputs.startup_task_found,
            consent_packaged: consent_key.ends_with(&format!(r"\{}", id.family_name)),
        }
    }

    /// This process's check. It asks the StartupTask (a blocking WinRT call): `--self-check` runs before any window.
    pub fn current() -> Self {
        let app_id = crate::window_app_id();
        let root = data_root().ok();
        let lad = dirs::data_local_dir();
        Self::decide(
            Inputs {
                packaged: packaged(),
                app_id,
                root: root.as_deref(),
                local_app_data: lad.as_deref(),
                startup_task_found: crate::native::autostart::startup_task_found(),
                consent_family: crate::native::permissions::consent_family(),
            },
            identity(),
        )
    }

    /// `packaged=<b> aumid=<b> root=<b> startup=<b> consent=<b>`: names and booleans, never a value.
    pub fn line(&self) -> String {
        format!(
            "packaged={} aumid={} root={} startup={} consent={}",
            self.packaged,
            self.aumid,
            self.root_in_package,
            self.startup_api,
            self.consent_packaged
        )
    }
}

#[cfg(windows)]
mod imp {
    use ::windows::ApplicationModel::Activation::ActivationKind;
    use ::windows::ApplicationModel::AppInstance;
    use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
    use windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;

    // The pure rule's codes are Win32's.
    const _: () = assert!(
        super::ERROR_SUCCESS == ERROR_SUCCESS
            && super::ERROR_INSUFFICIENT_BUFFER == ERROR_INSUFFICIENT_BUFFER
    );

    #[allow(unsafe_code)] // One size query; its SAFETY note is at the call.
    pub fn packaged() -> bool {
        let mut len: u32 = 0;
        // SAFETY: a length query: a valid out pointer for the length and no buffer (null, length 0). A packaged process
        // answers ERROR_INSUFFICIENT_BUFFER, an unpackaged one APPMODEL_ERROR_NO_PACKAGE.
        let status = unsafe { GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) };
        super::packaged_from_status(status)
    }

    pub fn startup_activated() -> bool {
        AppInstance::GetActivatedEventArgs()
            .and_then(|args| args.Kind())
            .is_ok_and(|kind| kind == ActivationKind::StartupTask)
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn packaged() -> bool {
        false
    }

    pub fn startup_activated() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::instances::root_from;
    use std::path::{Path, PathBuf};

    const FAMILY: &str = "JonasThim.Dilla_xzwwtnqghrg0p";

    #[test]
    fn identity_matches_the_store_reservation() {
        let id = identity();
        assert_eq!(id.name, "JonasThim.Dilla");
        assert_eq!(id.publisher, "CN=EC839A6F-2365-4091-828C-63A539583F7E");
        assert_eq!(id.publisher_display_name, "Jonas Thim");
        assert_eq!(id.family_name, FAMILY);
        assert_eq!(id.app_id, "Dilla");
        assert_eq!(id.product_id, "9MVL8G660SP7");
        assert!(id.listed, "alpha.43 lists the Store page");
        assert_eq!(id.aumid(), "JonasThim.Dilla_xzwwtnqghrg0p!Dilla");
        assert_eq!(
            id.store_page(),
            "ms-windows-store://pdp/?productid=9MVL8G660SP7"
        );
        assert_eq!(
            id.web_page(),
            "https://apps.microsoft.com/detail/9MVL8G660SP7"
        );
    }

    /// The struct is pinned to the file: exactly these keys, nothing more (deny_unknown_fields refuses an extra one).
    #[test]
    fn identity_struct_is_pinned_to_the_file() {
        let raw: serde_json::Value = serde_json::from_str(IDENTITY_JSON).unwrap();
        let mut keys: Vec<&str> = raw
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "appId",
                "familyName",
                "listed",
                "name",
                "productId",
                "publisher",
                "publisherDisplayName"
            ]
        );
        let extra = IDENTITY_JSON.replacen('{', r#"{"extra":1,"#, 1);
        assert!(serde_json::from_str::<StoreIdentity>(&extra).is_err());
    }

    #[test]
    fn packaged_root_never_equals_the_unpackaged_root() {
        let lad = Path::new(r"C:\Users\a\AppData\Local");
        let roaming = PathBuf::from(r"C:\Users\a\AppData\Roaming");
        let packaged = root_from(None, Some(packaged_data_dir(lad, FAMILY))).unwrap();
        let unpackaged = root_from(None, Some(roaming)).unwrap();
        assert_ne!(packaged, unpackaged);
        assert!(packaged.starts_with(lad.join("Packages").join(FAMILY).join("LocalState")));
        assert_eq!(
            root_from(Some(r"D:\x".into()), Some(packaged_data_dir(lad, FAMILY))).ok(),
            // `D:\x` is absolute only on Windows; on another host the override is refused, never the package root.
            cfg!(windows).then(|| PathBuf::from(r"D:\x"))
        );
        assert_eq!(
            root_from(Some("/x".into()), Some(packaged_data_dir(lad, FAMILY))).ok(),
            (!cfg!(windows)).then(|| PathBuf::from("/x"))
        );
    }

    #[test]
    fn app_id_is_the_package_aumid_only_when_packaged() {
        assert_eq!(select_app_id(true, Some("p!A")), crate::LINUX_APP_ID);
        assert_eq!(select_app_id(false, Some("p!A")), "p!A");
        assert_eq!(select_app_id(false, None), crate::APP_ID);
        assert_eq!(select_app_id(true, None), crate::LINUX_APP_ID);
    }

    fn packaged_check() -> SelfCheck {
        let id = identity();
        let lad = Path::new(r"C:\Users\a\AppData\Local");
        let root = root_from(None, Some(packaged_data_dir(lad, FAMILY))).unwrap();
        SelfCheck::decide(
            Inputs {
                packaged: true,
                app_id: &id.aumid(),
                root: Some(&root),
                local_app_data: Some(lad),
                startup_task_found: true,
                consent_family: Some(FAMILY),
            },
            id,
        )
    }

    /// Every field states a packaged choice the process made; inside the package on a clean machine each is true.
    #[test]
    fn self_check_fields_follow_their_rules() {
        let all = packaged_check();
        assert_eq!(
            all,
            SelfCheck {
                packaged: true,
                aumid: true,
                root_in_package: true,
                startup_api: true,
                consent_packaged: true,
            }
        );
        let id = identity();
        let lad = Path::new(r"C:\Users\a\AppData\Local");
        let packaged_root = root_from(None, Some(packaged_data_dir(lad, FAMILY))).unwrap();
        let roaming_root =
            root_from(None, Some(PathBuf::from(r"C:\Users\a\AppData\Roaming"))).unwrap();
        let aumid = id.aumid();
        let base = || Inputs {
            packaged: true,
            app_id: &aumid,
            root: Some(&packaged_root),
            local_app_data: Some(lad),
            startup_task_found: true,
            consent_family: Some(FAMILY),
        };
        // packaged: the process has package identity.
        let c = SelfCheck::decide(
            Inputs {
                packaged: false,
                ..base()
            },
            id,
        );
        assert!(!c.packaged);
        // aumid: the window and notification identity is the package's AUMID.
        let c = SelfCheck::decide(
            Inputs {
                app_id: crate::APP_ID,
                ..base()
            },
            id,
        );
        assert!(!c.aumid);
        // root: the data root lies inside the package's LocalState.
        let c = SelfCheck::decide(
            Inputs {
                root: Some(&roaming_root),
                ..base()
            },
            id,
        );
        assert!(!c.root_in_package);
        assert!(
            !SelfCheck::decide(
                Inputs {
                    root: None,
                    ..base()
                },
                id
            )
            .root_in_package
        );
        assert!(
            !SelfCheck::decide(
                Inputs {
                    local_app_data: None,
                    ..base()
                },
                id
            )
            .root_in_package
        );
        // startup: packaged, so the StartupTask API is the autostart backend, and the manifest's task was found.
        assert!(
            !SelfCheck::decide(
                Inputs {
                    startup_task_found: false,
                    ..base()
                },
                id
            )
            .startup_api
        );
        assert!(
            !SelfCheck::decide(
                Inputs {
                    packaged: false,
                    ..base()
                },
                id
            )
            .startup_api
        );
        // consent: the consent store's package key (not NonPackaged) is the one read; it need not exist.
        assert!(
            !SelfCheck::decide(
                Inputs {
                    consent_family: None,
                    ..base()
                },
                id
            )
            .consent_packaged
        );
        assert!(
            !SelfCheck::decide(
                Inputs {
                    consent_family: Some("Other_x"),
                    ..base()
                },
                id
            )
            .consent_packaged
        );
    }

    #[test]
    fn self_check_line_names_no_values() {
        let id = identity();
        for check in [packaged_check(), SelfCheck::default()] {
            let line = check.line();
            let parts: Vec<&str> = line.split(' ').collect();
            let names: Vec<&str> = parts.iter().map(|p| p.split('=').next().unwrap()).collect();
            assert_eq!(
                names,
                ["packaged", "aumid", "root", "startup", "consent"],
                "{line}"
            );
            for part in parts {
                let value = part.split_once('=').unwrap().1;
                assert!(value == "true" || value == "false", "{line}");
            }
            for secret in [
                &id.family_name,
                &id.product_id,
                &id.name,
                "Packages",
                "\\",
                "/",
            ] {
                assert!(!line.contains(secret), "{line}");
            }
        }
        assert_eq!(
            packaged_check().line(),
            "packaged=true aumid=true root=true startup=true consent=true"
        );
    }

    /// Only the answers a packaged process gives count as packaged; an unexpected error never moves the data root.
    #[test]
    fn only_a_package_answer_is_packaged() {
        assert!(!packaged_from_status(15700), "APPMODEL_ERROR_NO_PACKAGE");
        assert!(packaged_from_status(122), "ERROR_INSUFFICIENT_BUFFER");
        assert!(packaged_from_status(0), "ERROR_SUCCESS");
        for other in [5, 87, 1168, 15701, u32::MAX] {
            assert!(!packaged_from_status(other), "{other}");
        }
    }

    #[test]
    fn off_windows_nothing_is_packaged() {
        if !cfg!(windows) {
            assert!(!packaged());
            assert!(!startup_activated());
        }
    }
}
