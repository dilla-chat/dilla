//! Which characters show nothing. The rule is protocol/09 § Accounts and devices, "The text rule"; the desktop client
//! reads the same table for profile text.

/// The code points with Default_Ignorable_Code_Point=Yes in Unicode 17.0.0 (inclusive ranges, ascending), as
/// `internal/auth/profile_tables.go`, which scripts/gen-profile-text-tables.mjs writes and checks.
pub const DEFAULT_IGNORABLE: &[(u32, u32)] = &[
    (0x00AD, 0x00AD),
    (0x034F, 0x034F),
    (0x061C, 0x061C),
    (0x115F, 0x1160),
    (0x17B4, 0x17B5),
    (0x180B, 0x180F),
    (0x200B, 0x200F),
    (0x202A, 0x202E),
    (0x2060, 0x206F),
    (0x3164, 0x3164),
    (0xFE00, 0xFE0F),
    (0xFEFF, 0xFEFF),
    (0xFFA0, 0xFFA0),
    (0xFFF0, 0xFFF8),
    (0x1BCA0, 0x1BCA3),
    (0x1D173, 0x1D17A),
    (0xE0000, 0xE0FFF),
];

/// A reader sees nothing of `c`: white space, a Default_Ignorable_Code_Point, the empty Braille cell (U+2800) or an
/// interlinear annotation mark (U+FFF9 to U+FFFB).
pub fn invisible(c: char) -> bool {
    let cp = u32::from(c);
    c.is_whitespace()
        || matches!(cp, 0x2800 | 0xfff9..=0xfffb)
        || DEFAULT_IGNORABLE
            .iter()
            .any(|&(from, to)| (from..=to).contains(&cp))
}
