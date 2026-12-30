package ds_test

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

// lengthenHistory gives the user versions lists in all: the newest is the one published, the ones
// below it are size bytes each.
func (h *dsHarness) lengthenHistory(t *testing.T, user id.ID, versions uint64, size int) {
	t.Helper()
	ctx := context.Background()
	newest, err := h.repo.GetDeviceList(ctx, user)
	if err != nil {
		t.Fatalf("GetDeviceList: %v", err)
	}
	if err := h.repo.Tx(ctx, func(tx store.Repository) error {
		for v := uint64(2); v <= versions; v++ {
			row := store.DeviceListRow{UserID: user, Version: v, Blob: bytes.Repeat([]byte{1}, size),
				SSKSignature: make([]byte, 64), PrevHash: make([]byte, 32), Created: 1}
			if v == versions {
				row.Blob = newest.Blob
			}
			if err := tx.PutDeviceList(ctx, row); err != nil {
				return err
			}
		}
		return nil
	}); err != nil {
		t.Fatalf("PutDeviceList: %v", err)
	}
}

// No Add is proposed, kept or applied, and no leaf joins, for a user whose list history is longer than a
// client reads; at the limit all of them go through.
func TestALeafNeedsAListHistoryThatClientsRead(t *testing.T) {
	for _, c := range []struct {
		name     string
		versions uint64
		size     int
		refuse   bool
	}{
		{"1,024 versions", 1_024, 1, false},
		{"1,025 versions", 1_025, 1, true},
		{"over 4 MiB", 6, 1 << 20, true},
	} {
		t.Run(c.name, func(t *testing.T) {
			onEachEngine(t, func(t *testing.T, h *dsHarness) {
				ctx := context.Background()
				reg, _ := h.mustRegister(t)
				s, blob := h.packageSubject(t, accountCases[0])
				h.lengthenHistory(t, s.user, c.versions, c.size)
				h.putDirectoryPackage(t, s.device, blob, 0, 80*24*time.Hour)
				err := h.ds.ProposeAdd(ctx, reg.GroupID, s.device, id.New())
				var dsErr *ds.Error
				if refused := errors.As(err, &dsErr) && dsErr.Code == "E_INVALID_REQUEST"; refused != c.refuse || (!c.refuse && err != nil) {
					t.Fatalf("ProposeAdd: %v, want refused: %v", err, c.refuse)
				}
				ref := h.putAddFor(t, reg.GroupID, s.device)
				if err := h.ds.VoidIneligibleAdds(ctx, reg.GroupID); err != nil {
					t.Fatalf("VoidIneligibleAdds: %v", err)
				}
				if voidAt, found := h.voidAtOf(t, reg.GroupID, ref); !found || (voidAt != nil) != c.refuse {
					t.Fatalf("an outstanding Add: void_at %v (found %v), want voided: %v", voidAt, found, c.refuse)
				}

				m := h.leafSubjectAt(t, reg.GroupID, 2, accountCases[0])
				h.lengthenHistory(t, m.user, c.versions, c.size)
				add := ds.CheckAddedMemberForTest(h.ds, ctx, reg.GroupID, mlswasi.AppliedProposal{
					Kind: mlswasi.ProposalAdd, CredentialIdentity: m.credential, SignatureKey: m.key})
				join := ds.CheckExternalJoinerForTest(h.ds, ctx, auth.Session{UserID: m.user, DeviceID: m.device, Scope: auth.ScopeEnrolled},
					reg.GroupID, landedAt(m.credential, m.key), 1_500, true)
				if hasRule(add, "add_key_package") != c.refuse || hasRule(join, "external_joiner") != c.refuse ||
					(!c.refuse && (add != nil || join != nil)) {
					t.Fatalf("an applied Add: %v; an external join: %v; want refused: %v", add, join, c.refuse)
				}
			})
		})
	}
}

// The host is told once how many devices in the groups clients do not accept, and nothing about whose.
func TestTheHostIsToldHowManyDevicesClientsDoNotAccept(t *testing.T) {
	f := registrationFixture(t)
	for _, c := range accountCases[:4] { // the last is under another master key
		t.Run(c.name, func(t *testing.T) {
			onEachEngine(t, func(t *testing.T, h *dsHarness) {
				var logs syncBuffer
				h.restartWithLog(&logs)
				s := honestSubject(f.deviceID, f.userID, f.dsk, nil)
				c.change(&s)
				h.enrolSubject(t, s)
				h.registrationChannel(t, 0, 0)
				g := h.seededOneLeafGroup(t, auth.Session{UserID: s.user, DeviceID: s.device, Scope: auth.ScopeEnrolled})
				for range 3 {
					if _, err := h.ds.Sweep(context.Background()); err != nil {
						t.Fatalf("Sweep: %v", err)
					}
				}
				want := 0
				if c.refuse {
					want = 1
				}
				got := logs.String()
				if n := strings.Count(got, "devices that clients do not accept"); n != want {
					t.Fatalf("the line was logged %d times, want %d:\n%s", n, want, got)
				}
				for line := range strings.Lines(got) {
					if !strings.Contains(line, "devices that clients do not accept") {
						continue
					}
					if !strings.Contains(line, "groups=1 devices=1") {
						t.Fatalf("the line does not carry the counts: %s", line)
					}
					for _, who := range []string{s.user.String()[:8], s.device.String()[:8], g.id.String()[:8]} {
						if strings.Contains(line, who) {
							t.Fatalf("the line names somebody: %s", line)
						}
					}
				}
			})
		})
	}
}

// The count reads a copy, so a large group's commits and messages do not wait for it.
func TestTheCountOfLeavesWaitsForNoCommit(t *testing.T) {
	h := newDSHarness(t)
	reg, _ := h.mustRegisterOneLeaf(t, "self-update")
	defer ds.LockForTest(h.ds, reg.GroupID)()
	counted := make(chan error, 1)
	go func() {
		n, nodes, err := ds.CountLeavesForTest(h.ds, context.Background(), reg.GroupID)
		if err == nil && n+nodes != 0 {
			err = fmt.Errorf("%d devices and %d keys counted in an honest group", n, nodes)
		}
		counted <- err
	}()
	select {
	case err := <-counted:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(30 * time.Second):
		t.Fatal("the count waits for the group's lock")
	}
}
