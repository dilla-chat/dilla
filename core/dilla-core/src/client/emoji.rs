//! Wire 10: custom server emoji (asset kind 3) in the community's catalog (spec § 4,
//! protocol/04 § Custom emoji).
//!
//! An emoji is community-authored, signed and derived exactly as a sound or the server icon, so it
//! takes their path unchanged: `asset_prepare_emoji` seals it into the asset outbox, then
//! `asset_send_add` and `asset_send_confirm` send it, receivers accept it by receiver rule 2
//! against the kind-3 reference list (`asset_refs_ingest(…, 3, …)`), and
//! `asset_send_remove(…, ASSET_KIND_EMOJI)` removes it. This module only prepares and reads.

use super::assets::{catalog_entries, catalog_entry};
use super::avatars::picture_answer;
use super::error::E_CORE_INPUT;
use super::groups::checked;
use super::{ClientCore, ClientError};
use crate::assets::{
    AAD_EMOJI, ASSET_KIND_EMOJI, AssetMeta, AssetRecord, EmojiMeta, derive_asset_id, seal_picture,
};
use crate::cbor::Encoder;
use rusqlite::params;

impl ClientCore {
    /// Seals an emoji picture of `plain` (its parts back to back, as `meta.picture` places them)
    /// for a random `key` and `nonce` under `AAD_EMOJI`, and keeps its unsigned kind-3 record unsent
    /// in the asset outbox, as `asset_prepare_icon` does the icon's: the caller `PUT`s `stored`
    /// under `blob_id` (`?kind=3`) and confirms it, then sends it with `asset_send_add` and
    /// `asset_send_confirm`, unchanged. Refuses a meta `EmojiMeta::check` refuses (its name, a PNG or
    /// GIF of sides 1 to 128, its parts within `plain`, the ciphertext at most 262 144 bytes) with
    /// `E_CORE_INPUT`. A name the catalog already holds is not refused here: the add dialog does
    /// that (spec § 4), and a race shows the later one with a suffix (`custom_emoji`). Answers
    /// `[asset_id, blob_id, stored]`.
    pub fn asset_prepare_emoji(
        &mut self,
        community: &[u8; 16],
        plain: &[u8],
        meta: &EmojiMeta,
        now_ms: u64,
    ) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        let now = checked("now_ms", now_ms)?;
        meta.check(plain.len() as u64)
            .map_err(|_| ClientError::new(E_CORE_INPUT, "emoji meta"))?;
        let key = self.random_asset::<32>()?;
        let nonce = self.random_asset::<12>()?;
        let stored = seal_picture(AAD_EMOJI, &key, &nonce, plain);
        let blob_id = crate::attachment::blob_id(&stored);
        // Never random: derived from the community and the blob (protocol/04 § Asset envelope).
        let asset_id = derive_asset_id(community, &blob_id);
        let record = AssetRecord {
            asset_id,
            kind: ASSET_KIND_EMOJI,
            blob_id,
            key,
            nonce,
            size: plain.len() as u64,
            meta: AssetMeta::Emoji(meta.clone()),
            uploader_device: own.device_id,
            created_ms: now_ms,
            // Signed by `asset_send_add`, in the community scope.
            sig: [0; 64],
        };
        self.write(|_, u| {
            u.with_conn(|c| {
                c.execute(
                    "INSERT INTO app_asset_outbox(asset_id,community_id,record_cbor,created_at,sent) \
                     VALUES(?1,?2,?3,?4,0)",
                    params![asset_id.as_slice(), community.as_slice(), record.encode(), now],
                )?;
                Ok(())
            })
            .map_err(Into::into)
        })?;
        let mut e = Encoder::new();
        e.array(3).bytes(&asset_id).bytes(&blob_id).bytes(&stored);
        Ok(e.into_vec())
    }

    /// The community's custom emoji: `[[asset_id, name, animated, uploader_user, created_ts,
    /// suffix]]` in reference-list order (`created_ts`, then `blob_id`). `suffix` is 0, or for an
    /// entry whose case-folded name an earlier entry already has, its place among them from 2
    /// (shown `name~2`).
    pub fn custom_emoji(&self, community: &[u8; 16]) -> Result<Vec<u8>, ClientError> {
        let entries = self.read(|c| catalog_entries(c, community))?;
        let emoji: Vec<_> = entries
            .iter()
            .filter_map(|(r, user, ts)| r.meta.emoji().map(|m| (r, m, user, ts)))
            .collect();
        let mut seen: Vec<String> = Vec::with_capacity(emoji.len());
        let mut e = Encoder::new();
        e.array(emoji.len());
        for (record, meta, uploader_user, created_ts) in emoji {
            // Names are ASCII (`emoji_name_ok`): case folding is ASCII lower-casing.
            let key = meta.name.to_ascii_lowercase();
            let earlier = seen.iter().filter(|k| **k == key).count() as u64;
            seen.push(key);
            e.array(6)
                .bytes(&record.asset_id)
                .text(&meta.name)
                .uint(u64::from(meta.picture.animated))
                .bytes(uploader_user)
                .uint(*created_ts)
                .uint(if earlier == 0 { 0 } else { earlier + 1 });
        }
        Ok(e.into_vec())
    }

    /// The catalog's custom emoji `asset_id` of `community`: `[blob_id, key, nonce, size,
    /// meta_cbor]` (`meta_cbor` the six-element picture meta, as `icon_of` answers), or `None`
    /// when the catalog holds no emoji of that id.
    pub fn custom_emoji_of(
        &self,
        community: &[u8; 16],
        asset_id: &[u8; 16],
    ) -> Result<Option<Vec<u8>>, ClientError> {
        let entry = self.read(|c| catalog_entry(c, community, asset_id, ASSET_KIND_EMOJI))?;
        Ok(entry.as_ref().and_then(picture_answer))
    }
}
