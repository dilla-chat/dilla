//! Which of several concurrent reads of one thing may still land: the structure reads ([`crate::client`]), the open
//! thread's reads ([`crate::features::threads`]) and the reads of a community's soundboard catalog
//! ([`crate::features::soundboard`]).

/// Reads of one thing run concurrently, so they may end out of order: a read that began before a change can end after one
/// that began later and saw it. Only an answer newer than the last one shown lands; an older one finishing late would put
/// back what the change removed (a list without a new channel, a deleted thread reply), and nothing would read it again
/// until the next change.
#[derive(Debug, Default)]
pub(crate) struct ReadOrder {
    started: u64,
    shown: u64,
}

impl ReadOrder {
    /// A read starts: its number.
    pub(crate) fn start(&mut self) -> u64 {
        self.started += 1;
        self.started
    }

    /// A write of what the reads read, made here: of the community or channel list (controller.ts `listWritten`), or,
    /// for a soundboard catalog, of the clip store or a favourite, or its community forgotten. Every read started so far
    /// counts as older than it, so one still in flight is not applied over it. Answers whether one may be in flight
    /// (started after the last one shown): it may also carry another change than this write, so it is to be read again.
    pub(crate) fn written(&mut self) -> bool {
        let pending = self.started > self.shown;
        self.started += 1;
        self.shown = self.started;
        pending
    }

    /// Whether a read newer than `seq` is already shown (so a failure of `seq` leaves nothing to read again).
    pub(crate) fn superseded(&self, seq: u64) -> bool {
        seq <= self.shown
    }

    /// Whether read `seq`'s answer is shown (no newer one is); if so, it is the one shown.
    pub(crate) fn lands(&mut self, seq: u64) -> bool {
        if seq <= self.shown {
            return false;
        }
        self.shown = seq;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::ReadOrder;

    #[test]
    fn a_structure_read_ending_after_a_newer_one_is_dropped() {
        // Reads 1 and 2 start (a channel is created between them); 2 ends first and lands, 1 ends late and must not put
        // back its older list.
        let mut order = ReadOrder::default();
        let (first, second) = (order.start(), order.start());
        assert!(order.lands(second));
        assert!(!order.lands(first), "the older read is dropped");
        // A newer read still lands, and in order every read lands.
        let third = order.start();
        assert!(order.lands(third));
        let (a, b) = (order.start(), order.start());
        assert!(order.lands(a));
        assert!(order.lands(b));
    }

    /// The tail of `client::tests::a_stale_read_after_an_own_rename_keeps_the_new_name`: the write asks for the structure
    /// again only while a read may be in flight.
    #[test]
    fn a_write_reads_again_only_while_a_read_is_in_flight() {
        let mut order = ReadOrder::default();
        let read = order.start();
        assert!(order.written(), "a read was in flight: read again");
        assert!(!order.lands(read), "and it is not applied");
        assert!(!order.written(), "nothing in flight: no read");
    }
}
