//! `attachments`: Task 12's slice of [`super::AppState`]: the files waiting to be sent per channel (the worker's
//! `tray:<channel>` slices).
//!
//! Nothing here holds key material: a tray entry names its file and its phase only (the worker's `publishTray`), never
//! its descriptor. GIF search results and opened files are not published: the view that asked holds them.

use std::collections::HashMap;

use super::ChannelId;

/// tray.ts `TrayPhase`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayPhase {
    Reading,
    Preparing,
    Uploading,
    Ready,
    Failed,
}

impl TrayPhase {
    /// The phase's name (`data-phase`, the `shell.tray.<phase>` string key).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reading => "reading",
            Self::Preparing => "preparing",
            Self::Uploading => "uploading",
            Self::Ready => "ready",
            Self::Failed => "failed",
        }
    }
}

/// Whether a file is sent without what it said about its making (the place, the device, the time, the texts) around the
/// picture or the sound: what is coded in there is not looked into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cleaning {
    /// It said some of it, which is out of what is sent.
    Cleaned,
    /// It was looked through and said nothing of it.
    Nothing,
    /// Some of it may be in what is sent: a kind that is not looked through (a document, say), a damaged file, or one with
    /// a part that could not be looked into.
    NotCleaned {
        /// It is a picture or a video by its own bytes, whatever its name says.
        picture: bool,
    },
}

/// core-port.ts `TrayItem`: one file waiting to be sent. Its Debug gives the file name's length only (R21: the name is
/// sent end-to-end encrypted with the file).
#[derive(Clone, PartialEq, Eq)]
pub struct TrayItem {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub mime: String,
    /// A renderable image within the cap: it gets a preview card.
    pub image: bool,
    pub phase: TrayPhase,
    /// The failure's code (`E_ATTACHMENT_TOO_LARGE`, a route's code), else empty.
    pub reason: String,
    /// `None` until the file is read.
    pub cleaning: Option<Cleaning>,
}

impl std::fmt::Debug for TrayItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrayItem")
            .field("id", &self.id)
            .field("name", &super::Redacted(&self.name))
            .field("size", &self.size)
            .field("mime", &self.mime)
            .field("image", &self.image)
            .field("phase", &self.phase)
            .field("reason", &self.reason)
            .field("cleaning", &self.cleaning)
            .finish()
    }
}

impl TrayItem {
    /// Whether what the file says of its making may still be in it, and it is one a person expects none of in what they
    /// send: a picture or a video, by its bytes, its name or its type. A failed file is not sent.
    pub fn may_say_where(&self) -> bool {
        let Some(Cleaning::NotCleaned { picture }) = self.cleaning else {
            return false;
        };
        self.phase != TrayPhase::Failed
            && (picture
                || crate::features::attachments::is_picture_or_video(&self.name, &self.mime))
    }
}

/// Task 12's slice.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AttachmentState {
    /// `tray:<channel>`: absent while a channel's tray is empty.
    pub trays: HashMap<ChannelId, Vec<TrayItem>>,
    /// The thumbnails a drawn fixture's cards show, by attachment name and size: set only by the automation build's
    /// fixture (`dilla-desktop/src/fixture/attachments.rs`), where there is no client to open them. Empty otherwise.
    pub fixture_thumbs: HashMap<(String, u64), Vec<u8>>,
    /// The whole pictures of a drawn fixture's images (what its lightbox shows), by attachment name and size: set only
    /// by the same fixture facet. Empty otherwise.
    pub fixture_pictures: HashMap<(String, u64), std::sync::Arc<[u8]>>,
}

impl AttachmentState {
    /// The tray of `channel`, empty when it has none.
    pub fn tray(&self, channel: ChannelId) -> &[TrayItem] {
        self.trays.get(&channel).map_or(&[], Vec::as_slice)
    }
}
