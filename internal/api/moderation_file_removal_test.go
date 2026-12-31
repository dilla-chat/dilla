package api_test

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/fxamacker/cbor/v2"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/blob"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// The signed removal of files of a message (protocol/10 § Removing files of a message). The checks it shares with a
// message removal are tested there; these tests hold both routes to them where a mistake would let a file go that must
// stay. Every test runs on SQLite and, when DILLA_TEST_PG names a server, on Postgres.

const fileRemovalText = "dilla moderation file removal v1"

// fileFixture is a removal fixture that records what the file route tells the groups.
type fileFixture struct {
	*prunedFixture
	mu        sync.Mutex
	announced []uint64 // the revisions, in order
	logs      *bytes.Buffer
}

func newFileFixture(t *testing.T, repo store.Repository) *fileFixture {
	t.Helper()
	f := &fileFixture{logs: &bytes.Buffer{}}
	f.prunedFixture = newPrunedFixtureWired(t, repo, func(d *api.Deps) {
		d.FilesRemoved = func(_ id.ID, revision uint64) {
			f.mu.Lock()
			defer f.mu.Unlock()
			f.announced = append(f.announced, revision)
		}
		d.Log = slog.New(slog.NewTextHandler(f.logs, &slog.HandlerOptions{Level: slog.LevelDebug}))
	})
	return f
}

// upload is a new file that dev's upload referenced in channel, confirmed or still pending.
func (f *removalFixture) upload(t *testing.T, channel, dev id.ID, confirmed bool) []byte {
	t.Helper()
	file := make([]byte, 32)
	_, _ = rand.Read(file)
	f.reference(t, file, channel, dev, confirmed)
	return file
}

func (f *removalFixture) reference(t *testing.T, file []byte, channel, dev id.ID, confirmed bool) {
	t.Helper()
	now := f.deps.Clock.Now().Unix()
	if err := f.deps.Repo.Tx(t.Context(), func(tx store.Repository) error {
		if err := tx.PutBlob(t.Context(), store.BlobRow{BlobID: file, Size: 1, StorageRef: "fs:" + hex.EncodeToString(file), Created: now}); err != nil {
			return err
		}
		if err := tx.LockBlob(t.Context(), file); err != nil {
			return err
		}
		if confirmed {
			return tx.PutBlobRef(t.Context(), file, channel, dev, "", now)
		}
		return tx.PutPendingBlobRef(t.Context(), file, channel, dev, "", now)
	}); err != nil {
		t.Fatalf("reference a file: %v", err)
	}
}

// fileProof is a's signed proof under request: the request body. The test's own encoding, not the route's.
func (f *removalFixture) fileProof(t *testing.T, a removalActor, request, group id.ID, seq uint64, files ...[]byte) []byte {
	t.Helper()
	sorted := slices.Clone(files)
	slices.SortFunc(sorted, bytes.Compare)
	proof := mustCBOR(t, []any{uint64(1), request, a.user.ID, a.dev.ID, f.cid, group, seq, sorted,
		uint64(f.deps.Clock.Now().Unix() + 25)})
	return mustCBOR(t, []any{proof, ed25519.Sign(a.key, append([]byte(fileRemovalText), proof...))})
}

func fileRemovalPath(group id.ID) string {
	return "/v1/groups/" + group.String() + "/moderation/file-removals"
}

func (f *removalFixture) postFiles(a removalActor, group id.ID, body []byte) *httptest.ResponseRecorder {
	return doCBORAuth(f.h, http.MethodPost, fileRemovalPath(group), body, a.token)
}

func (f *removalFixture) removeFiles(t *testing.T, a removalActor, group id.ID, seq uint64, files ...[]byte) *httptest.ResponseRecorder {
	t.Helper()
	return f.postFiles(a, group, f.fileProof(t, a, id.New(), group, seq, files...))
}

// acceptedAt fails unless rec took a file removal at revision.
func acceptedAt(t *testing.T, what string, rec *httptest.ResponseRecorder, revision uint64) {
	t.Helper()
	var receipt []any
	if rec.Code != http.StatusOK || cborx.Unmarshal(rec.Body.Bytes(), &receipt) != nil || len(receipt) != 2 || receipt[1] != revision {
		t.Fatalf("%s = %d %x, want 200 at revision %d", what, rec.Code, rec.Body.Bytes(), revision)
	}
}

// referenced fails unless channel's reference to file is there (want) or gone (not want).
func (f *removalFixture) referenced(t *testing.T, what string, channel id.ID, file []byte, want bool) {
	t.Helper()
	_, err := f.deps.Repo.GetBlobRef(t.Context(), file, channel)
	if want && err != nil || !want && !errors.Is(err, store.ErrNotFound) {
		t.Fatalf("%s: the reference reads %v, want there = %v", what, err, want)
	}
}

func (f *removalFixture) fileFeed(t *testing.T, group id.ID) []store.ModerationRemovalRow {
	t.Helper()
	page, err := f.deps.Repo.ListModerationFileRemovals(t.Context(), group, 0, 250)
	if err != nil {
		t.Fatalf("ListModerationFileRemovals: %v", err)
	}
	return page.Rows
}

// collectable is whether nothing references file's bytes any more and they are marked for the sweeper.
func (f *removalFixture) collectable(t *testing.T, file []byte) bool {
	t.Helper()
	rows, err := f.deps.Repo.ListCollectableBlobs(t.Context(), f.deps.Clock.Now().Unix()+1, 1000)
	if err != nil {
		t.Fatalf("ListCollectableBlobs: %v", err)
	}
	return slices.ContainsFunc(rows, func(b store.BlobRow) bool { return bytes.Equal(b.BlobID, file) })
}

// mountBlobs adds the channel blob routes to f's handler.
func mountBlobs(t *testing.T, f *removalFixture) {
	t.Helper()
	bs, err := blob.Open(t.TempDir(), "fs")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = bs.Close() })
	api.NewBlobs(f.deps.Repo, bs, api.NewResolver(f.deps.Repo), config.Default().Blobs, f.deps.Clock, slog.New(slog.DiscardHandler)).
		Register(muxOf(t, f.h).Wrapped(api.SessionRoute(f.deps.Sessions, f.deps.Limiter)))
}

func TestFileRemovalRemovesOnlyTheNamedFiles(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newFileFixture(t, repo)
		f.sent(t, 2, f.author.dev.ID, f.author.user.ID)
		pending := f.upload(t, f.channel, f.author.dev.ID, false)
		confirmed := f.upload(t, f.channel, f.author.dev.ID, true)
		other := f.upload(t, f.channel, f.author.dev.ID, true)
		// The same bytes in another channel keep their reference there, so nothing may collect them.
		elsewhere, _ := f.textChannel(t, "elsewhere")
		f.reference(t, confirmed, elsewhere, f.author.dev.ID, true)
		unknown := bytes.Repeat([]byte{0xEE}, 32)

		body := f.fileProof(t, f.mod, id.New(), f.group, 2, pending, confirmed, unknown)
		acceptedAt(t, "the removal", f.postFiles(f.mod, f.group, body), 1)
		f.referenced(t, "the pending file", f.channel, pending, false)
		f.referenced(t, "the confirmed file", f.channel, confirmed, false)
		f.referenced(t, "the file that was not named", f.channel, other, true)
		f.referenced(t, "the same bytes in another channel", elsewhere, confirmed, true)
		if !f.collectable(t, pending) || f.collectable(t, confirmed) || f.collectable(t, other) {
			t.Fatal("only the bytes that no channel references any more are to be collected")
		}
		// The message stays, and neither the Bot's events nor the message feed say anything.
		if row, err := repo.GetAppMessage(t.Context(), f.group, 2); err != nil || row.DeletedAt != nil || len(row.Blob) == 0 {
			t.Fatalf("the message is %+v, %v; want it intact", row, err)
		}
		if events, notified := f.recorded(t); events != 0 || notified != 0 || f.removals(t) != 0 {
			t.Fatalf("the removal of files recorded %d events, %d deletions and %d message removals", events, notified, f.removals(t))
		}
		if !slices.Equal(f.announced, []uint64{1}) {
			t.Fatalf("the group was told of revisions %v, want 1", f.announced)
		}
		// Every member reads the signed bytes in the feed, with the acceptance time.
		var signed []cbor.RawMessage
		mustUnmarshal(t, body, &signed)
		want := mustCBOR(t, []any{[]any{[]any{uint64(1), signed[0], signed[1], uint64(f.deps.Clock.Now().Unix())}}, uint64(1)})
		if feed := doCBORAuth(f.h, http.MethodGet, fileRemovalPath(f.group), nil, f.author.token); feed.Code != http.StatusOK || !bytes.Equal(feed.Body.Bytes(), want) {
			t.Fatalf("the feed = %d %x, want 200 %x", feed.Code, feed.Body.Bytes(), want)
		}
		// The rest of the message's files can go later: one message, several entries.
		acceptedAt(t, "a second removal from the message", f.removeFiles(t, f.mod, f.group, 2, other), 2)
	})
}

func TestFileRemovalNeedsTheRightInTheChannelAndRank(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newRemovalFixture(t, repo)
		mods := f.role(t, "mods", 5, api.PermManageMessages)
		helpers := f.role(t, "helpers", 4, 0)
		mod, helper := f.member(t, mods), f.member(t, helpers)
		channel, group := f.textChannel(t, "general")
		file := f.upload(t, channel, f.authorDev, true)
		refused := func(what string, a removalActor, seq uint64, status int, code, detail string) {
			t.Helper()
			answers(t, what, f.removeFiles(t, a, group, seq, file), status, code, detail)
			f.referenced(t, what, channel, file, true)
			if rows := f.fileFeed(t, group); len(rows) != 0 {
				t.Fatalf("%s recorded %+v", what, rows)
			}
		}
		refused("a member without the right", helper, 1, http.StatusForbidden, codeForbidden, detailNoManage)
		overwrite(t, repo, channel, overwriteOfARole, mods, 0, api.PermManageMessages)
		refused("a moderator whom the channel denies the right", mod, 1, http.StatusForbidden, codeForbidden, detailNoManage)
		noOverwrite(t, repo, channel, overwriteOfARole, mods)

		// The author of message 2 holds the moderator's own role, of message 3 the server.
		f.message(t, group, 2, f.member(t, mods).dev.ID)
		f.message(t, group, 3, f.owner.dev.ID)
		refused("a message of the moderator's own rank", mod, 2, http.StatusForbidden, codeForbidden, detailRemovalRank)
		refused("the owner's message", mod, 3, http.StatusForbidden, codeForbidden, detailRemovalRank)
		refused("a message that is not there", mod, 99, http.StatusNotFound, codeNotFound, detailNoSuchObject)

		// Without the view, the answer of a group that does not exist, whatever else is wrong.
		overwrite(t, repo, channel, overwriteOfAMember, mod.user.ID, 0, api.PermViewChannel)
		unknown := id.New()
		missing := f.removeFiles(t, mod, unknown, 1, file)
		answers(t, "an unknown group", missing, http.StatusNotFound, codeNotFound, detailNoSuchObject)
		for what, got := range map[string]*httptest.ResponseRecorder{
			"a valid removal":      f.removeFiles(t, mod, group, 1, file),
			"a proof of elsewhere": f.postFiles(mod, group, f.fileProof(t, mod, id.New(), unknown, 1, file)),
			"a bad signature":      f.postFiles(mod, group, badSignatureOf(f.fileProof(t, mod, id.New(), group, 1, file))),
		} {
			if got.Code != missing.Code || !bytes.Equal(got.Body.Bytes(), missing.Body.Bytes()) {
				t.Fatalf("%s in a hidden channel = %d %x, want the unknown group's %d %x", what, got.Code, got.Body.Bytes(), missing.Code, missing.Body.Bytes())
			}
		}
		noOverwrite(t, repo, channel, overwriteOfAMember, mod.user.ID)

		// The channel's allow grants it, and the owner always holds it.
		overwrite(t, repo, channel, overwriteOfARole, helpers, api.PermManageMessages, 0)
		acceptedAt(t, "a member whom the channel allows it", f.removeFiles(t, helper, group, 1, file), 1)
		acceptedAt(t, "the owner", f.removeFiles(t, f.owner, group, 1, f.upload(t, channel, f.authorDev, true)), 2)
	})
}

const (
	codeNotUploader    = "E_NOT_UPLOADER"
	detailAnothersFile = "somebody else uploaded this file"
)

// Whoever reads a file's id in a channel can post a message that names it, and the instance cannot read messages. So a
// removal takes only what the message's own author uploaded, by the instance's record of both; another's file is passed
// over, whatever their rank.
func TestFileRemovalLeavesAnothersFile(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newFileFixture(t, repo)
		mods := f.role(t, "mods", 5, api.PermManageMessages)
		mod := f.member(t, mods)
		admin := f.member(t, f.role(t, "admins", 9, api.PermAdministrator))
		low := f.member(t, f.role(t, "regulars", 1, 0))
		left := f.member(t, f.role(t, "guests", 1, 0))
		if err := repo.DeleteMember(t.Context(), f.cid, left.user.ID); err != nil {
			t.Fatalf("DeleteMember: %v", err)
		}
		channel, group := f.textChannel(t, "general")
		unknown, revision := bytes.Repeat([]byte{0xEE}, 32), uint64(0)
		for _, c := range []struct {
			what     string
			uploader id.ID
		}{
			{"another lower member", low.dev.ID},
			{"a superior", admin.dev.ID},
			{"the owner", f.owner.dev.ID},
			{"a moderator of the same rank", f.member(t, mods).dev.ID},
			{"the moderator", mod.dev.ID},
			{"somebody who left", left.dev.ID},
			{"a device the instance has no record of", id.New()},
		} {
			f.deps.Clock.(*clock.Fake).Advance(10 * time.Second) // the rate of a session's writes
			theirs := [][]byte{f.upload(t, channel, c.uploader, true), f.upload(t, channel, c.uploader, false)}
			stay := func(when string) {
				t.Helper()
				for _, file := range theirs {
					f.referenced(t, when+", a file of "+c.what, channel, file, true)
					if f.collectable(t, file) {
						t.Fatalf("%s, a file of %s is marked for the sweeper", when, c.what)
					}
				}
			}
			for _, named := range [][][]byte{theirs[:1], theirs, append(slices.Clone(theirs), unknown)} {
				answers(t, "only files of "+c.what, f.removeFiles(t, mod, group, 1, named...), http.StatusForbidden, codeNotUploader, detailAnothersFile)
			}
			stay("alone")
			if rows := f.fileFeed(t, group); len(rows) != int(revision) || len(f.announced) != int(revision) {
				t.Fatalf("a refusal for a file of %s recorded %d entries and announced %v", c.what, len(rows), f.announced)
			}
			// Beside files of the author's, so that some come before it and some after it.
			own := [][]byte{f.upload(t, channel, f.authorDev, true), f.upload(t, channel, f.authorDev, false), f.upload(t, channel, f.authorDev, true)}
			revision++
			acceptedAt(t, "files of the author's and of "+c.what, f.removeFiles(t, mod, group, 1, append(slices.Clone(own), theirs...)...), revision)
			for _, file := range own {
				f.referenced(t, "the author's own beside a file of "+c.what, channel, file, false)
			}
			stay("beside the author's own")
		}
	})
}

// The author is a person: what any device of theirs uploaded is theirs, and one file goes with either of the messages
// that name it.
func TestFileRemovalTakesTheAuthorsFileFromAnyOfTheirDevices(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newRemovalFixture(t, repo)
		mod := f.member(t, f.role(t, "mods", 5, api.PermManageMessages))
		author := f.member(t, f.role(t, "regulars", 1, 0))
		channel, group := f.textChannel(t, "general")
		other, _ := seedDeviceOf(t, f.deps, author.user.ID)
		phone := other.ID
		f.message(t, group, 2, author.dev.ID)
		f.message(t, group, 3, phone)
		for seq, by := range map[uint64]id.ID{2: phone, 3: author.dev.ID} {
			file := f.upload(t, channel, by, true)
			if rec := f.removeFiles(t, mod, group, seq, file); rec.Code != http.StatusOK {
				t.Fatalf("a file from the author's other device = %d %x", rec.Code, rec.Body.Bytes())
			}
			f.referenced(t, "a file from the author's other device", channel, file, false)
			answers(t, "the same file by the other message", f.removeFiles(t, mod, group, 5-seq, file), http.StatusNotFound, codeNotFound, detailNoSuchObject)
		}
	})
}

// An account that was deleted keeps its member row and its roles. It stands below everybody all the same, as the author
// of the message, for both kinds of removal; what it uploaded is still its own.
func TestARemovalRanksADeletedAccountBelowEverybody(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newRemovalFixture(t, repo)
		mod := f.member(t, f.role(t, "mods", 5, api.PermManageMessages))
		admin := f.member(t, f.role(t, "admins", 9, api.PermAdministrator))
		channel, group := f.textChannel(t, "general")
		f.message(t, group, 2, admin.dev.ID)
		file := f.upload(t, channel, admin.dev.ID, true)
		answers(t, "a file in an administrator's message", f.removeFiles(t, mod, group, 2, file), http.StatusForbidden, codeForbidden, detailRemovalRank)
		answers(t, "an administrator's message", f.remove(t, mod, group, 2), http.StatusForbidden, codeForbidden, detailRemovalRank)

		if err := repo.TombstoneUser(t.Context(), admin.user.ID, f.deps.Clock.Now().Unix()); err != nil {
			t.Fatalf("TombstoneUser: %v", err)
		}
		if _, err := repo.GetMember(t.Context(), f.cid, admin.user.ID); err != nil {
			t.Fatalf("the deleted account has no member row (%v), so this test shows nothing", err)
		}
		answers(t, "a deleted administrator's file in another's message", f.removeFiles(t, mod, group, 1, file), http.StatusForbidden, codeNotUploader, detailAnothersFile)
		acceptedAt(t, "a file in a deleted administrator's message", f.removeFiles(t, mod, group, 2, file), 1)
		f.removed(t, "a deleted administrator's message", f.remove(t, mod, group, 2), group, 2)
	})
}

func TestFileRemovalWorksAfterTheMessageIsRemoved(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newFileFixture(t, repo)
		revision := uint64(0)
		remove := func(what string, seq uint64) {
			t.Helper()
			revision++
			acceptedAt(t, what, f.removeFiles(t, f.mod, f.group, seq, f.upload(t, f.channel, f.author.dev.ID, true)), revision)
		}
		for seq := uint64(2); seq <= 4; seq++ {
			f.sent(t, seq, f.author.dev.ID, f.author.user.ID)
		}
		f.removed(t, "the message removal", f.remove(t, f.mod, f.group, 2), f.group, 2)
		remove("a message a moderator removed", 2)
		if rec := f.delete(t, f.author, 3); rec.Code != http.StatusNoContent {
			t.Fatalf("the author's delete = %d %x", rec.Code, rec.Body.Bytes())
		}
		remove("a message its author deleted", 3)
		f.prune(t, 4)
		remove("a removed message, pruned", 2)
		remove("a deleted message, pruned", 3)
		remove("a pruned message", 4)
		// The rank still counts there, and a sequence the instance knows nothing of is no message.
		if err := repo.PutMemberRole(t.Context(), f.cid, f.author.user.ID, f.role(t, "peers", 5, 0)); err != nil {
			t.Fatalf("PutMemberRole: %v", err)
		}
		file := f.upload(t, f.channel, f.author.dev.ID, true)
		answers(t, "a pruned message of the moderator's own rank", f.removeFiles(t, f.mod, f.group, 2, file), http.StatusForbidden, codeForbidden, detailRemovalRank)
		answers(t, "a message with no row left", f.removeFiles(t, f.mod, f.group, 77, file), http.StatusNotFound, codeNotFound, detailNoSuchObject)
	})
}

func TestFileRemovalOfFilesAlreadyGoneIs404(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newFileFixture(t, repo)
		elsewhere, _ := f.textChannel(t, "elsewhere")
		gone, other := f.upload(t, f.channel, f.authorDev, true), f.upload(t, elsewhere, f.authorDev, true)
		if err := repo.DeleteBlobRef(t.Context(), gone, f.channel); err != nil {
			t.Fatalf("DeleteBlobRef: %v", err)
		}
		answers(t, "files the channel does not reference", f.removeFiles(t, f.mod, f.group, 1, gone, other, bytes.Repeat([]byte{7}, 32)),
			http.StatusNotFound, codeNotFound, detailNoSuchObject)
		f.referenced(t, "a file of another channel", elsewhere, other, true)
		if len(f.fileFeed(t, f.group)) != 0 || len(f.announced) != 0 {
			t.Fatalf("nothing was removed, but the feed has %d entries and %v was announced", len(f.fileFeed(t, f.group)), f.announced)
		}
		acceptedAt(t, "the next removal", f.removeFiles(t, f.mod, f.group, 1, f.upload(t, f.channel, f.authorDev, true)), 1)
	})
}

func TestFileRemovalReplayAnswersTheSameRevision(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newFileFixture(t, repo)
		request, file, second := id.New(), f.upload(t, f.channel, f.authorDev, true), f.upload(t, f.channel, f.authorDev, true)
		body := f.fileProof(t, f.mod, request, f.group, 1, file)
		lookup := func() *httptest.ResponseRecorder {
			return doCBORAuth(f.h, http.MethodPost, fileRemovalPath(f.group)+"?receipt_only=1", body, f.mod.token)
		}
		answers(t, "a receipt lookup before the removal", lookup(), http.StatusNotFound, codeNotFound, "moderation receipt not found")
		f.referenced(t, "a receipt lookup", f.channel, file, true)
		first := f.postFiles(f.mod, f.group, body)
		acceptedAt(t, "the removal", first, 1)
		acceptedAt(t, "a later removal", f.removeFiles(t, f.mod, f.group, 1, f.upload(t, f.channel, f.authorDev, true)), 2)

		// Somebody uploads the same bytes again: a replay is an answer about the past, and does not take them. Nor does the
		// proof's expiry or the moderator's lost right change it.
		f.reference(t, file, f.channel, f.author.dev.ID, true)
		f.deps.Clock.(*clock.Fake).Advance(time.Minute)
		overwrite(t, repo, f.channel, overwriteOfAMember, f.mod.user.ID, 0, api.PermManageMessages)
		for what, again := range map[string]*httptest.ResponseRecorder{"a replay": f.postFiles(f.mod, f.group, body), "a receipt lookup": lookup()} {
			if again.Code != http.StatusOK || !bytes.Equal(again.Body.Bytes(), first.Body.Bytes()) {
				t.Fatalf("%s = %d %x, want the first answer %x", what, again.Code, again.Body.Bytes(), first.Body.Bytes())
			}
		}
		f.referenced(t, "a replay", f.channel, file, true)
		if !slices.Equal(f.announced, []uint64{1, 2}) {
			t.Fatalf("the group was told of revisions %v, want each once", f.announced)
		}
		noOverwrite(t, repo, f.channel, overwriteOfAMember, f.mod.user.ID)

		// The id used again with other content, in this group and in another one.
		answers(t, "the id with another file", f.postFiles(f.mod, f.group, f.fileProof(t, f.mod, request, f.group, 1, second)),
			http.StatusConflict, "E_COMMIT_CONFLICT", "request id was already used for another removal")
		otherChannel, otherGroup := f.textChannel(t, "other")
		third := f.upload(t, otherChannel, f.authorDev, true)
		answers(t, "the id in another group", f.postFiles(f.mod, otherGroup, f.fileProof(t, f.mod, request, otherGroup, 1, third)),
			http.StatusConflict, "E_COMMIT_CONFLICT", "request id was already used for another removal")
		f.referenced(t, "the id with another file", f.channel, second, true)
		f.referenced(t, "the id in another group", otherChannel, third, true)

		// The ids of the two kinds live apart.
		message := f.proofOf(t, f.mod, f.group, 1)
		if rec := doCBORAuth(f.h, http.MethodPost, removalPath(f.group), message, f.mod.token); rec.Code != http.StatusOK {
			t.Fatalf("the message removal = %d %x", rec.Code, rec.Body.Bytes())
		}
		page, err := repo.ListModerationRemovals(t.Context(), f.group, 0, 10)
		if err != nil || len(page.Rows) != 1 {
			t.Fatalf("the message feed = %+v, %v", page, err)
		}
		acceptedAt(t, "a message removal's id", f.postFiles(f.mod, f.group, f.fileProof(t, f.mod, page.Rows[0].RequestID, f.group, 1, second)), 3)
	})
}

// unseenReceipt hides a file removal's receipt from every read outside a transaction, as if the removal had been
// accepted right after that read.
type unseenReceipt struct{ store.Repository }

func (unseenReceipt) GetModerationFileRemoval(context.Context, id.ID, id.ID) (store.ModerationRemovalRow, error) {
	return store.ModerationRemovalRow{}, store.ErrNotFound
}

// The same request twice at once: the second finds the first one's receipt only inside its transaction. It answers it,
// removes nothing and tells nobody again.
func TestFileRemovalSentTwiceAtOnceIsAcceptedOnce(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newFileFixture(t, unseenReceipt{repo})
		file := f.upload(t, f.channel, f.authorDev, true)
		request := id.New()
		body := f.fileProof(t, f.mod, request, f.group, 1, file)
		first := f.postFiles(f.mod, f.group, body)
		acceptedAt(t, "the removal", first, 1)
		f.reference(t, file, f.channel, f.author.dev.ID, true)
		if again := f.postFiles(f.mod, f.group, body); again.Code != http.StatusOK || !bytes.Equal(again.Body.Bytes(), first.Body.Bytes()) {
			t.Fatalf("the second request = %d %x, want the first answer %x", again.Code, again.Body.Bytes(), first.Body.Bytes())
		}
		f.referenced(t, "the second request", f.channel, file, true)
		if rows := f.fileFeed(t, f.group); len(rows) != 1 || !slices.Equal(f.announced, []uint64{1}) {
			t.Fatalf("the feed has %d entries and %v was announced, want one of each", len(rows), f.announced)
		}
		answers(t, "the id with another file", f.postFiles(f.mod, f.group, f.fileProof(t, f.mod, request, f.group, 1, bytes.Repeat([]byte{1}, 32))),
			http.StatusConflict, "E_COMMIT_CONFLICT", "request id was already used for another removal")
	})
}

// The last two references to the same bytes go at the same time, one of them by a removal. Whichever is second must
// see that the other is gone, or nothing would ever delete the bytes: the removal waits for the blob.
func TestFileRemovalWaitsForTheBlob(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newRemovalFixture(t, repo)
		mod := f.member(t, f.role(t, "mods", 5, api.PermManageMessages))
		channel, group := f.textChannel(t, "general")
		elsewhere, _ := f.textChannel(t, "elsewhere")
		file := f.upload(t, channel, f.authorDev, true)
		f.reference(t, file, elsewhere, f.authorDev, true)
		body := f.fileProof(t, mod, id.New(), group, 1, file)
		answered := make(chan *httptest.ResponseRecorder, 1)
		var early *httptest.ResponseRecorder
		if err := repo.Tx(t.Context(), func(tx store.Repository) error {
			if err := errors.Join(tx.LockBlob(t.Context(), file), tx.DeleteBlobRef(t.Context(), file, elsewhere),
				tx.MarkBlobUnreferenced(t.Context(), file, 1)); err != nil {
				return err
			}
			go func() { answered <- f.postFiles(mod, group, body) }()
			select {
			case early = <-answered:
			case <-time.After(500 * time.Millisecond):
			}
			return nil
		}); err != nil {
			t.Fatalf("the other delete: %v", err)
		}
		if early != nil {
			t.Fatalf("the removal answered %d while the blob was locked", early.Code)
		}
		acceptedAt(t, "the removal", <-answered, 1)
		if !f.collectable(t, file) {
			t.Fatal("no reference is left, but the bytes are not marked for the sweeper")
		}
	})
}

// Two moderators and the author reach for the same files at once: every file goes, each feed entry removed at least one
// file, and the revisions have no gap.
func TestFileRemovalsAndTheAuthorsDeleteRace(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newRemovalFixture(t, repo)
		mod := f.member(t, f.role(t, "mods", 5, api.PermManageMessages))
		author := f.account(t)
		f.join(t, author)
		mountBlobs(t, f)
		channel, group := f.textChannel(t, "general")
		f.message(t, group, 2, author.dev.ID)
		for range 4 {
			f.deps.Clock.(*clock.Fake).Advance(time.Minute) // a full allowance for the rate limits
			files := make([][]byte, 6)
			for i := range files {
				files[i] = f.upload(t, channel, author.dev.ID, true)
			}
			before := len(f.fileFeed(t, group))
			bodies := [][]byte{
				f.fileProof(t, mod, id.New(), group, 2, files...),
				f.fileProof(t, mod, id.New(), group, 2, files[0], files[5]),
				f.fileProof(t, f.owner, id.New(), group, 2, files[3], files[1], files[4]),
			}
			actors := []removalActor{mod, mod, f.owner}
			removals, deletes := make([]*httptest.ResponseRecorder, len(bodies)), make([]*httptest.ResponseRecorder, len(files))
			var wg sync.WaitGroup
			for i := range bodies {
				wg.Go(func() { removals[i] = f.postFiles(actors[i], group, bodies[i]) })
			}
			for i, file := range files {
				wg.Go(func() {
					deletes[i] = doCBORAuth(f.h, http.MethodDelete, blobURL(channel, file), nil, author.token)
				})
			}
			wg.Wait()
			taken := 0
			for _, rec := range removals {
				if rec.Code == http.StatusOK {
					taken++
					continue
				}
				answers(t, "a removal that came too late", rec, http.StatusNotFound, codeNotFound, detailNoSuchObject)
			}
			for _, rec := range deletes {
				if rec.Code != http.StatusNoContent {
					t.Fatalf("the author's delete = %d %x, want 204", rec.Code, rec.Body.Bytes())
				}
			}
			for _, file := range files {
				f.referenced(t, "after the race", channel, file, false)
				if !f.collectable(t, file) {
					t.Fatal("a file without a reference is not marked for the sweeper")
				}
			}
			rows := f.fileFeed(t, group)
			if len(rows) != before+taken {
				t.Fatalf("%d removals were taken and %d entries added", taken, len(rows)-before)
			}
			for i, row := range rows {
				if row.Revision != uint64(i)+1 {
					t.Fatalf("entry %d has revision %d", i, row.Revision)
				}
			}
		}
	})
}

// An older client reads the message feed: a removal of files changes no byte of it.
func TestMessageRemovalFeedUnchanged(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newFileFixture(t, repo)
		f.message(t, f.group, 2, f.authorDev)
		f.removed(t, "the message removal", f.remove(t, f.mod, f.group, 1), f.group, 1)
		read := func() string {
			rec := doCBORAuth(f.h, http.MethodGet, removalPath(f.group), nil, f.author.token)
			if rec.Code != http.StatusOK {
				t.Fatalf("the message feed = %d %x", rec.Code, rec.Body.Bytes())
			}
			return rec.Body.String()
		}
		before := read()
		acceptedAt(t, "the removal of a file", f.removeFiles(t, f.mod, f.group, 1, f.upload(t, f.channel, f.authorDev, true)), 1)
		if after := read(); after != before {
			t.Fatalf("the message feed was %x and is %x", before, after)
		}
		rec := f.remove(t, f.mod, f.group, 2)
		acceptedAt(t, "the next message removal", rec, 2)
	})
}

func TestFileRemovalFeedPagesAndIsForMembers(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newFileFixture(t, repo)
		if err := repo.Tx(t.Context(), func(tx store.Repository) error {
			for range 251 {
				if _, err := tx.AcceptModerationFileRemoval(t.Context(), store.ModerationRemovalRow{RequestID: id.New(), ActionID: id.New(),
					CommunityID: f.cid, GroupID: f.group, TargetSequence: 1, Proof: bytes.Repeat([]byte{1}, 446), Signature: make([]byte, 64), AcceptedAt: 1}); err != nil {
					return err
				}
			}
			return nil
		}); err != nil {
			t.Fatalf("fill the feed: %v", err)
		}
		get := func(a removalActor, query string) *httptest.ResponseRecorder {
			return doCBORAuth(f.h, http.MethodGet, fileRemovalPath(f.group)+query, nil, a.token)
		}
		for _, c := range []struct {
			query      string
			rows, next uint64
		}{{"", 100, 100}, {"?after=100", 100, 200}, {"?after=200", 51, 251}, {"?limit=250", 250, 250}, {"?after=250&limit=250", 1, 251}, {"?after=251", 0, 251}, {"?after=900&limit=1", 0, 900}} {
			rec := get(f.author, c.query)
			var page []cbor.RawMessage
			var rows []cbor.RawMessage
			var next uint64
			if rec.Code != http.StatusOK || cborx.Unmarshal(rec.Body.Bytes(), &page) != nil || len(page) != 2 ||
				cborx.Unmarshal(page[0], &rows) != nil || cborx.Unmarshal(page[1], &next) != nil || uint64(len(rows)) != c.rows || next != c.next {
				t.Fatalf("the feed%s = %d with %d rows up to %d, want %d rows up to %d", c.query, rec.Code, len(rows), next, c.rows, c.next)
			}
		}
		for _, query := range []string{"?limit=0", "?limit=251", "?limit=x", "?after=-1", "?after=9223372036854775808", "?other=1", "?limit=1&limit=2"} {
			if rec := get(f.author, query); rec.Code != http.StatusBadRequest || errorCode(t, rec) != codeInvalidRequest {
				t.Fatalf("the feed%s = %d %x, want 400", query, rec.Code, rec.Body.Bytes())
			}
		}
		// The owner's device holds no leaf in the group.
		answers(t, "the feed for a device outside the group", get(f.owner, ""), http.StatusNotFound, codeNotFound, detailNoSuchObject)
	})
}

// Whoever uploads a file chooses the route, and a message can name one that was stored as a part of a history bundle.
// It goes by the same rule as any other: in its uploader's own message a moderator can remove it, and naming a part of
// somebody else's bundle does not end their sharing.
func TestFileRemovalTakesAFileUploadedAsAHistoryPart(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newRemovalFixture(t, repo)
		mods := f.role(t, "mods", 5, api.PermManageMessages)
		mod, sender := f.member(t, mods), f.member(t, mods)
		above := f.member(t, f.role(t, "head mods", 9, api.PermManageMessages))
		channel, group := f.textChannel(t, "general")
		f.message(t, group, 2, sender.dev.ID)
		now, file := f.deps.Clock.Now().Unix(), bytes.Repeat([]byte{0xa1}, 32)
		if err := repo.Tx(t.Context(), func(tx store.Repository) error {
			if err := tx.PutBlob(t.Context(), store.BlobRow{BlobID: file, Size: 1, StorageRef: "fs:a1", Created: now}); err != nil {
				return err
			}
			_, err := tx.PutHistoryBlobRef(t.Context(), file, channel, sender.dev.ID, now, now+3600)
			return err
		}); err != nil {
			t.Fatalf("store the file as a history part: %v", err)
		}
		if part, err := repo.GetBlobRefHistoryExpires(t.Context(), file, channel); err != nil || part == nil {
			t.Fatalf("the file is no history part (%v, %v), so this test shows nothing", part, err)
		}
		// Message 2 is the sender's own; message 1 is a lower member's.
		answers(t, "a moderator of the sender's rank", f.removeFiles(t, mod, group, 2, file), http.StatusForbidden, codeForbidden, detailRemovalRank)
		for _, a := range []removalActor{mod, above} {
			answers(t, "a part named in another's message", f.removeFiles(t, a, group, 1, file), http.StatusForbidden, codeNotUploader, detailAnothersFile)
		}
		f.referenced(t, "after the refusals", channel, file, true)
		acceptedAt(t, "a moderator above the sender", f.removeFiles(t, above, group, 2, file), 1)
		f.referenced(t, "after the removal", channel, file, false)
		if !f.collectable(t, file) {
			t.Fatal("the bytes are not marked for the sweeper")
		}
	})
}

// The files are looked at after every other check, the device list included, and a store that fails says nothing about
// the caller. Neither changes anything.
func TestFileRemovalChecksTheFilesLast(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		fault := &storeFault{}
		f := newRemovalFixture(t, faultyStore{repo, fault})
		mod := f.member(t, f.role(t, "mods", 5, api.PermManageMessages))
		channel, group := f.textChannel(t, "general")
		uploader := f.account(t)
		f.join(t, uploader)
		f.message(t, group, 2, uploader.dev.ID)
		file, owners := f.upload(t, channel, uploader.dev.ID, true), f.upload(t, channel, f.owner.dev.ID, true)
		*fault = storeFault{read: "device", of: f.owner.dev.ID}
		rec := f.removeFiles(t, mod, group, 2, file, owners)
		*fault = storeFault{}
		if rec.Code != http.StatusInternalServerError || strings.Contains(rec.Body.String(), errStoreFault.Error()) {
			t.Fatalf("a removal while an uploader's device cannot be read = %d %x, want 500 without the cause", rec.Code, rec.Body.Bytes())
		}
		f.referenced(t, "after the failure", channel, file, true)
		publishList(t, f.deps, mod.user.ID, listEntryOf(mod.dev, f.deps.Clock.Now().Unix()+1, nil))
		for what, named := range map[string][]byte{"a removable file": file, "a file of the owner's": owners, "a file that is not there": bytes.Repeat([]byte{9}, 32)} {
			answers(t, what+" named by a device its list does not vouch for", f.removeFiles(t, mod, group, 2, named),
				http.StatusBadRequest, codeInvalidRequest, detailSignerTime)
		}
		f.referenced(t, "after the refusals", channel, file, true)
		if rows := f.fileFeed(t, group); len(rows) != 0 {
			t.Fatalf("the refusals recorded %+v", rows)
		}
	})
}

// Nothing the route logs names a person, a device, a group, a request or a file, whether it accepts, refuses or fails.
func TestFileRemovalLogsNoIDs(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		fault := &storeFault{}
		f := newFileFixture(t, faultyStore{repo, fault})
		file, owners := f.upload(t, f.channel, f.authorDev, true), f.upload(t, f.channel, f.owner.dev.ID, true)
		*fault = storeFault{read: "device list", of: f.mod.user.ID}
		if rec := f.removeFiles(t, f.mod, f.group, 1, file); rec.Code != http.StatusInternalServerError {
			t.Fatalf("a removal while the list cannot be read = %d %x, want 500", rec.Code, rec.Body.Bytes())
		}
		*fault = storeFault{}
		answers(t, "the owner's file", f.removeFiles(t, f.mod, f.group, 1, owners), http.StatusForbidden, codeNotUploader, detailAnothersFile)
		request := id.New()
		acceptedAt(t, "the removal", f.postFiles(f.mod, f.group, f.fileProof(t, f.mod, request, f.group, 1, file)), 1)
		if !strings.Contains(f.logs.String(), errStoreFault.Error()) {
			t.Fatalf("the failure was not logged, so this test shows nothing: %q", f.logs)
		}
		logged := strings.ToLower(f.logs.String())
		for what, secret := range map[string]string{"the file": hex.EncodeToString(file), "the owner's file": hex.EncodeToString(owners),
			"the request": request.String(), "the group": f.group.String(), "the channel": f.channel.String(), "the server": f.cid.String(),
			"the moderator": f.mod.user.ID.String(), "the moderator's device": f.mod.dev.ID.String(), "the moderator's name": f.mod.user.Username,
			"the uploader's device": f.authorDev.String()} {
			if strings.Contains(logged, strings.ToLower(secret)) {
				t.Fatalf("the log names %s: %s", what, logged)
			}
		}
	})
}

// The wake-up reaches the group's members with the feed's revision. That none goes to a Bot is the gateway's test.
func TestFilesRemovedReachesTheGroup(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPrunedFixture(t, repo)
		read := listenGateway(t, f.gw, f.author.token)
		f.ds.NotifyFilesRemoved(f.group, 41)
		for {
			op, payload := read()
			if op != gateway.OpFilesRemoved {
				continue
			}
			var revision uint64
			if len(payload) != 1 || cborx.Unmarshal(payload[0], &revision) != nil || revision != 41 {
				t.Fatalf("files_removed = %x, want [41]", payload)
			}
			return
		}
	})
}

// ---- the vectors of protocol/vectors/bot.json ----

type fileRemovalVector struct {
	Name       string   `json:"name"`
	Answer     string   `json:"answer"` // the status and the code
	AcceptedAt uint64   `json:"accepted_at,string"`
	TargetSeq  uint64   `json:"target_seq,string"`
	BlobIDs    []string `json:"blob_ids"`
	Proof      string   `json:"proof_hex"`
	Signature  string   `json:"signature_hex"`
	Request    string   `json:"request_hex"`
}

type fileRemovalVectors struct {
	Seed      string              `json:"dsk_seed"`
	Actor     string              `json:"actor_user"`
	Device    string              `json:"actor_device"`
	Community string              `json:"community_id"`
	Group     string              `json:"group_id"`
	Accepts   []fileRemovalVector `json:"accepts"`
	Rejects   []fileRemovalVector `json:"rejects"`
	Requests  []fileRemovalVector `json:"request_rejects"`
}

func loadFileRemovalVectors(t *testing.T) fileRemovalVectors {
	t.Helper()
	raw, err := os.ReadFile(filepath.Join("..", "..", "protocol", "vectors", "bot.json"))
	if err != nil {
		t.Fatal(err)
	}
	var doc struct {
		FileRemoval fileRemovalVectors `json:"file_removal"`
	}
	if err := json.Unmarshal(raw, &doc); err != nil {
		t.Fatal(err)
	}
	if len(doc.FileRemoval.Accepts) == 0 || len(doc.FileRemoval.Rejects) == 0 || len(doc.FileRemoval.Requests) == 0 {
		t.Fatal("bot.json carries no file_removal vectors")
	}
	return doc.FileRemoval
}

func unhex(t *testing.T, s string) []byte {
	t.Helper()
	b, err := hex.DecodeString(s)
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func vectorID(t *testing.T, s string) (v id.ID) {
	t.Helper()
	copy(v[:], unhex(t, s))
	return v
}

// routeClock answers the removal routes' readings with `at` once it is set, and every other one with the clock under it.
type routeClock struct {
	clock.Clock
	at uint64
}

func (c *routeClock) Now() time.Time {
	if _, file, _, _ := runtime.Caller(1); c.at == 0 || !strings.HasSuffix(file, "/moderation_removal.go") {
		return c.Clock.Now()
	}
	return time.Unix(int64(c.at), 0)
}

// vectorInstance is an instance with the vectors' community, group, moderator and device, whose files the community's
// author uploaded.
type vectorInstance struct {
	*removalFixture
	clock   *routeClock
	mod     removalActor
	channel id.ID
	group   id.ID
}

func newVectorInstance(t *testing.T, repo store.Repository, v fileRemovalVectors) *vectorInstance {
	t.Helper()
	clk := &routeClock{}
	f := &vectorInstance{clock: clk, group: vectorID(t, v.Group), channel: id.New()}
	f.removalFixture = newRemovalFixtureIn(t, repo, vectorID(t, v.Community), func(d *api.Deps) { clk.Clock = d.Clock; d.Clock = clk })
	ctx, now := t.Context(), f.deps.Clock.Now().Unix()
	f.mod.key = ed25519.NewKeyFromSeed(unhex(t, v.Seed))
	f.mod.user = store.UserRow{ID: vectorID(t, v.Actor), Username: "vector", Display: "vector", UMKPub: make([]byte, 32), SSKPub: make([]byte, 32), SigUMKSSK: make([]byte, 64), Created: 1}
	f.mod.dev = store.DeviceRow{ID: vectorID(t, v.Device), UserID: f.mod.user.ID, DSKPub: f.mod.key.Public().(ed25519.PublicKey), CredentialBlob: []byte{1}, VerifiedAt: &now, Created: 1, LastSeen: now}
	f.mod.token = "file-removal-vectors"
	if err := errors.Join(
		repo.CreateUser(ctx, f.mod.user), repo.CreateDevice(ctx, f.mod.dev),
		repo.CreateSession(ctx, store.SessionRow{TokenHash: auth.TokenHash(f.mod.token), DeviceID: f.mod.dev.ID, UserID: f.mod.user.ID,
			Scope: uint8(auth.ScopeEnrolled), Created: now, Expires: now + 3600, IdleExpires: now + 3600}),
		f.deps.Sessions.RecordCapabilities(ctx, auth.TokenHash(f.mod.token), auth.WireVersion, 1, 1),
		repo.CreateChannel(ctx, store.ChannelRow{ID: f.channel, CommunityID: &f.cid, Kind: api.ChannelText, Name: "general", SettingsJSON: []byte("{}"), HostPolicyVersion: 1, Created: now}),
		repo.CreateGroup(ctx, store.GroupRow{GroupID: f.group, Binding: []byte{0x80}, Kind: api.GroupText, CommunityID: &f.cid, TargetID: f.channel,
			Ciphersuite: 1, ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1, Created: now}),
	); err != nil {
		t.Fatalf("the vectors' instance: %v", err)
	}
	f.join(t, f.mod)
	if err := repo.PutMemberRole(ctx, f.cid, f.mod.user.ID, f.role(t, "mods", 5, api.PermManageMessages)); err != nil {
		t.Fatalf("PutMemberRole: %v", err)
	}
	publishList(t, f.deps, f.mod.user.ID, listEntryOf(f.mod.dev, 1, nil))
	return f
}

func TestFileRemovalTakesTheAcceptedVectors(t *testing.T) {
	v := loadFileRemovalVectors(t)
	for _, c := range v.Accepts {
		t.Run(c.Name, func(t *testing.T) {
			onEachEngine(t, func(t *testing.T, repo store.Repository) {
				f := newVectorInstance(t, repo, v)
				f.message(t, f.group, c.TargetSeq, f.authorDev)
				for _, file := range c.BlobIDs {
					f.reference(t, unhex(t, file), f.channel, f.authorDev, true)
				}
				f.clock.at = c.AcceptedAt
				acceptedAt(t, "the vector", f.postFiles(f.mod, f.group, unhex(t, c.Request)), 1)
				for _, file := range c.BlobIDs {
					f.referenced(t, "a file of the vector", f.channel, unhex(t, file), false)
				}
				rows := f.fileFeed(t, f.group)
				if len(rows) != 1 || !bytes.Equal(rows[0].Proof, unhex(t, c.Proof)) || !bytes.Equal(rows[0].Signature, unhex(t, c.Signature)) ||
					rows[0].TargetSequence != c.TargetSeq || uint64(rows[0].AcceptedAt) != c.AcceptedAt {
					t.Fatalf("the feed holds %+v, want the vector's proof and signature", rows)
				}
			})
		})
	}
}

func TestFileRemovalRefusesEveryRefusedVector(t *testing.T) {
	v := loadFileRemovalVectors(t)
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newVectorInstance(t, repo, v)
		f.message(t, f.group, 7, f.authorDev)
		file := unhex(t, v.Accepts[0].BlobIDs[0])
		f.reference(t, file, f.channel, f.authorDev, true)
		refused := func(c fileRemovalVector, body []byte) {
			t.Run(c.Name, func(t *testing.T) {
				f.clock.Clock.(*clock.Fake).Advance(time.Second) // for the rate limits
				f.clock.at = c.AcceptedAt
				defer func() { f.clock.at = 0 }()
				rec := f.postFiles(f.mod, f.group, body)
				if got := fmt.Sprintf("%d %s", rec.Code, errorCode(t, rec)); got != c.Answer {
					t.Fatalf("the vector = %s, want %s", got, c.Answer)
				}
			})
		}
		for _, c := range v.Rejects {
			refused(c, mustCBOR(t, []any{unhex(t, c.Proof), unhex(t, c.Signature)}))
		}
		for _, c := range v.Requests {
			refused(c, unhex(t, c.Request))
		}
		f.referenced(t, "after the refused vectors", f.channel, file, true)
		if rows := f.fileFeed(t, f.group); len(rows) != 0 {
			t.Fatalf("the refused vectors recorded %+v", rows)
		}
	})
}

// The request holds two byte strings and at most 768 bytes.
func TestFileRemovalRefusesAnotherRequestShape(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newFileFixture(t, repo)
		file := f.upload(t, f.channel, f.authorDev, true)
		var signed [][]byte
		mustUnmarshal(t, f.fileProof(t, f.mod, id.New(), f.group, 1, file), &signed)
		for what, body := range map[string][]byte{
			"a third element":      mustCBOR(t, []any{signed[0], signed[1], uint64(1)}),
			"a short signature":    mustCBOR(t, []any{signed[0], signed[1][:63]}),
			"a body over the size": mustCBOR(t, []any{append(slices.Clone(signed[0]), make([]byte, 700)...), signed[1]}),
			"no body":              nil,
		} {
			if rec := f.postFiles(f.mod, f.group, body); rec.Code < 400 || rec.Code >= 500 {
				t.Fatalf("%s = %d %x, want a refusal", what, rec.Code, rec.Body.Bytes())
			}
		}
		f.referenced(t, "after the refusals", f.channel, file, true)
	})
}

// A proof has one encoding. The decoder reads an array of numbers as bytes too, so a proof signed in such a shape would
// be taken here and refused by every client, and its entry would withhold the files of the whole channel.
func TestFileRemovalRefusesAnotherEncodingOfAProof(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newFileFixture(t, repo)
		file := f.upload(t, f.channel, f.authorDev, true)
		numbers := func(b []byte) []uint64 {
			out := make([]uint64, len(b))
			for i, v := range b {
				out[i] = uint64(v)
			}
			return out
		}
		request := id.New()
		for i, change := range []func(proof []any){
			func([]any) {},
			func(p []any) { p[7] = []any{numbers(file)} },
			func(p []any) { p[1] = numbers(request[:]) },
			func(p []any) { p[5] = numbers(f.group[:]) },
			func(p []any) { p[6] = float64(1) },
			func(p []any) { p[7] = file },
		} {
			fields := []any{uint64(1), request, f.mod.user.ID, f.mod.dev.ID, f.cid, f.group, uint64(1), [][]byte{file}, uint64(f.deps.Clock.Now().Unix() + 25)}
			change(fields)
			proof := mustCBOR(t, fields)
			rec := f.postFiles(f.mod, f.group, mustCBOR(t, []any{proof, ed25519.Sign(f.mod.key, append([]byte(fileRemovalText), proof...))}))
			if i == 0 { // the fields unchanged: what makes the others a test of their encoding
				acceptedAt(t, "the proof in its one encoding", rec, 1)
				f.reference(t, file, f.channel, f.authorDev, true)
				request = id.New()
				continue
			}
			answers(t, "another encoding", rec, http.StatusBadRequest, codeInvalidRequest, "invalid removal proof")
			f.referenced(t, "another encoding", f.channel, file, true)
		}
	})
}
