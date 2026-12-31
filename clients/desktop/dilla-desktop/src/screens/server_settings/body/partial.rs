//! What the Edit channel dialog says when its Save stops half way: what is saved, what is not, and why.

use dilla_client::features::channel_access::ChipTarget;
use dilla_client::features::channel_save::{ChannelSaved, Part};
use dilla_client::features::server_admin::AdminError;

use super::{edit_failure, permission_error};
use crate::strings::{t, tf};

/// What a Save changes, by name.
#[derive(Default)]
pub(super) struct Parts {
    pub names: Vec<(Part, String)>,
    /// The Save makes an open channel private.
    pub closes: bool,
}

impl Parts {
    fn names(&self, of: impl Fn(Part) -> bool) -> Option<String> {
        let mut names: Vec<&str> = self
            .names
            .iter()
            .filter(|(part, _)| of(*part))
            .map(|(_, name)| name.as_str())
            .collect();
        // Several people who left have one name.
        names.dedup();
        (!names.is_empty()).then(|| names.join(", "))
    }

    /// Why nothing was sent at all.
    pub fn unsent(&self, e: AdminError) -> ChannelSaved {
        let left: Vec<Part> = self.names.iter().map(|(part, _)| *part).collect();
        // Only a Save of permissions, or of the history, reads something first.
        let of_access = left.iter().find(|p| matches!(p, Part::Access(_)));
        ChannelSaved {
            // Somebody else may have closed it.
            open: (e.code != "E_ENTRIES_CHANGED").then_some(self.closes),
            stopped: Some((of_access.copied().unwrap_or(Part::History), e)),
            left,
            ..ChannelSaved::default()
        }
    }

    /// What the dialog says and stays open for; `None` when all of it is saved.
    pub fn words(&self, done: &ChannelSaved) -> Option<String> {
        let saved = self.names(|p| done.saved.contains(&p));
        let left = self.names(|p| done.left.contains(&p));
        let gone = self.names(
            |p| matches!(p, Part::Access(ChipTarget::Member(user)) if done.gone.contains(&user)),
        );
        let still_open = self.closes && done.open == Some(true);
        let list = |key, names: &Option<String>| names.as_ref().map(|n| tf(key, &[("names", n)]));
        let mut words = Vec::new();
        if done.stopped.is_none() && done.changed {
            words.extend(list("chperm.partial.saved", &saved));
        }
        if let Some((part, e)) = &done.stopped {
            // One thing was to be saved, and the reason says that it was not.
            let alone = saved.is_none() && done.left.len() == 1 && !still_open;
            if !alone || done.unknown.is_some() {
                words.extend(list("chperm.partial.saved", &saved));
                words.extend(list("chperm.partial.left", &left));
            }
            if done.unknown.is_some() {
                let unknown = self.names(|p| Some(p) == done.unknown);
                words.extend(list("chperm.partial.unknown", &unknown));
            } else {
                words.push(reason(*part, e));
                // First "Show the changes": a Save over the entries of before is refused again.
                if saved.is_some() && !done.changed && e.code != "E_ENTRIES_CHANGED" {
                    words.push(t("chperm.partial.retry").to_owned());
                }
            }
        }
        if done.changed {
            words.push(t("chperm.error.changed").to_owned());
        }
        if still_open {
            words.push(t("chperm.partial.stillOpen").to_owned());
        }
        words.extend(list("chperm.partial.gone", &gone));
        if gone.is_some() && done.stopped.is_none() && !done.changed {
            words.push(t("chperm.partial.rest").to_owned());
        }
        (!words.is_empty()).then(|| words.join(" "))
    }
}

fn reason(part: Part, e: &AdminError) -> String {
    match part {
        Part::Fields | Part::History => edit_failure(e),
        Part::Bot => tf("bot.channel.error", &[("code", &e.code)]),
        Part::Access(_) => permission_error(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Somebody else changed the entries, and may have closed the channel: this draft does not know whether it is open.
    #[test]
    fn a_changed_channel_is_not_called_open() {
        let parts = Parts {
            names: vec![(Part::Access(ChipTarget::Everyone), "everyone".into())],
            closes: true,
        };
        let refused = |code: &str| {
            let code = code.to_owned();
            parts.unsent(AdminError { status: 0, code }).open
        };
        assert_eq!(refused("E_ENTRIES_CHANGED"), None);
        assert_eq!(refused("E_MEMBERS_UNREAD"), Some(true));
    }
}
