package store_test

import (
	"bytes"
	"context"
	"errors"
	"maps"
	"testing"

	"github.com/pressly/goose/v3"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

func TestMemberTimeoutRoundTripAndExpiry(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			cid := seedCommunity(ctx, t, repo)
			user, mod := seedUser(ctx, t, repo).ID, seedUser(ctx, t, repo).ID
			if err := repo.PutMember(ctx, store.MemberOfCommunityRow{CommunityID: cid, UserID: user, Joined: 10}); err != nil {
				t.Fatal(err)
			}
			if _, err := repo.GetMemberTimeout(ctx, cid, user, 100); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("missing timeout = %v, want ErrNotFound", err)
			}
			expires := int64(200)
			row := store.MemberTimeoutRow{CommunityID: cid, UserID: user, ByUser: mod, Created: 100, Expires: expires}
			if err := repo.PutMemberTimeout(ctx, row); err != nil {
				t.Fatal(err)
			}
			got, err := repo.GetMemberTimeout(ctx, cid, user, 199)
			if err != nil || got != row {
				t.Fatalf("active timeout = %+v, %v", got, err)
			}
			if _, err := repo.GetMemberTimeout(ctx, cid, user, expires); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("expired timeout = %v", err)
			}
			if err := repo.DeleteMemberTimeout(ctx, cid, user); err != nil {
				t.Fatal(err)
			}
			if err := repo.DeleteMemberTimeout(ctx, cid, user); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("second delete = %v", err)
			}
		})
	}
}

// A timeout outlasts the membership. It goes with the account, with the community and, once it has ended, with the
// sweep, member or not.
func TestMemberTimeoutOutlastsTheMembership(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			cid, other, mod := seedCommunity(ctx, t, repo), seedCommunity(ctx, t, repo), seedUser(ctx, t, repo).ID
			put := func(community, user id.ID, expires int64) {
				t.Helper()
				if err := repo.PutMemberTimeout(ctx, store.MemberTimeoutRow{CommunityID: community, UserID: user, ByUser: mod, Created: 1, Expires: expires}); err != nil {
					t.Fatal(err)
				}
			}
			held := func(community, user id.ID) bool {
				t.Helper()
				_, err := repo.GetMemberTimeout(ctx, community, user, 1)
				if err != nil && !errors.Is(err, store.ErrNotFound) {
					t.Fatal(err)
				}
				return err == nil
			}
			member, left, deleted := seedUser(ctx, t, repo).ID, seedUser(ctx, t, repo).ID, seedUser(ctx, t, repo).ID
			for _, u := range []id.ID{member, left} {
				if err := repo.PutMember(ctx, store.MemberOfCommunityRow{CommunityID: cid, UserID: u, Joined: 1}); err != nil {
					t.Fatal(err)
				}
			}
			put(cid, member, 100)
			put(cid, left, 200)
			put(cid, deleted, 200)
			put(other, left, 200)
			put(other, deleted, 200)
			if err := repo.DeleteMember(ctx, cid, left); err != nil {
				t.Fatal(err)
			}
			if !held(cid, left) {
				t.Fatal("the timeout went with the membership")
			}

			if err := repo.TombstoneUser(ctx, deleted, 5); err != nil {
				t.Fatal(err)
			}
			if held(cid, deleted) || held(other, deleted) || !held(cid, left) || !held(cid, member) {
				t.Fatal("a deleted account must take its own timeouts and no other")
			}
			if err := repo.SoftDeleteCommunity(ctx, other, 5); err != nil {
				t.Fatal(err)
			}
			if held(other, left) || !held(cid, left) {
				t.Fatal("a deleted community must take its own timeouts and no other")
			}

			for _, sweep := range []struct {
				now          int64
				member, left bool
			}{{99, true, true}, {100, false, true}, {200, false, false}} {
				if err := repo.DeleteEndedMemberTimeouts(ctx, sweep.now); err != nil {
					t.Fatal(err)
				}
				if held(cid, member) != sweep.member || held(cid, left) != sweep.left {
					t.Fatalf("after the sweep at %d: member %v, left %v; want %v and %v", sweep.now, held(cid, member), held(cid, left), sweep.member, sweep.left)
				}
			}
		})
	}
}

// Migration 00073 on a 00072 database that holds timeouts: every row stays, and a membership no longer takes one
// with it. The Down keeps those of members, and drops the others, which its table cannot hold.
func TestMemberTimeoutMigration(t *testing.T) {
	for name, l := range migrationLegs(t) {
		t.Run(name, func(t *testing.T) {
			ctx := context.Background()
			p, err := goose.NewProvider(l.dialect, l.db, l.fs)
			if err != nil {
				t.Fatal(err)
			}
			to := func(version int64) {
				t.Helper()
				var err error
				if version == 73 {
					_, err = p.UpTo(ctx, version)
				} else {
					_, err = p.DownTo(ctx, version)
				}
				if err != nil {
					t.Fatalf("to %d: %v", version, err)
				}
			}
			must := func(q string, args ...any) {
				t.Helper()
				if _, err := l.db.ExecContext(ctx, l.q(q), args...); err != nil {
					t.Fatalf("%s: %v", q, err)
				}
			}
			b := func(v byte, n int) []byte { return bytes.Repeat([]byte{v}, n) }
			mod, stays, leaves, community := b(1, 16), b(2, 16), b(3, 16), b(0x10, 16)
			// ends is when the timeout of each user ends, by the first byte of their id.
			ends := func() map[byte]int64 {
				t.Helper()
				rows, err := l.db.QueryContext(ctx, `SELECT user_id, by_user, created, expires FROM community_member_timeouts`)
				if err != nil {
					t.Fatal(err)
				}
				defer func() { _ = rows.Close() }()
				got := map[byte]int64{}
				for rows.Next() {
					var user, by []byte
					var created, expires int64
					if err := rows.Scan(&user, &by, &created, &expires); err != nil {
						t.Fatal(err)
					}
					if !bytes.Equal(by, mod) || created != 5 {
						t.Fatalf("the row of %x changed: by %x at %d", user, by, created)
					}
					got[user[0]] = expires
				}
				if err := rows.Err(); err != nil {
					t.Fatal(err)
				}
				return got
			}
			wants := func(when string, want map[byte]int64) {
				t.Helper()
				if got := ends(); !maps.Equal(got, want) {
					t.Fatalf("%s: the timeouts are %v, want %v", when, got, want)
				}
			}
			if _, err := p.UpTo(ctx, 72); err != nil {
				t.Fatal(err)
			}
			for _, u := range [][]byte{mod, stays, leaves} {
				must(`INSERT INTO users (id, username, display, kind, umk_pub, ssk_pub, sig_umk_ssk, created) VALUES (?, ?, 'u', 0, ?, ?, ?, 1)`,
					u, string(rune('a'+u[0])), b(0, 32), b(0, 32), b(0, 64))
			}
			must(`INSERT INTO communities (id, owner, name, policy_json, policy_version, created) VALUES (?, ?, 'c', ?, 1, 1)`, community, mod, `{}`)
			for i, u := range [][]byte{stays, leaves} {
				must(`INSERT INTO members (community_id, user_id, joined, nick) VALUES (?, ?, 1, '')`, community, u)
				must(`INSERT INTO community_member_timeouts (community_id, user_id, by_user, created, expires) VALUES (?, ?, ?, 5, ?)`, community, u, mod, 100+i)
			}
			both := map[byte]int64{2: 100, 3: 101}
			to(73)
			wants("up", both)
			must(`DELETE FROM members WHERE user_id = ?`, leaves)
			wants("after a leave", both)
			for _, bad := range []struct {
				why  string
				args []any
			}{
				{"an unknown account", []any{community, b(9, 16), mod, 5, 6}},
				{"an unknown community", []any{b(9, 16), stays, mod, 5, 6}},
				{"an end before its start", []any{community, mod, mod, 5, 5}},
			} {
				if _, err := l.db.ExecContext(ctx, l.q(`INSERT INTO community_member_timeouts (community_id, user_id, by_user, created, expires) VALUES (?, ?, ?, ?, ?)`), bad.args...); err == nil {
					t.Fatalf("a timeout with %s was stored", bad.why)
				}
			}
			to(72)
			wants("down", map[byte]int64{2: 100})
			to(73)
			wants("up again", map[byte]int64{2: 100})
			to(72)
			must(`DELETE FROM members WHERE user_id = ?`, stays)
			wants("a leave after the Down", map[byte]int64{})
		})
	}
}
