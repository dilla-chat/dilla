//! The words of a channel's permission grid (Advanced permissions). What is true of a row is
//! [`dilla_client::features::channel_grid`]'s to say.

use dilla_client::features::channel_grid::{Grid, Head, Locked, Offer, asked_in};
use dilla_client::features::server_admin::{PERM_GROUPS, Tri, channel_grid_bits};
use dilla_desktop_ui::components::server_settings::permission_grid::{
    GridFold, GridGroup, GridRow, GridRule, GridStale, GridWords,
};

use crate::strings::{t, tf};

/// The rights whose hint in a channel's grid is not the role editor's: a channel changes less than a role does, and a
/// hint beside three choices has two lines.
const CHANNEL_HINTS: [&str; 7] = [
    "manageChannels",
    "invite",
    "history",
    "manageMessages",
    "everyone",
    "mute",
    "move",
];

/// The channel the grid is of, and who looks at it.
pub(super) struct GridOf<'a> {
    pub grid: Grid<'a>,
    /// [`dilla_client::state::Channel::kind`].
    pub kind: u8,
    /// The Bot's name in this server.
    pub bot: &'a str,
    /// The groups that were unfolded.
    pub unfolded: &'a [String],
}

/// What is said over the rights of an entry.
pub(super) fn head(of: &GridOf<'_>) -> Vec<String> {
    let whose = of.grid.head().map(|head| match head {
        Head::Owner => t("perm.channel.owner").to_owned(),
        Head::Administrators => t("perm.channel.administrators").to_owned(),
        Head::Bot => tf("perm.channel.bot", &[("bot", of.bot)]),
    });
    let default = t("perm.channel.default").to_owned();
    whose.into_iter().chain([default]).collect()
}

pub(super) fn words() -> GridWords {
    GridWords {
        choices: [
            t("perm.allow").into(),
            t("perm.inherit").into(),
            t("perm.deny").into(),
        ],
        deny_only: t("perm.channel.denyOnly").into(),
        not_here: t("perm.channel.inRoles").into(),
        open_roles: t("perm.channel.openRoles").into(),
        clear: t("perm.channel.clear").into(),
    }
}

pub(super) fn groups(of: &GridOf<'_>) -> Vec<GridGroup> {
    PERM_GROUPS
        .iter()
        .filter_map(|(group, keys)| {
            let offered: Vec<(&str, u32)> = keys
                .iter()
                .copied()
                .filter(|(_, bit)| channel_grid_bits(*bit))
                .collect();
            let (_, first) = offered.first()?;
            let title = t(&format!("perm.group.{group}"));
            // A group's rights ask for the same kind of channel.
            let fold = (!asked_in(*first, of.kind)).then(|| {
                let set = offered
                    .iter()
                    .filter(|(_, bit)| of.grid.row(*bit).stored != Tri::Inherit);
                let open = of.unfolded.iter().any(|g| g == group);
                fold(group, title, (offered.len(), set.count()), open)
            });
            Some(GridGroup {
                id: (*group).into(),
                title: title.into(),
                fold,
                rows: offered
                    .iter()
                    .map(|(key, bit)| row(of, key, *bit))
                    .collect(),
            })
        })
        .collect()
}

fn fold(group: &str, title: &str, (rights, set): (usize, usize), open: bool) -> GridFold {
    let why = t(match group {
        "text" => "perm.channel.noMessages",
        "music" => "perm.channel.musicInCall",
        _ => "perm.channel.noCall",
    });
    if open {
        return GridFold {
            open,
            name: title.into(),
            note: why.into(),
        };
    }
    let mut count = if rights == 1 {
        t("perm.channel.folded.one").to_owned()
    } else {
        tf("perm.channel.folded.n", &[("n", &rights.to_string())])
    };
    if set > 0 {
        let set = tf("perm.channel.folded.set", &[("n", &set.to_string())]);
        count = format!("{count}, {set}");
    }
    GridFold {
        open,
        name: format!("{title}, {count}").into(),
        note: format!("{count} · {why}").into(),
    }
}

fn row(of: &GridOf<'_>, key: &str, bit: u32) -> GridRow {
    let label = t(&format!("perm.{key}"));
    let named = |key: &str| tf(key, &[("name", label)]);
    let row = of.grid.row(bit);
    // The way to Roles is open whoever looks: nothing is set here.
    let locked = row.locked.map(|why| match why {
        Locked::Left => t("chperm.left.locked").to_owned(),
        Locked::Rank => t("chperm.access.locked").to_owned(),
        Locked::Releases => t("perm.channel.releases").to_owned(),
        Locked::NotHeld => named("perm.channel.locked"),
        Locked::OnlyDefault => named("perm.channel.onlyDefault"),
        Locked::DefaultTogether(other) => tf(
            "perm.channel.defaultTogether",
            &[("name", label), ("other", label_of(other))],
        ),
        Locked::EntryHolds(other) => tf("perm.channel.entryHolds", &[("name", label_of(other))]),
    });
    let only_default = matches!(
        row.locked,
        Some(Locked::OnlyDefault | Locked::DefaultTogether(_))
    );
    let stale = row.does_nothing.then(|| {
        let (text, clear) = match row.stored {
            Tri::Deny => ("perm.channel.stale.deny", "perm.channel.clear.deny"),
            _ => ("perm.channel.stale.allow", "perm.channel.clear.allow"),
        };
        GridStale {
            text: t(text).into(),
            clear: (locked.is_none() || only_default).then(|| named(clear).into()),
        }
    });
    let (rule, name) = match row.offer {
        Offer::SetInRoles => (GridRule::SetInRoles, named("perm.channel.openRoles.name")),
        _ if locked.is_some() && !only_default => {
            (rule_of(row.offer), named("perm.channel.locked.name"))
        }
        Offer::DenyOnly => (GridRule::DenyOnly, named("perm.channel.denyOnly.name")),
        Offer::ThreeWay | Offer::LiftsDeny => (GridRule::ThreeWay, label.to_owned()),
    };
    let hint = if row.offer == Offer::LiftsDeny {
        t(match of.grid.entry.kind {
            0 => "perm.channel.mute.lifts.hint",
            _ => "perm.channel.mute.liftsPerson.hint",
        })
        .into()
    } else if CHANNEL_HINTS.contains(&key) {
        t(&format!("perm.channel.{key}.hint")).into()
    } else {
        crate::screens::bot_admin::perm_hint(key, of.bot).into()
    };
    GridRow {
        id: bit.to_string().into(),
        label: label.into(),
        hint,
        value: row.stored.wire(),
        rule,
        name: name.into(),
        stale,
        locked: locked
            .filter(|_| rule != GridRule::SetInRoles)
            .map(Into::into),
        only: only_default.then_some(Tri::Inherit.wire()),
    }
}

fn rule_of(offer: Offer) -> GridRule {
    match offer {
        Offer::ThreeWay | Offer::LiftsDeny => GridRule::ThreeWay,
        Offer::DenyOnly => GridRule::DenyOnly,
        Offer::SetInRoles => GridRule::SetInRoles,
    }
}

/// The label of the right `bit`.
fn label_of(bit: u32) -> &'static str {
    let mut keys = PERM_GROUPS.iter().flat_map(|(_, keys)| keys.iter());
    keys.find(|(_, b)| *b == bit)
        .map_or("", |(key, _)| t(&format!("perm.{key}")))
}
