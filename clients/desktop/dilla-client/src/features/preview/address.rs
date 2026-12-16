//! Which resolved addresses a link preview may connect to (spec § Link previews, plan Global Constraints "Refused
//! addresses"). Everything not on the open internet is refused: this device's own loopback, the LAN it sits on, the
//! carrier's NAT, link-local and multicast ranges, the unspecified address and the documentation and benchmarking
//! ranges. An IPv6 address that carries an IPv4 one (v4-mapped `::ffff:0:0/96`, the deprecated v4-compatible `::/96`,
//! NAT64 `64:ff9b::/96`, 6to4 `2002::/16`) is judged by the IPv4 address it carries.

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

/// `(network, prefix length)` of every refused IPv6 range; `::` and `::1` are matched exactly.
const REFUSED_V6: [(u128, u8); 5] = [
    (0xfc00 << 112, 7),
    (0xfe80 << 112, 10),
    (0xff00 << 112, 8),
    (0x2001_0db8 << 96, 32),
    (0x0100 << 112, 64),
];

fn public_v6(ip: Ipv6Addr) -> bool {
    let bits = u128::from(ip);
    if bits == 0 || bits == 1 {
        return false;
    }
    if let Some(v4) = embedded_v4(bits) {
        return public_v4(v4);
    }
    !REFUSED_V6.iter().any(|(net, len)| {
        let mask = u128::MAX << (128 - u32::from(*len));
        bits & mask == net & mask
    })
}

/// The IPv4 address an IPv6 one carries: v4-mapped `::ffff:a.b.c.d`, v4-compatible `::a.b.c.d`, NAT64
/// `64:ff9b::a.b.c.d` (RFC 6052's well-known prefix) and 6to4 `2002:aabb:ccdd::/48`.
fn embedded_v4(bits: u128) -> Option<Ipv4Addr> {
    let low = Ipv4Addr::from(bits as u32);
    if bits >> 32 == 0xffff || bits >> 32 == 0 {
        return Some(low);
    }
    if bits >> 32 == 0x0064_ff9b << 64 {
        return Some(low);
    }
    if bits >> 112 == 0x2002 {
        return Some(Ipv4Addr::from((bits >> 80) as u32));
    }
    None
}
