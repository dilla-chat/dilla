//! `search`: Task 23's slice of [`super::AppState`]: the palette's newest message search and what it found
//! (`packages/client-core` slice `search`: `{ requestId, hits, cursor }`, hits as `SearchHitView`). The query and the
//! hits stay on this device: the search runs over the store's decrypted rows, and nothing here is sent anywhere.
//! Nothing here holds key material.

use super::{ChannelId, CommunityId, MessageId};

/// One message hit, as the palette lists it (`SearchHitView`). Its Debug gives the snippet's length only (R21).
#[derive(Clone, PartialEq, Eq)]
pub struct SearchHit {
    /// The channel or direct message the message is in.
    pub channel: ChannelId,
    /// `None` for a direct message.
    pub community: Option<CommunityId>,
    pub seq: u64,
    /// At most 160 characters of the message's shown text.
    pub snippet: String,
    /// The sender's name; `None` when the row cannot be read.
    pub author: Option<String>,
    /// Unix seconds the row was received at; `None` when the row cannot be read.
    pub ts: Option<u64>,
    /// The thread the message shows in, when it is a reply.
    pub thread_root: Option<MessageId>,
}

impl SearchHit {
    /// The hit's identity in a list (`<channel>:<seq>`, as the web's `SearchHitView.id`).
    pub fn id(&self) -> String {
        format!("{}:{}", self.channel.hex(), self.seq)
    }
}

impl std::fmt::Debug for SearchHit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchHit")
            .field("channel", &self.channel)
            .field("community", &self.community)
            .field("seq", &self.seq)
            .field("snippet", &super::Redacted(&self.snippet))
            .field("ts", &self.ts)
            .field("thread_root", &self.thread_root)
            .finish_non_exhaustive()
    }
}

/// The newest search: [`Default`] is none yet. Its Debug gives the query's length only: it searches decrypted text.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SearchState {
    /// The newest request's number; an answer for an older one is dropped.
    pub request: u64,
    /// The trimmed query the newest request searches for.
    pub query: String,
    /// The one conversation the newest request searches; `None`: everywhere.
    pub scope: Option<ChannelId>,
    /// The hits of the newest request found so far, newest first whatever the conversation.
    pub hits: Vec<SearchHit>,
    /// The newest request's search has not ended yet.
    pub loading: bool,
    /// It has read a part of the store and goes on: more hits may follow those listed, or the first ones.
    pub going_on: bool,
    /// This device's store could not be read for it: what is listed, if anything, is not all there is.
    pub failed: bool,
}

impl std::fmt::Debug for SearchState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchState")
            .field("request", &self.request)
            .field("query", &super::Redacted(&self.query))
            .field("scope", &self.scope)
            .field("hits", &self.hits)
            .field("loading", &self.loading)
            .field("going_on", &self.going_on)
            .field("failed", &self.failed)
            .finish()
    }
}
