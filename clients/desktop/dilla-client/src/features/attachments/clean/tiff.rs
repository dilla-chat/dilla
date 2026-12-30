//! The TIFF block an EXIF part holds: all that is read of it is the direction the picture is turned.

/// A block that holds the direction alone.
pub(super) const LEN: usize = 26;

/// The direction of `block` (2 to 8), or none for a picture that stands as it is, or a block that does not say.
pub(super) fn direction(block: &[u8]) -> Option<u8> {
    let little = match block.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let u16_at = |at: usize| {
        let x = super::array(block, at)?;
        Some(if little {
            u16::from_le_bytes(x)
        } else {
            u16::from_be_bytes(x)
        })
    };
    let first: [u8; 4] = super::array(block, 4)?;
    let first = if little {
        u32::from_le_bytes(first)
    } else {
        u32::from_be_bytes(first)
    };
    let first = usize::try_from(first).ok()?;
    let rows = usize::from(u16_at(first)?);
    for row in 0..rows {
        let at = first.checked_add(2 + 12 * row)?;
        // Orientation, one SHORT.
        if u16_at(at)? == 0x0112 {
            let turned = u16_at(at.checked_add(8)?)?;
            return u8::try_from(turned).ok().filter(|t| (2..=8).contains(t));
        }
    }
    None
}

/// The block that says `direction` and nothing else.
pub(super) fn block(direction: u8) -> [u8; LEN] {
    let mut out = *b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\0\0\0\0\0\0\0";
    out[19] = direction;
    out
}
