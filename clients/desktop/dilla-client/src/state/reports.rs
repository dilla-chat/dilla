//! `reports`: the reports slice of [`super::AppState`]: whether this account runs the host, and what the host can do.
//!
//! The reports themselves are never here: a report holds a message in the clear, so a page is answered to whoever asked
//! for it ([`crate::features::reports::Reports::list_reports`]) and to nobody else.

use crate::gateway::frames::Value;

/// The slice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReportsState {
    /// This account runs the host (`GET /v1/accounts/me` element 4, bit 0), as last read.
    pub host_admin: bool,
    /// The host said so itself: it refused the queue to an account that had the flag. Until an account read gives it back.
    pub refused: bool,
    pub features: Features,
}

/// `GET /v1/instance` element 12: what the host can do beyond its wire version. A host that names none has none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Features(u64);

impl Features {
    /// From the document's element, if it has one.
    pub(crate) fn of(element: Option<&Value>) -> Self {
        Self::from_bits(element.and_then(Value::as_uint).unwrap_or(0))
    }

    pub fn from_bits(bits: u64) -> Self {
        Self(bits)
    }

    /// A host admin is not shown reports about their own messages, and the queue is read a page at a time (`before`).
    pub fn withholds_reports(self) -> bool {
        self.0 & 1 != 0
    }

    /// The host can remove a file for everyone.
    pub fn file_removals(self) -> bool {
        self.0 & 2 != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_feature_is_its_own_bit() {
        let read = |n| Features::of(Some(&Value::Uint(n)));
        let both = |f: Features| (f.withholds_reports(), f.file_removals());
        assert_eq!(both(Features::of(None)), (false, false));
        assert_eq!(both(read(0)), (false, false));
        assert_eq!(both(read(1)), (true, false));
        assert_eq!(both(read(2)), (false, true));
        assert_eq!(both(read(0xff)), (true, true));
        assert_eq!(both(Features::of(Some(&Value::Null))), (false, false));
    }
}
