package postgres

import (
	"context"
	"database/sql"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
	"github.com/dilla-chat/dilla/internal/store/postgres/pgdb"
)

// community_releases and release_posts (00062_releases.sql; store.Releases).

func (r *Repo) GetCommunityReleases(ctx context.Context, community id.ID) (store.CommunityReleasesRow, error) {
	row, err := r.r.GetCommunityReleases(ctx, pgdb.GetCommunityReleasesParams{CommunityID: community})
	if err != nil {
		return store.CommunityReleasesRow{}, wrap(err)
	}
	return communityReleasesRow(row), nil
}

func (r *Repo) PutCommunityReleases(ctx context.Context, row store.CommunityReleasesRow) error {
	var enabled int64
	if row.Enabled {
		enabled = 1
	}
	return wrap(r.w.PutCommunityReleases(ctx, pgdb.PutCommunityReleasesParams{
		CommunityID: row.CommunityID, Enabled: enabled, ChannelID: row.ChannelID,
		EnabledAt: row.EnabledAt, UpdatedBy: row.UpdatedBy, UpdatedAt: row.UpdatedAt,
	}))
}

func (r *Repo) ListEnabledReleaseCommunities(ctx context.Context) ([]store.CommunityReleasesRow, error) {
	rows, err := r.r.ListEnabledReleaseCommunities(ctx)
	if err != nil {
		return nil, wrap(err)
	}
	out := make([]store.CommunityReleasesRow, 0, len(rows))
	for _, row := range rows {
		out = append(out, communityReleasesRow(row))
	}
	return out, nil
}

func (r *Repo) PutReleasePost(ctx context.Context, row store.ReleasePostRow) (bool, error) {
	var posted sql.NullInt64
	if row.PostedAt != nil {
		posted = sql.NullInt64{Int64: *row.PostedAt, Valid: true}
	}
	n, err := r.w.PutReleasePost(ctx, pgdb.PutReleasePostParams{
		CommunityID: row.CommunityID, ChannelID: row.ChannelID, Tag: row.Tag, Event: int64(row.Event),
		Kind: int64(row.Kind), CreatedAt: row.CreatedAt, PostedAt: posted,
	})
	return n == 1, wrap(err)
}

func (r *Repo) ListPendingReleasePosts(ctx context.Context, community id.ID) ([]store.ReleasePostRow, error) {
	rows, err := r.r.ListPendingReleasePosts(ctx, pgdb.ListPendingReleasePostsParams{CommunityID: community})
	if err != nil {
		return nil, wrap(err)
	}
	out := make([]store.ReleasePostRow, 0, len(rows))
	for _, row := range rows {
		p := store.ReleasePostRow{
			CommunityID: row.CommunityID, ChannelID: row.ChannelID, Tag: row.Tag,
			Event: uint8(row.Event), Kind: uint8(row.Kind), CreatedAt: row.CreatedAt,
		}
		if row.PostedAt.Valid {
			v := row.PostedAt.Int64
			p.PostedAt = &v
		}
		out = append(out, p)
	}
	return out, nil
}

func (r *Repo) MarkReleasePosted(ctx context.Context, community, channel id.ID, tag string, event uint8, at int64) (bool, error) {
	n, err := r.w.MarkReleasePosted(ctx, pgdb.MarkReleasePostedParams{
		PostedAt: sql.NullInt64{Int64: at, Valid: true}, CommunityID: community, ChannelID: channel, Tag: tag, Event: int64(event),
	})
	return n == 1, wrap(err)
}

func (r *Repo) MarkReleaseGivenUp(ctx context.Context, community, channel id.ID, tag string, event uint8, at int64) (bool, error) {
	n, err := r.w.MarkReleaseGivenUp(ctx, pgdb.MarkReleaseGivenUpParams{
		GivenUpAt: sql.NullInt64{Int64: at, Valid: true}, CommunityID: community, ChannelID: channel, Tag: tag, Event: int64(event),
	})
	return n == 1, wrap(err)
}

func (r *Repo) CountGivenUpReleasePosts(ctx context.Context) (int64, error) {
	n, err := r.r.CountGivenUpReleasePosts(ctx)
	return n, wrap(err)
}

func communityReleasesRow(row pgdb.CommunityReleases) store.CommunityReleasesRow {
	return store.CommunityReleasesRow{
		CommunityID: row.CommunityID, Enabled: row.Enabled == 1, ChannelID: row.ChannelID,
		EnabledAt: row.EnabledAt, UpdatedBy: row.UpdatedBy, UpdatedAt: row.UpdatedAt,
	}
}
