package ops_test

import (
	"context"
	"errors"
	"maps"
	"math"
	"regexp"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/store"
)

// What a deletion does with every column that can hold the id of a person or of one of their devices. A new column is
// in none of these lists, and the test below asks its author to decide: is the row deleted with the account, or does it
// stay, and why? docs/deploy tells operators and people what stays.

// deletedColumns: the row goes in the transaction of the deletion. seedLeaver writes at least one row for each, and the
// test counts them before and after.
var deletedColumns = []string{
	"sessions.user_id", "sessions.device_id",
	"password_credentials.user_id", "totp_secrets.user_id", "recovery_codes.user_id", "oidc_identities.user_id",
	"webauthn_users.user_id", "webauthn_credentials.user_id", "webauthn_ceremonies.user_id",
	"login_attempts.user_id", "sign_in_changes.user_id", "sign_in_changes.device_id", "read_state.user_id", "device_cursors.device_id", "slowmode_marks.user_id",
	"user_presence.user_id", "invite_signups.user_id",
	"members.user_id", "channel_overwrites.target_id", "key_packages.device_id", "community_member_timeouts.user_id",
}

// memberColumns: the row belongs to a member row, or to a role of a member, and the database deletes it with that.
var memberColumns = []string{
	"member_roles.user_id", "member_role_grant_sources.user_id", "reaction_role_grant_sources.user_id",
	"bot_join_role_grant_sources.user_id", "community_member_episodes.user_id", "community_afk_away.user_id",
}

// emptiedColumns: the row stays, without what the person wrote in it.
var emptiedColumns = map[string]string{
	"users.id":             "the user name stays taken, so nobody can pass for the person; the profile is emptied",
	"devices.id":           "the groups' clean-up reads when the device was revoked and last seen; its name is emptied",
	"devices.user_id":      "as devices.id",
	"audit_log.about_user": "the audit row stays as the server's record of what was done; whom it was about is emptied",
}

// stays is the columns whose rows stay, by the reason.
var stays = map[string][]string{
	"the other people keep the conversation (a server's rows go with the membership)": {
		"channel_members.user_id",
	},
	"what the person's devices signed must still check": {
		"device_lists.user_id",
	},
	"what the person wrote and stored: messages, files and the encrypted backups": {
		"readable_messages.sender", "readable_messages.uploader_device", "mls_app_messages.uploader_device",
		"message_fingerprints.uploader_user", "message_fingerprints.uploader_device", "blob_refs.uploader_device",
		"community_blob_refs.uploader_user", "community_blob_refs.uploader_device", "backups.user_id", "backups.device_id",
		"community_asset_edits.editor_user", "community_asset_edits.editor_device",
	},
	"a report about a message the person wrote stays, never shown to them, until it is deleted 90 days after it is closed": {
		"reports.author_user",
	},
	"the hourly pass over files deletes the picture of a deleted account": {
		"user_avatar_refs.user_id", "user_avatar_refs.uploader_device",
	},
	"the group needs it until its members have removed the device, and keeps what it did as its history": {
		"mls_members.user_id", "mls_members.device_id", "mls_handshakes.sender_device", "mls_pending_proposals.target_device",
		"mls_welcomes.device_id", "pending_joins.device_id", "fork_reports.reporter_device",
		"mls_groups.target_id", // the new device, for the group that pairs it; a channel or a server for the others
	},
	"who asked for older messages, who answered and when, without any content; finished requests are never deleted": {
		"history_requests.joiner_user", "history_requests.joiner_device", "history_requests.claimant_user",
		"history_requests.claimant_device", "history_claims.claimant_user", "history_claims.claimant_device",
	},
	"a server's record of what was done to a member, which can have a moderator's words about the person; it bars nobody any more, since a deleted account never comes back": {
		"bans.user_id", "voice_moderation.user_id", "voice_moderation_events.target", "manual_warning_actions.target_user_id",
	},
	"a server's or the operator's record of who decided or reported something": {
		"audit_log.actor", "bans.by_user", "blob_tombstones.by_user", "channel_history_policy.by_user",
		"community_member_timeouts.by_user", "community_releases.updated_by", "voice_moderation.by_user",
		"voice_moderation_events.actor", "manual_warning_actions.actor_user_id", "manual_warning_actions.actor_device_id",
		"reports.reporter", "role_panels.author_id", "self_role_policy.approved_by",
		"bot_join_role_policy.approved_by", "bot_installations.approved_by", "bot_channels.marked_by",
		"bot_operations.actor_id", "bot_operations.actor_device",
	},
	"an ordinary invite belongs to its server, as after a kick; one that makes an instance admin is revoked": {
		"invites.created_by",
	},
	"the Bot's record that it gave a role for joining, which nothing needs once the account is deleted": {
		"bot_join_role_grant_receipts.user_id",
	},
	"a server always has an owner: the operator can delete an owner's account, and a deleted server keeps its row": {
		"communities.owner",
	},
	"it is a Bot's account, which ends with its installation and not here": {
		"bot_group_registration_receipts.user_id", "bot_group_registration_receipts.device_id",
		"bot_installations.user_id", "bot_installations.device_id", "bot_keypackage_publication_receipts.user_id",
		"bot_keypackage_publication_receipts.device_id", "bot_send_operations.user_id", "bot_send_operations.device_id",
		"bot_session_bindings.user_id", "bot_session_bindings.device_id",
	},
}

// otherIDs are the names of columns whose ids are never a person's or a device's.
var otherIDs = []string{
	"accepted_attempt_id", "action_id", "attempt_id", "call_id", "channel_id", "claim_id", "community_id",
	"current_attempt_id", "episode_id", "event_id", "external_sender_key_id", "franking_key_id", "group_id", "id",
	"installation_id", "instance_id", "invite_id", "key_id", "operation_id", "parent_id", "predecessor_attempt_id",
	"prev_key_id", "request_id", "role_id", "runtime_id", "scope_id", "send_operation_id", "to_channel_id", "webhook_id",
}

// foreignKey is a column that references another table.
type foreignKey struct{ column, table, onDelete string }

// idCheck is how both engines write that a column holds an id: length(x) = 16, octet_length(x) = 16.
var idCheck = regexp.MustCompile(`length\((\w+)\)\s*=\s*16\b`)

// idColumns are the columns of the database that hold an id by their check, and the foreign keys.
func (h *opsHarness) idColumns(t *testing.T) (columns []string, keys []foreignKey) {
	t.Helper()
	checks := `SELECT name, sql FROM sqlite_master WHERE type = 'table' AND sql IS NOT NULL`
	references := `SELECT m.name || '.' || f."from", f."table", f.on_delete
		FROM sqlite_master m, pragma_foreign_key_list(m.name) f WHERE m.type = 'table'`
	if h.onPostgres(t) {
		checks = `SELECT conrelid::regclass::text, pg_get_constraintdef(oid) FROM pg_constraint WHERE contype = 'c' AND conrelid <> 0`
		references = `SELECT c.conrelid::regclass::text || '.' || a.attname, c.confrelid::regclass::text,
			CASE c.confdeltype WHEN 'c' THEN 'CASCADE' ELSE '' END
			FROM pg_constraint c JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = ANY(c.conkey) WHERE c.contype = 'f'`
	}
	found := map[string]bool{}
	h.each(t, checks, func(row []string) {
		for _, m := range idCheck.FindAllStringSubmatch(row[1], -1) {
			found[row[0]+"."+m[1]] = true
		}
	})
	h.each(t, references, func(row []string) {
		keys = append(keys, foreignKey{row[0], row[1], row[2]})
		if row[1] == "users" || row[1] == "devices" {
			found[row[0]] = true
		}
	})
	return slices.Sorted(maps.Keys(found)), keys
}

func (h *opsHarness) onPostgres(t *testing.T) bool {
	t.Helper()
	var n int
	return h.write.QueryRowContext(t.Context(), `SELECT COUNT(*) FROM sqlite_master`).Scan(&n) != nil
}

// each calls row for each row of a query whose columns are text or bytes.
func (h *opsHarness) each(t *testing.T, query string, row func([]string)) {
	t.Helper()
	rows, err := h.write.QueryContext(t.Context(), query)
	if err != nil {
		t.Fatalf("%s: %v", query, err)
	}
	defer func() { _ = rows.Close() }()
	names, err := rows.Columns()
	if err != nil {
		t.Fatalf("%s: %v", query, err)
	}
	for rows.Next() {
		values, targets := make([][]byte, len(names)), make([]any, len(names))
		for i := range values {
			targets[i] = &values[i]
		}
		if err := rows.Scan(targets...); err != nil {
			t.Fatalf("%s: %v", query, err)
		}
		text := make([]string, len(values))
		for i, v := range values {
			text[i] = string(v)
		}
		row(text)
	}
	if err := rows.Err(); err != nil {
		t.Fatalf("%s: %v", query, err)
	}
}

// held counts, for each of the columns, the rows that hold the person's id or that of one of their devices.
func (l leaver) held(t *testing.T, h *opsHarness, columns []string) map[string]int {
	t.Helper()
	ids := []string{string(l.id[:])}
	for _, d := range l.devices {
		ids = append(ids, string(d[:]))
	}
	n := map[string]int{}
	for _, c := range columns {
		table, column, _ := strings.Cut(c, ".")
		h.each(t, "SELECT "+column+" FROM "+table, func(row []string) {
			if slices.Contains(ids, row[0]) {
				n[c]++
			}
		})
	}
	return n
}

// leaveTraces writes what the instance notes about a person beside what they write.
func (l leaver) leaveTraces(t *testing.T, h *opsHarness) {
	t.Helper()
	ctx, now, channel := t.Context(), h.Clock.Now().Unix(), l.homes[0].channel
	invite := store.InviteRow{ID: id.New(), CodeHash: append(make([]byte, 16), l.id[:]...), MaxUses: 1, Created: now, ExpiresAt: now + 60}
	must := func(what string, err error) {
		t.Helper()
		if err != nil {
			t.Fatalf("%s: %v", what, err)
		}
	}
	for _, ok := range []bool{false, true} {
		must("RecordLoginAttempt", h.Repo.RecordLoginAttempt(ctx, store.LoginAttemptRow{UserID: &l.id, IP: "192.0.2.7", OK: ok, At: now}))
	}
	must("PutReadState", h.Repo.PutReadState(ctx, l.id, channel, 3))
	must("PutSlowmodeMark", h.Repo.PutSlowmodeMark(ctx, channel, l.id, now))
	must("SetPresenceChoice", h.Repo.SetPresenceChoice(ctx, l.id, 2))
	must("CreateInvite", h.Repo.CreateInvite(ctx, invite))
	for grants, by := range map[uint8]byte{0: 1, 1: 2} {
		must("CreateInvite", h.Repo.CreateInvite(ctx, store.InviteRow{
			ID: id.New(), CodeHash: l.inviteHash(by), CreatedBy: &l.id, GrantsAdmin: grants, MaxUses: 5, Created: now, ExpiresAt: now + 30*86400,
		}))
	}
	must("PutInviteSignup", h.Repo.PutInviteSignup(ctx, l.id, invite.ID, now))
	// A timeout outlasts the membership: one where the person is a member, and one where they are not any more.
	for _, c := range []id.ID{l.homes[0].community, l.closed.community} {
		must("PutMemberTimeout", h.Repo.PutMemberTimeout(ctx, store.MemberTimeoutRow{
			CommunityID: c, UserID: l.id, ByUser: l.otherOwner, Created: now, Expires: now + 30*86400,
		}))
	}
	for _, d := range l.devices {
		label := "Leaver's phone"
		_, err := h.Repo.AddSignInChange(ctx, store.SignInChangeRow{UserID: l.id, Kind: store.SignInPasskeyAdded, Name: &label, DeviceID: &d, Passkey: l.id[:], At: now})
		must("AddSignInChange", err)
		must("PutCursor", h.Repo.PutCursor(ctx, d, id.New(), 3, 1, now))
		must("SetDeviceLabel", h.Repo.SetDeviceLabel(ctx, l.id, d, &label))
		must("PutKeyPackages", h.Repo.PutKeyPackages(ctx, d, []store.KeyPackageRow{
			{DeviceID: d, KPRef: d[:], Blob: []byte{1}, Expires: now + 86400, Created: now},
		}))
	}
}

// inviteHash is the code hash of one of the person's own invites: 1 the ordinary one, 2 the one that makes an admin.
func (l leaver) inviteHash(n byte) []byte {
	hash := make([]byte, 32)
	copy(hash, l.id[:])
	hash[31] = n
	return hash
}

// TestAnAdminInviteDoesNotOutliveItsMaker: who took over an admin's account and made one must not come back with it. The
// person's ordinary invite works on, and so does an admin invite by somebody else.
func TestAnAdminInviteDoesNotOutliveItsMaker(t *testing.T) {
	for engine, harness := range map[string]func(*testing.T) *opsHarness{"sqlite": newOpsHarness, "postgres": newPostgresOpsHarness} {
		t.Run(engine, func(t *testing.T) {
			h := harness(t)
			l := seedLeaver(t, h)
			now := h.Clock.Now().Unix()
			others := make([]byte, 32)
			if err := h.Repo.CreateInvite(t.Context(), store.InviteRow{
				ID: id.New(), CodeHash: others, CreatedBy: &l.otherOwner, GrantsAdmin: 1, MaxUses: 5, Created: now, ExpiresAt: now + 60,
			}); err != nil {
				t.Fatalf("CreateInvite: %v", err)
			}
			redeem := func(hash []byte) error {
				_, err := h.Repo.RedeemInvite(t.Context(), hash, now)
				return err
			}
			if err := redeem(l.inviteHash(2)); err != nil {
				t.Fatalf("the admin invite does not work before the deletion: %v", err)
			}
			if _, err := ops.DeleteAccount(t.Context(), h.Repo, l.id, now, ops.DeleteAccountOptions{}); err != nil {
				t.Fatalf("DeleteAccount: %v", err)
			}
			if err := redeem(l.inviteHash(2)); !errors.Is(err, store.ErrExhausted) {
				t.Errorf("the deleted admin's invite = %v, want ErrExhausted", err)
			}
			for whose, hash := range map[string][]byte{"the person's ordinary invite": l.inviteHash(1), "somebody else's admin invite": others} {
				if err := redeem(hash); err != nil {
					t.Errorf("%s stopped working: %v", whose, err)
				}
			}
		})
	}
}

// TestEveryColumnWithAPersonsIDIsDecided is on both engines, whose migrations are written separately. A column is found
// by its check for 16 bytes, which every id has, or by a foreign key to users or devices. It cannot find an id inside a
// text or an encoded value: audit_log.target and the Bot's events have those, and stay as the server's record.
func TestEveryColumnWithAPersonsIDIsDecided(t *testing.T) {
	decided := slices.Concat(deletedColumns, memberColumns, slices.Collect(maps.Keys(emptiedColumns)))
	for _, columns := range stays {
		decided = append(decided, columns...)
	}
	slices.Sort(decided)
	if twice := len(decided) - len(slices.Compact(slices.Clone(decided))); twice != 0 {
		t.Errorf("%d columns are in more than one list", twice)
	}
	for engine, harness := range map[string]func(*testing.T) *opsHarness{"sqlite": newOpsHarness, "postgres": newPostgresOpsHarness} {
		t.Run(engine, func(t *testing.T) {
			h := harness(t)
			columns, keys := h.idColumns(t)
			for _, c := range columns {
				table, column, _ := strings.Cut(c, ".")
				if slices.Contains(otherIDs, column) && c != "users.id" && c != "devices.id" {
					continue
				}
				if !slices.Contains(decided, c) {
					t.Errorf("%s holds an id, and nobody has decided what the deletion of an account does with %s: delete the rows in ops.DeleteAccount, "+
						"or let them stay and write why, in person_columns_test.go", c, table)
				}
			}
			for _, c := range decided {
				if !slices.Contains(columns, c) {
					t.Errorf("%s is decided, and there is no such column", c)
				}
			}
			for _, c := range memberColumns {
				if !slices.Contains(keys, foreignKey{c, "members", "CASCADE"}) && !slices.Contains(keys, foreignKey{c, "member_roles", "CASCADE"}) {
					t.Errorf("%s does not go with the member row", c)
				}
			}

			l := seedLeaver(t, h)
			before := l.held(t, h, deletedColumns)
			for _, c := range deletedColumns {
				if before[c] == 0 {
					t.Errorf("%s: seedLeaver writes no row, so nothing shows that it goes", c)
				}
			}
			if _, err := ops.DeleteAccount(t.Context(), h.Repo, l.id, h.Clock.Now().Unix(), ops.DeleteAccountOptions{}); err != nil {
				t.Fatalf("DeleteAccount: %v", err)
			}
			if after := l.held(t, h, deletedColumns); len(after) != 0 {
				t.Errorf("rows of the deleted account are left: %v", after)
			}
			devices, err := h.Repo.ListDevicesByUser(t.Context(), l.id)
			if err != nil || len(devices) != 2 {
				t.Fatalf("ListDevicesByUser = %d devices, %v; want 2", len(devices), err)
			}
			for _, d := range devices {
				if d.Label != nil || d.LastSeen == 0 {
					t.Errorf("a device is named %v and was last seen at %d, want no name and the time kept", d.Label, d.LastSeen)
				}
			}
		})
	}
}

// TestADeletedAccountDoesNotHoldBackTheRetention: messages are deleted once every device that counts has them. A device
// of the leaver has read less than the others, and one nothing at all.
func TestADeletedAccountDoesNotHoldBackTheRetention(t *testing.T) {
	for engine, harness := range map[string]func(*testing.T) *opsHarness{"sqlite": newOpsHarness, "postgres": newPostgresOpsHarness} {
		t.Run(engine, func(t *testing.T) {
			h := harness(t)
			ctx, now, group := t.Context(), h.Clock.Now().Unix(), id.New()
			gone, goneDevices := seedFactorUserNamed(t, h, "gone")
			other, otherDevices := seedFactorUserNamed(t, h, "other")
			if err := h.Repo.CreateGroup(ctx, store.GroupRow{
				GroupID: group, Binding: []byte{0x80}, TargetID: id.New(), Ciphersuite: 1,
				ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1, Created: now,
			}); err != nil {
				t.Fatalf("CreateGroup: %v", err)
			}
			var members []store.MemberRow
			for i, m := range []struct{ user, device id.ID }{{gone, goneDevices[0]}, {gone, goneDevices[1]}, {other, otherDevices[0]}} {
				members = append(members, store.MemberRow{GroupID: group, LeafIndex: uint32(i), UserID: m.user, DeviceID: m.device, SignatureKey: make([]byte, 32)})
			}
			if err := h.Repo.ReplaceMembers(ctx, group, 1, members); err != nil {
				t.Fatalf("ReplaceMembers: %v", err)
			}
			floor := func() uint64 {
				t.Helper()
				n, err := h.Repo.MinCursor(ctx, group, now-60)
				if err != nil {
					t.Fatalf("MinCursor: %v", err)
				}
				return n
			}
			for device, seq := range map[id.ID]uint64{goneDevices[0]: 3, otherDevices[0]: 9} {
				if err := h.Repo.PutCursor(ctx, device, group, seq, 1, now); err != nil {
					t.Fatalf("PutCursor: %v", err)
				}
			}
			if n := floor(); n != 0 {
				t.Fatalf("the floor is %d before the deletion, want 0: one device has read nothing", n)
			}
			if _, err := ops.DeleteAccount(ctx, h.Repo, gone, now, ops.DeleteAccountOptions{}); err != nil {
				t.Fatalf("DeleteAccount: %v", err)
			}
			if n := floor(); n != 9 {
				t.Errorf("the floor is %d after the deletion, want 9, what the other person has read", n)
			}
		})
	}
}

// TestThePruningOfAttemptsDoesNotWaitForADeletion: both delete rows of login_attempts and of sign_in_changes. If each
// waited for rows the other has, Postgres would end one of them, and it could be the deletion.
func TestThePruningOfAttemptsDoesNotWaitForADeletion(t *testing.T) {
	h := newPostgresOpsHarness(t)
	l := seedLeaver(t, h)
	repo := tracesGoneRepo{h.Repo, func() {
		ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
		defer cancel()
		if n, err := h.Repo.PruneLoginAttempts(ctx, h.Clock.Now().Unix()+1, math.MaxInt64, 10); err != nil || n != 0 {
			t.Errorf("the pruning deleted %d rows (%v), want none: the deletion has them", n, err)
		}
		if n, err := h.Repo.PruneSignInChanges(ctx, h.Clock.Now().Unix()+1); err != nil || n != 0 {
			t.Errorf("the pruning deleted %d changes (%v), want none: the deletion has them", n, err)
		}
	}}
	if _, err := ops.DeleteAccount(t.Context(), repo, l.id, h.Clock.Now().Unix(), ops.DeleteAccountOptions{}); err != nil {
		t.Fatalf("DeleteAccount: %v", err)
	}
}

// tracesGoneRepo runs hook inside the deletion's transaction when the traces are deleted and nothing is committed.
type tracesGoneRepo struct {
	store.Repository
	hook func()
}

func (r tracesGoneRepo) Tx(ctx context.Context, fn func(store.Repository) error) error {
	return r.Repository.Tx(ctx, func(tx store.Repository) error { return fn(tracesGoneRepo{tx, r.hook}) })
}

func (r tracesGoneRepo) DeletePersonalTraces(ctx context.Context, user id.ID) (int64, error) {
	n, err := r.Repository.DeletePersonalTraces(ctx, user)
	r.hook()
	return n, err
}

// TestASignInAttemptDuringTheDeletionIsNotKeptWithThePerson: a wrong code that was sent before the deletion is written
// down when its rows are already gone.
func TestASignInAttemptDuringTheDeletionIsNotKeptWithThePerson(t *testing.T) {
	h := newPostgresOpsHarness(t)
	l := seedLeaver(t, h)
	recorded := make(chan error, 1)
	repo := tracesGoneRepo{h.Repo, func() {
		go func() {
			recorded <- h.Repo.RecordLoginAttempt(t.Context(), store.LoginAttemptRow{UserID: &l.id, IP: "192.0.2.8", At: 1})
		}()
		if !until(t, func() bool { return h.waiting(t) > 0 || len(recorded) > 0 }) {
			t.Error("the attempt neither ended nor waited for the deletion")
		}
	}}
	if _, err := ops.DeleteAccount(t.Context(), repo, l.id, h.Clock.Now().Unix(), ops.DeleteAccountOptions{}); err != nil {
		t.Fatalf("DeleteAccount: %v", err)
	}
	if err := <-recorded; err != nil {
		t.Fatalf("RecordLoginAttempt: %v", err)
	}
	if n := l.held(t, h, []string{"login_attempts.user_id"}); len(n) != 0 {
		t.Errorf("%v after the deletion, want the attempt without the person", n)
	}
}

// TestAChannelRowDuringTheDeletionIsNotKept: who belongs in a channel is worked out before the rows are written, so a
// role change can want a row for somebody whose rows the deletion has just taken.
func TestAChannelRowDuringTheDeletionIsNotKept(t *testing.T) {
	h := newPostgresOpsHarness(t)
	l := seedLeaver(t, h)
	channel := l.homes[0].channel
	written := make(chan error, 1)
	repo := tracesGoneRepo{h.Repo, func() {
		go func() { written <- h.Repo.PutChannelMember(t.Context(), channel, l.id, 1) }()
		if !until(t, func() bool { return h.waiting(t) > 0 || len(written) > 0 }) {
			t.Error("the row was neither written nor waited for the deletion")
		}
	}}
	if _, err := ops.DeleteAccount(t.Context(), repo, l.id, h.Clock.Now().Unix(), ops.DeleteAccountOptions{}); err != nil {
		t.Fatalf("DeleteAccount: %v", err)
	}
	if err := <-written; err != nil {
		t.Fatalf("PutChannelMember: %v", err)
	}
	if members, err := h.Repo.ListChannelMembers(t.Context(), channel); err != nil || len(members) != 0 {
		t.Errorf("the channel lists %d people (%v), want nobody", len(members), err)
	}
}
