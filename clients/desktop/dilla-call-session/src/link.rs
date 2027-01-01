//! Whether a join is still the one this device's media should be in, and the end of a call's loop: a leave, a move, a
//! rejoin, the room's own end or the session's.

use std::sync::Arc;

use dilla_client::features::voice::MediaLink;
use tokio::sync::watch;

/// Resolves once the session is dropped (`Ctx::closed`'s sender is gone).
pub async fn session_closed(mut closed: watch::Receiver<()>) {
    while closed.changed().await.is_ok() {}
}

/// Whether two links are of one join. The call's id does not say: a rejoin within the seconds a call outlives its last
/// member is the same call. The epochs do: each join hands on a channel of its own, and a link renewed within a join (a
/// new token) could only go on with that one.
pub fn same_join(a: &MediaLink, b: &MediaLink) -> bool {
    a.call_id == b.call_id && a.epochs.same_channel(&b.epochs)
}

/// Whether `link`'s join is still what this device's media should be in.
pub fn is_current(links: &watch::Receiver<Option<Arc<MediaLink>>>, link: &MediaLink) -> bool {
    links.borrow().as_ref().is_some_and(|l| same_join(l, link))
}

/// Resolves once `link`'s join is no longer the current one (left, or replaced by another call's or a rejoin's).
pub async fn superseded(mut links: watch::Receiver<Option<Arc<MediaLink>>>, link: &MediaLink) {
    loop {
        if !is_current(&links, link) {
            return;
        }
        if links.changed().await.is_err() {
            return;
        }
    }
}

/// Why a call's loop ended.
#[derive(Debug, PartialEq, Eq)]
pub enum CallOver {
    /// The session was dropped.
    SessionClosed,
    /// The person left, moved, or left and came back: the client has done all of that call's end.
    Superseded,
    /// The room ended on its own (`None`: its events stopped with no reason).
    Room(Option<dilla_media::RoomEnd>),
    /// The loop itself: nothing can reach it any more.
    Loop,
}

/// Runs `session`, the loop of `link`'s join, until the call is over, and drops it then with whatever it awaits: no answer
/// it waits for holds an end back. Of ends that come together the first in [`CallOver`]'s order counts.
pub async fn until_over(
    closed: watch::Receiver<()>,
    links: watch::Receiver<Option<Arc<MediaLink>>>,
    link: &MediaLink,
    mut room_end: watch::Receiver<Option<dilla_media::RoomEnd>>,
    session: impl std::future::Future<Output = ()>,
) -> CallOver {
    tokio::select! {
        biased;
        () = session_closed(closed) => CallOver::SessionClosed,
        () = superseded(links, link) => CallOver::Superseded,
        end = async { room_end.wait_for(Option::is_some).await.map_or(None, |end| *end) } => CallOver::Room(end),
        () = session => CallOver::Loop,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{media_link, renewed};
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Told when it is dropped: what the call's loop awaited was let go.
    struct LetGo(Arc<AtomicBool>);

    impl Drop for LetGo {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    /// Something the call's loop awaits that never answers, and whether it was let go.
    fn held() -> (impl std::future::Future<Output = ()>, Arc<AtomicBool>) {
        let gone = Arc::new(AtomicBool::new(false));
        let guard = LetGo(gone.clone());
        let session = async move {
            let _guard = guard;
            std::future::pending().await
        };
        (session, gone)
    }

    /// Whatever the call's loop awaits, a leave, a move, a rejoin of the same call, the room's own end and the session's end
    /// each end it at once and let that go.
    #[test]
    fn a_leave_a_move_and_a_room_end_cancel_what_the_loop_awaits() {
        let removed = dilla_media::RoomEnd::Removed;
        type Change = Box<dyn FnOnce(&mut Ends)>;
        struct Ends {
            links: watch::Sender<Option<Arc<MediaLink>>>,
            room: Option<watch::Sender<Option<dilla_media::RoomEnd>>>,
            closed: Option<watch::Sender<()>>,
        }
        let to = |next: Option<[u8; 16]>| -> Change {
            Box::new(move |e: &mut Ends| drop(e.links.send_replace(next.map(media_link))))
        };
        let cases: [(&str, Change, CallOver); 6] = [
            ("a leave", to(None), CallOver::Superseded),
            ("a move", to(Some([4; 16])), CallOver::Superseded),
            ("a rejoin", to(Some([2; 16])), CallOver::Superseded),
            (
                "the room's end",
                Box::new(move |e: &mut Ends| {
                    e.room.as_ref().unwrap().send_replace(Some(removed));
                }),
                CallOver::Room(Some(removed)),
            ),
            (
                "the room's events stop",
                Box::new(|e: &mut Ends| e.room = None),
                CallOver::Room(None),
            ),
            (
                "the session's end",
                Box::new(|e: &mut Ends| e.closed = None),
                CallOver::SessionClosed,
            ),
        ];
        for (what, change, over) in cases {
            let link = media_link([2; 16]);
            let (links, links_rx) = watch::channel(Some(link.clone()));
            let (room, room_rx) = watch::channel(None);
            let (closed, closed_rx) = watch::channel(());
            let mut ends = Ends {
                links,
                room: Some(room),
                closed: Some(closed),
            };
            let (session, gone) = held();
            let mut until = Box::pin(until_over(closed_rx, links_rx, &link, room_rx, session));
            let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
            assert!(until.as_mut().poll(&mut cx).is_pending(), "{what}");
            ends.links.send_replace(Some(renewed(&link)));
            assert!(until.as_mut().poll(&mut cx).is_pending(), "renewed: {what}");
            assert!(!gone.load(Ordering::SeqCst), "{what}");
            change(&mut ends);
            assert_eq!(until.as_mut().poll(&mut cx), std::task::Poll::Ready(over));
            drop(until);
            assert!(gone.load(Ordering::SeqCst), "let go: {what}");
        }
    }

    /// The person is back in the same call, and the left join's room says it ended, both seen at once: the old room's end
    /// is no end of the new join.
    #[test]
    fn a_rejoin_counts_before_the_old_rooms_end() {
        let link = media_link([2; 16]);
        let (_links, links) = watch::channel(Some(media_link(link.call_id)));
        let (_room, room) = watch::channel(Some(dilla_media::RoomEnd::Removed));
        let (_closed, closed) = watch::channel(());
        let mut until = Box::pin(until_over(
            closed,
            links,
            &link,
            room,
            std::future::ready(()),
        ));
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        assert_eq!(
            until.as_mut().poll(&mut cx),
            std::task::Poll::Ready(CallOver::Superseded)
        );
    }
}
