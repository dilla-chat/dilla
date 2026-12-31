//! The channel access picker's words (docs/superpowers/specs/2026-12-06-channel-access-picker-design.md): the access
//! model's chips ([`dilla_client::features::channel_access`]) turned into the picker's plain view types
//! ([`PickerChip`], [`PickerOption`]), for the channel edit view and the create-channel dialog alike.
//!
//! A chip's key names its target: `everyone`, `r<hex>` a role, `m<hex>` a person ([`chip_key`], [`target_of`]).

use dilla_client::features::channel_access::{
    AccessChip, ChipTarget, Fixed, HOVER_NAMES, Hidden, hover_names,
};
use dilla_client::features::server_admin::{hex_id, unhex_id};
use dilla_client::state::{Member, UserId};
use dilla_desktop_ui::components::access_picker::{PickerChip, PickerOption};
use gpui::SharedString;

use crate::strings::{t, tf};

/// The key of the Everyone chip and option.
pub const EVERYONE_KEY: &str = "everyone";

/// The key a chip or option of `target` carries.
pub fn chip_key(target: ChipTarget) -> String {
    match target {
        ChipTarget::Everyone => EVERYONE_KEY.to_owned(),
        ChipTarget::Role(id) => format!("r{}", hex_id(&id)),
        ChipTarget::Member(user) => format!("m{}", hex_id(&user.0)),
    }
}

/// The target a key names; `None` for a key the screen never made.
pub fn target_of(key: &str) -> Option<ChipTarget> {
    if key == EVERYONE_KEY {
        return Some(ChipTarget::Everyone);
    }
    let (kind, hex) = key.split_at_checked(1)?;
    let id = unhex_id(hex)?;
    match kind {
        "r" => Some(ChipTarget::Role(id)),
        "m" => Some(ChipTarget::Member(UserId(id))),
        _ => None,
    }
}

/// A member's name as the picker shows it: the display name, else the username.
pub fn member_name(m: &Member) -> String {
    if m.display.is_empty() {
        m.username.clone()
    } else {
        m.display.clone()
    }
}

/// "1 member", "4 members".
pub fn count_text(n: usize) -> String {
    if n == 1 {
        t("chperm.access.count.one").to_owned()
    } else {
        tf("chperm.access.count.n", &[("n", &n.to_string())])
    }
}

fn cant_see_text(n: usize) -> String {
    if n == 1 {
        t("chperm.access.cantSee.one").to_owned()
    } else {
        tf("chperm.access.cantSee.n", &[("n", &n.to_string())])
    }
}

/// The fixed chip: "Owner and admins · always", or the AFK channel's "Everyone · always". Never removable.
pub fn fixed_chip(fixed: Fixed) -> PickerChip {
    let (who, name) = match fixed {
        Fixed::OwnerAndAdmins => (t("chperm.access.fixed"), t("chperm.access.fixedChip")),
        Fixed::AfkEveryone => (t("chperm.access.everyone"), t("chperm.access.afkChip")),
    };
    PickerChip {
        key: "fixed".into(),
        label: format!("{who} · {}", t("chperm.access.always")).into(),
        detail: SharedString::default(),
        name: name.into(),
        removable: false,
        hover: Vec::new(),
    }
}

/// The words of one chip, whatever made it.
pub struct ChipWords<'a> {
    pub target: ChipTarget,
    /// The role's or person's name; ignored for Everyone.
    pub label: &'a str,
    /// The members behind the chip (who see the channel through it, or, on the Except row, who it takes it from).
    pub count: usize,
    /// Who of them still can't see it, and why (the access row only).
    pub cant_see: Vec<(String, Hidden)>,
    /// The names its tooltip lists (at most [`HOVER_NAMES`]) and how many more.
    pub names: (Vec<String>, usize),
    pub locked: bool,
}

/// One chip as the picker draws it. A role or Everyone shows its count ("crew · 4"), a person only the name; a chip some of
/// whose members can't see says how many ("crew · 4, 1 can't see"), and its tooltip names them with the reason. A locked
/// chip has no remove, and its tooltip says why.
pub fn picker_chip(w: ChipWords<'_>) -> PickerChip {
    let label = match w.target {
        ChipTarget::Everyone => t("chperm.access.everyone").to_owned(),
        _ => w.label.to_owned(),
    };
    let person = matches!(w.target, ChipTarget::Member(_));
    let cant = (!w.cant_see.is_empty()).then(|| cant_see_text(w.cant_see.len()));
    let mut shown = if person {
        label.clone()
    } else {
        format!("{label} · {}", w.count)
    };
    if let Some(cant) = &cant {
        shown = format!("{shown}, {cant}");
    }
    let mut detail = if person {
        String::new()
    } else {
        count_text(w.count)
    };
    if let Some(cant) = &cant {
        detail = if detail.is_empty() {
            cant.clone()
        } else {
            format!("{detail}, {cant}")
        };
    }
    if w.locked {
        let locked = t("chperm.access.locked");
        detail = if detail.is_empty() {
            locked.to_owned()
        } else {
            format!("{detail}. {locked}")
        };
    }
    let name = match (w.locked, person) {
        (false, false) => tf(
            "chperm.access.chip",
            &[("name", &label), ("count", &count_text(w.count))],
        ),
        (false, true) => format!("{label}, {}", t("chperm.remove")),
        (true, false) => format!("{label}, {}", count_text(w.count)),
        (true, true) => label.clone(),
    };
    let mut hover: Vec<SharedString> = w.names.0.into_iter().map(Into::into).collect();
    if w.names.1 > 0 {
        hover.push(tf("chperm.access.more", &[("n", &w.names.1.to_string())]).into());
    }
    for (who, why) in &w.cant_see {
        let key = match why {
            Hidden::ServerRole => "chperm.access.reason.server",
            Hidden::HigherRole => "chperm.access.reason.higher",
            Hidden::MemberDenied => "chperm.access.reason.member",
        };
        hover.push(tf(key, &[("name", who)]).into());
    }
    if w.locked {
        hover.push(t("chperm.access.locked").into());
    }
    PickerChip {
        key: chip_key(w.target).into(),
        label: shown.into(),
        detail: detail.into(),
        name: name.into(),
        removable: !w.locked,
        hover,
    }
}

/// A chip of the channel's access model. On the Except row the count is everyone the chip takes the channel from, its
/// tooltip lists them, and no reason is shown (each reads "a higher role hides it": the exception itself).
pub fn model_chip(chip: &AccessChip, members: &[Member], except: bool) -> PickerChip {
    let named = |user: UserId| {
        members
            .iter()
            .find(|m| m.user_id == user)
            .map(member_name)
            .unwrap_or_default()
    };
    let (count, cant_see, names) = if except {
        let all = AccessChip {
            cant_see: Vec::new(),
            ..chip.clone()
        };
        (
            chip.sees as usize + chip.cant_see.len(),
            Vec::new(),
            hover_names(&all, members),
        )
    } else {
        // Everyone's members whom an overwrite of this channel hides are the Except row's own chips: only a server-wide
        // reason is news on it.
        let everyone = chip.target == ChipTarget::Everyone;
        (
            chip.sees as usize,
            chip.cant_see
                .iter()
                .filter(|(_, why)| !everyone || *why == Hidden::ServerRole)
                .map(|(user, why)| (named(*user), *why))
                .collect(),
            hover_names(chip, members),
        )
    };
    picker_chip(ChipWords {
        target: chip.target,
        label: if chip.left {
            t("chperm.left.name")
        } else {
            &chip.label
        },
        count,
        cant_see,
        names,
        locked: chip.locked,
    })
}

/// The names a tooltip lists for `holders`: sorted, at most [`HOVER_NAMES`], and how many more.
pub fn names_of<'a>(holders: impl Iterator<Item = &'a Member>) -> (Vec<String>, usize) {
    let mut names: Vec<String> = holders.map(member_name).collect();
    names.sort_by_cached_key(|n| n.to_lowercase());
    let rest = names.len().saturating_sub(HOVER_NAMES);
    names.truncate(HOVER_NAMES);
    (names, rest)
}

/// An Add option.
pub fn option(target: ChipTarget, label: &str) -> PickerOption {
    PickerOption {
        key: chip_key(target).into(),
        label: match target {
            ChipTarget::Everyone => t("chperm.access.everyone").into(),
            _ => label.to_owned().into(),
        },
        person: matches!(target, ChipTarget::Member(_)),
    }
}

/// The name an announcement gives a target.
pub fn spoken_name(target: ChipTarget, label: &str) -> String {
    match target {
        ChipTarget::Everyone => t("chperm.access.everyone").to_owned(),
        _ => label.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_name_their_targets_and_nothing_else() {
        let role = ChipTarget::Role([0xab; 16]);
        let person = ChipTarget::Member(UserId([3; 16]));
        for t in [ChipTarget::Everyone, role, person] {
            assert_eq!(target_of(&chip_key(t)), Some(t));
        }
        assert_eq!(target_of("x00"), None);
        assert_eq!(target_of("r12"), None);
        assert_eq!(target_of(""), None);
    }

    #[test]
    fn a_role_chip_counts_and_says_who_cant_see() {
        let chip = picker_chip(ChipWords {
            target: ChipTarget::Role([1; 16]),
            label: "crew",
            count: 4,
            cant_see: vec![("Kim".into(), Hidden::MemberDenied)],
            names: (vec!["Lo".into()], 0),
            locked: false,
        });
        assert_eq!(chip.label, "crew · 4, 1 can’t see");
        assert_eq!(chip.name, "crew, 4 members, remove");
        assert!(chip.removable);
        assert_eq!(chip.hover.len(), 2);
    }

    #[test]
    fn a_locked_person_chip_has_no_remove() {
        let chip = picker_chip(ChipWords {
            target: ChipTarget::Member(UserId([1; 16])),
            label: "Ana",
            count: 1,
            cant_see: Vec::new(),
            names: (Vec::new(), 0),
            locked: true,
        });
        assert_eq!(chip.label, "Ana");
        assert_eq!(chip.name, "Ana");
        assert!(!chip.removable);
        assert_eq!(
            chip.hover,
            vec![SharedString::from(t("chperm.access.locked"))]
        );
    }
}
