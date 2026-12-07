package store

import (
	"context"

	"github.com/dilla-chat/dilla/internal/id"
)

// The releases channel (00062_releases.sql; docs/superpowers/specs/2026-12-06-releases-channel-design.md).

// Release events: a release was published, or the instance is now running a version.
const (
	ReleaseEventPublished uint8 = 0
	ReleaseEventRunning   uint8 = 1
)

// Release kinds: the server's notes or the desktop app's.
const (
	ReleaseKindServer  uint8 = 0
	ReleaseKindDesktop uint8 = 1
)

// CommunityReleasesRow mirrors community_releases. A nil ChannelID is NULL: no channel chosen yet.
// EnabledAt is when the setting was last turned on, 0 before it ever was.
type CommunityReleasesRow struct {
	CommunityID id.ID
	Enabled     bool
	ChannelID   *id.ID
	EnabledAt   int64
	UpdatedBy   id.ID
	UpdatedAt   int64
}

// ReleasePostRow mirrors release_posts. A nil PostedAt is NULL: the Bot has not confirmed the post. A row the
// Bot gave up (given_up_at) is never pending, so ListPendingReleasePosts never answers one.
type ReleasePostRow struct {
	CommunityID id.ID
	ChannelID   id.ID
	Tag         string
	Event       uint8
	Kind        uint8
	CreatedAt   int64
	PostedAt    *int64
}

// Releases is the releases channel setting per community and its exactly-once posts.
//
// Turning the feature on (P20) is two calls in one Repository.Tx: PutCommunityReleases with Enabled
// and EnabledAt = now, then PutReleasePost of the running version's row (ReleaseEventRunning) with
// PostedAt = now, so the version already running is the baseline and is never announced.
type Releases interface {
	// GetCommunityReleases answers ErrNotFound for a community with no row (the feature is off).
	GetCommunityReleases(ctx context.Context, community id.ID) (CommunityReleasesRow, error)
	// PutCommunityReleases upserts the community's row. An unknown community is refused by the table.
	PutCommunityReleases(ctx context.Context, row CommunityReleasesRow) error
	// ListEnabledReleaseCommunities answers the rows that are enabled and have a channel, by community.
	ListEnabledReleaseCommunities(ctx context.Context) ([]CommunityReleasesRow, error)
	// PutReleasePost inserts the row unless its key (community, channel, tag, event) exists, and
	// reports whether it did. A row with PostedAt set is stored already posted.
	PutReleasePost(ctx context.Context, row ReleasePostRow) (bool, error)
	// ListPendingReleasePosts answers the community's rows with no PostedAt, oldest CreatedAt first.
	ListPendingReleasePosts(ctx context.Context, community id.ID) ([]ReleasePostRow, error)
	// MarkReleasePosted stamps one pending row posted at the unix time at and reports whether it did:
	// false for a row that is already posted or does not exist, so a repeated confirm is harmless.
	MarkReleasePosted(ctx context.Context, community, channel id.ID, tag string, event uint8, at int64) (bool, error)
	// MarkReleaseGivenUp retires one pending row the Bot gave up (it can never be sent) at the unix time at,
	// without stamping it posted, and reports whether it did: false for a row that is posted, already given
	// up or does not exist. The row keeps its key, so it is never queued or handed over again.
	MarkReleaseGivenUp(ctx context.Context, community, channel id.ID, tag string, event uint8, at int64) (bool, error)
	// CountGivenUpReleasePosts answers how many rows, across communities, the Bot gave up (dillad doctor).
	CountGivenUpReleasePosts(ctx context.Context) (int64, error)
}
