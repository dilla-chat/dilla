//! Which resolved addresses a link preview may connect to (spec § Link previews, plan Global Constraints "Refused
//! addresses"). Everything not on the open internet is refused: this device's own loopback, the LAN it sits on, the
//! carrier's NAT, link-local and multicast ranges, the unspecified address and the documentation and benchmarking
//! ranges.
//!
//! IPv6 is an allowlist (Task 8 fix round 1): an address that carries an IPv4 one (v4-mapped `::ffff:0:0/96`, SIIT
//! `::ffff:0:0:0/96`, the deprecated v4-compatible `::/96`, NAT64 `64:ff9b::/96`, 6to4 `2002::/16`) is judged by the
//! IPv4 address it carries; any other must be global unicast `2000::/3`, less `2001::/23` (Teredo, ORCHID and the other
//! IETF protocol assignments), `2001:db8::/32` (documentation) and `3fff::/20` (documentation). So unique-local,
//! link-local, site-local, multicast, discard, the local-use NAT64 prefix `64:ff9b:1::/48` and every unassigned range
//! are refused without being named.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Whether `ip` is an address on the open internet that a preview fetch may connect to.
pub fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => public_v4(v4),
        IpAddr::V6(v6) => public_v6(v6),
    }
}

/// `(network, prefix length)` of every refused IPv4 range.
const REFUSED_V4: [([u8; 4], u8); 14] = [
    ([0, 0, 0, 0], 8),
    ([10, 0, 0, 0], 8),
    ([100, 64, 0, 0], 10),
    ([127, 0, 0, 0], 8),
    ([169, 254, 0, 0], 16),
    ([172, 16, 0, 0], 12),
    ([192, 0, 0, 0], 24),
    ([192, 0, 2, 0], 24),
    ([192, 168, 0, 0], 16),
    ([198, 18, 0, 0], 15),
    ([198, 51, 100, 0], 24),
    ([203, 0, 113, 0], 24),
    ([224, 0, 0, 0], 4),
    ([240, 0, 0, 0], 4),
];

fn public_v4(ip: Ipv4Addr) -> bool {
    let bits = u32::from(ip);
    !REFUSED_V4.iter().any(|(net, len)| {
        let mask = u32::MAX << (32 - u32::from(*len));
        bits & mask == u32::from_be_bytes(*net) & mask
    })
}

/// `(network, prefix length)` of the ranges inside `2000::/3` that are not the open internet.
const REFUSED_GLOBAL_V6: [(u128, u8); 3] = [
    (0x2001 << 112, 23),
    (0x2001_0db8 << 96, 32),
    (0x3fff << 112, 20),
];

fn public_v6(ip: Ipv6Addr) -> bool {
    let bits = u128::from(ip);
    // `::` and `::1` are v4-compatible forms of 0.0.0.0 and 0.0.0.1, both in 0/8: refused there.
    if let Some(v4) = embedded_v4(bits) {
        return public_v4(v4);
    }
    // Global unicast only.
    if bits >> 125 != 0b001 {
        return false;
    }
    !REFUSED_GLOBAL_V6.iter().any(|(net, len)| {
        let mask = u128::MAX << (128 - u32::from(*len));
        bits & mask == net & mask
    })
}

/// The IPv4 address an IPv6 one carries: v4-mapped `::ffff:a.b.c.d`, SIIT `::ffff:0:a.b.c.d`, v4-compatible
/// `::a.b.c.d`, NAT64 `64:ff9b::a.b.c.d` (RFC 6052's well-known prefix) and 6to4 `2002:aabb:ccdd::/48`.
fn embedded_v4(bits: u128) -> Option<Ipv4Addr> {
    let low = Ipv4Addr::from(bits as u32);
    let high = bits >> 32;
    if high == 0xffff || high == 0xffff_0000 || high == 0 || high == 0x0064_ff9b << 64 {
        return Some(low);
    }
    if bits >> 112 == 0x2002 {
        return Some(Ipv4Addr::from((bits >> 80) as u32));
    }
    None
}
