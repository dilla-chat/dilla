package ds_test

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"slices"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
	"github.com/dilla-chat/dilla/internal/testkit/fixturetime"
)

const day = 24 * time.Hour

// The devices whose leaf ends within 45 days are asked to commit first, the earliest at the head; the
// others keep the order they had.
func TestTheDeviceWhoseLeafEndsFirstIsAskedFirst(t *testing.T) {
	now := fixturetime.Anchor()
	in := func(d time.Duration) uint64 { return uint64(now.Add(d).Unix()) }
	for _, c := range []struct {
		name string
		ends map[uint32]uint64
		want []uint32
	}{
		{"no leaf ends", nil, []uint32{0, 3, 5, 9}},
		{"the higher leaf ends in 10 days", map[uint32]uint64{5: in(10 * day)}, []uint32{5, 0, 3, 9}},
		{"two end, one has ended", map[uint32]uint64{3: in(40 * day), 9: in(-day)}, []uint32{9, 3, 0, 5}},
		{"in 45 days", map[uint32]uint64{9: in(45 * day)}, []uint32{9, 0, 3, 5}},
		{"later than that", map[uint32]uint64{9: in(45*day + time.Hour)}, []uint32{0, 3, 5, 9}},
	} {
		t.Run(c.name, func(t *testing.T) {
			var candidates []gateway.OnlineDevice
			for _, leaf := range []uint32{0, 3, 5, 9} {
				candidates = append(candidates, gateway.OnlineDevice{LeafIndex: leaf})
			}
			ds.OrderByLeafEndForTest(candidates, c.ends, now)
			var got []uint32
			for _, o := range candidates {
				got = append(got, o.LeafIndex)
			}
			if !slices.Equal(got, c.want) {
				t.Errorf("order = %v, want %v", got, c.want)
			}
		})
	}
}

func hasCode(err error, code string) bool {
	var e *ds.Error
	return errors.As(err, &e) && e.Code == code
}

// connectable is the member at the leaf, with the session that online connects it with.
func (h *dsHarness) connectable(t *testing.T, g *dsMessageGroup, leaf uint32) auth.Session {
	t.Helper()
	s := h.memberSession(t, g.id, leaf)
	h.sessions[s.DeviceID] = s
	return s
}

// later is when the devices, and nobody else, are connected again after d.
func (h *dsHarness) later(d time.Duration, devices ...auth.Session) {
	for _, s := range devices {
		h.offline(s.DeviceID)
	}
	h.clk.Advance(d)
	for _, s := range devices {
		h.online(s.DeviceID)
	}
}

// asked is how often a sweep asks the device to commit, and whether the proposals it then reads hold the
// item that asks for nothing.
func (h *dsHarness) asked(t *testing.T, g *dsMessageGroup, member auth.Session) (times int, item bool) {
	t.Helper()
	ds.SweepLeafLivesForTest(context.Background(), h.ds)
	times = h.commitNeededFrames(t, member.DeviceID)
	got, err := h.ds.Proposals(context.Background(), g.id, member)
	if err != nil {
		t.Fatalf("Proposals: %v", err)
	}
	for _, p := range got {
		if p.Row.Kind == 0 {
			item = true
			if len(p.Row.Ref) != 32 || len(p.Blob) != 0 || p.Row.VoidAt != nil || p.Row.TargetLeaf != nil {
				t.Errorf("the item = %+v", p)
			}
		}
	}
	return times, item
}

// A device online whose leaf ends within 45 days is asked to commit, though there is nothing to commit; a
// day later again, and after three times once a week. The other members are not.
func TestADeviceWhoseLeafEndsIsAskedToCommit(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	a, b := h.connectable(t, g, 3), h.connectable(t, g, 5)
	h.online(a.DeviceID, b.DeviceID)
	end := h.clk.Now().Add(100 * day)
	know := func() {
		ds.SetLeafEndsForTest(h.ds, g.id, g.epoch, map[uint32]uint64{3: uint64(end.Unix())})
	}
	expect := func(when string, want int) {
		t.Helper()
		know()
		if times, item := h.asked(t, g, a); times != want || item != (want == 1) {
			t.Errorf("%s: asked %d times, item %t; want %d", when, times, item, want)
		}
		if times, item := h.asked(t, g, b); times != 0 || item {
			t.Errorf("%s: the other member was asked %d times, item %t", when, times, item)
		}
	}
	expect("100 days before", 0)
	h.later(56*day, a, b)
	expect("44 days before", 1)
	h.later(6*time.Minute, a, b)
	expect("at once", 0)
	h.later(day, a, b)
	expect("a day later", 1)
	h.later(day, a, b)
	expect("two days later", 1)
	h.later(day, a, b)
	expect("after three times", 0)
	h.later(6*day, a, b)
	expect("a week later", 1)
}

// A question that the device did not take up is asked again before a day is over.
func TestAQuestionThatDidNotArriveIsAskedAgain(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	a := h.connectable(t, g, 3)
	h.online(a.DeviceID)
	sweep := func() int {
		ds.SetLeafEndsForTest(h.ds, g.id, g.epoch, map[uint32]uint64{3: uint64(h.clk.Now().Unix())})
		ds.SweepLeafLivesForTest(context.Background(), h.ds)
		return h.commitNeededFrames(t, a.DeviceID)
	}
	if n := sweep(); n != 1 {
		t.Fatalf("asked %d times, want 1", n)
	}
	h.later(5*time.Minute, a)
	if n := sweep(); n != 0 {
		t.Errorf("after 5 minutes asked %d times, want 0", n)
	}
	h.later(5*time.Minute, a)
	if n := sweep(); n != 1 {
		t.Errorf("after 10 minutes asked %d times, want 1", n)
	}
}

// One device of a group is asked at a time, the leaf that ends first at first; the next an hour later, or as
// soon as the first question is over when its leaf has ended and somebody wants to join.
func TestOneDeviceOfAGroupIsAskedAtATime(t *testing.T) {
	for _, c := range []struct {
		name   string
		left   time.Duration
		wanted bool
		wait   time.Duration
	}{
		{"a day left", day, true, time.Hour},
		{"ended", -day, false, time.Hour},
		{"ended, and somebody wants to join", -day, true, 5 * time.Minute},
	} {
		t.Run(c.name, func(t *testing.T) {
			h := newDSHarness(t)
			g := h.group(t)
			a, b := h.connectable(t, g, 3), h.connectable(t, g, 5)
			h.online(a.DeviceID, b.DeviceID)
			end := uint64(h.clk.Now().Add(c.left).Unix())
			ds.SetLeafEndsForTest(h.ds, g.id, g.epoch, map[uint32]uint64{3: end + 1, 5: end})
			if c.wanted { // reading the GroupInfo asks at once
				if _, err := h.ds.Info(context.Background(), g.id, a); err != nil {
					t.Fatalf("Info: %v", err)
				}
			}
			if times, _ := h.asked(t, g, b); times != 1 {
				t.Errorf("the first was asked %d times, want 1", times)
			}
			h.later(c.wait-time.Minute, a, b)
			if times, _ := h.asked(t, g, a); times != 0 {
				t.Errorf("the second was asked %d times beside the first", times)
			}
			h.later(time.Minute, a, b)
			if times, _ := h.asked(t, g, a); times != 1 {
				t.Errorf("the second was asked %d times after %s, want 1", times, c.wait)
			}
		})
	}
}

// While a proposal of the instance is outstanding, its commit is what is asked for, and nothing else.
func TestNobodyIsAskedBesideAProposal(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	a := h.connectable(t, g, 3)
	h.online(a.DeviceID)
	ds.SetLeafEndsForTest(h.ds, g.id, g.epoch, map[uint32]uint64{3: uint64(h.clk.Now().Unix())})
	if times, item := h.asked(t, g, a); times != 1 || !item {
		t.Fatalf("asked %d times, item %t; want once with the item", times, item)
	}
	if err := h.ds.ProposeRemove(context.Background(), g.id, 9, id.New()); err != nil {
		t.Fatalf("ProposeRemove: %v", err)
	}
	if times, item := h.asked(t, g, a); times != 1 || item {
		t.Errorf("beside a Remove: asked %d times, item %t; want its one election and no item", times, item)
	}
}

// When the ended leaf of a person's device is removed.
func TestWhenAnEndedLeafIsRemoved(t *testing.T) {
	const minute = time.Minute
	for _, c := range []struct {
		name                  string
		connected             bool
		gone, seen            time.Duration
		wanted, overdue, last bool
		want                  bool
	}{
		{"nobody wants to join", false, day, 29 * day, false, false, false, false},
		{"away for a month", false, day, 30 * day, false, false, false, true},
		{"somebody wants to join", false, 10 * minute, 0, true, false, false, true},
		{"it may only be reconnecting", false, 9 * minute, 31 * day, true, false, false, false},
		{"it reconnects without an end", false, minute, 0, false, true, false, true},
		{"connected", true, 0, 0, true, false, false, false},
		{"connected, and in the way for a day", true, 0, 0, true, true, false, true},
		{"the last leaf in a DM", false, day, 29 * day, true, true, true, false},
		{"the last leaf in a DM, connected", true, 0, 0, true, true, true, false},
		{"the last leaf in a DM, away for a month", false, day, 30 * day, false, false, true, true},
	} {
		if got := ds.EndedLeafGoesForTest(c.connected, c.gone, c.seen, c.wanted, c.overdue, c.last); got != c.want {
			t.Errorf("%s: %t, want %t", c.name, got, c.want)
		}
	}
}

// endedRemoves is the leaves the outstanding Removes are for after a sweep.
func (h *dsHarness) endedRemoves(t *testing.T, g *dsMessageGroup) (leaves []uint32) {
	t.Helper()
	ds.SweepLeafLivesForTest(context.Background(), h.ds)
	rows, err := h.repo.ListProposals(context.Background(), g.id, g.epoch, false)
	if err != nil {
		t.Fatalf("ListProposals: %v", err)
	}
	for _, r := range rows {
		leaves = append(leaves, *r.TargetLeaf)
	}
	return leaves
}

// wantsToJoin has the member read the GroupInfo, as every join begins.
func (h *dsHarness) wantsToJoin(t *testing.T, g *dsMessageGroup, member auth.Session) {
	t.Helper()
	if _, err := h.ds.Info(context.Background(), g.id, member); err != nil {
		t.Fatalf("Info: %v", err)
	}
}

// The Removes themselves: of the device that is away and not of the one that is connected, and only while
// somebody is there to commit.
func TestTheEndedLeafOfADeviceThatIsAwayIsRemoved(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	here, away := h.connectable(t, g, 3), h.connectable(t, g, 5)
	h.account(t, away.UserID, away.DeviceID)
	h.unseenFor(t, away.DeviceID, 31*day)
	ended := uint64(h.clk.Now().Unix())
	ds.SetLeafEndsForTest(h.ds, g.id, g.epoch, map[uint32]uint64{3: ended, 5: ended})
	removes := func() []uint32 { return h.endedRemoves(t, g) }
	h.clk.Advance(10 * time.Minute)
	if got := removes(); len(got) != 0 {
		t.Fatalf("with nobody online the leaves %v were removed", got)
	}
	h.online(here.DeviceID)
	if got := removes(); !slices.Equal(got, []uint32{5}) {
		t.Fatalf("Removes of the leaves %v, want of 5 alone", got)
	}
	h.expectDeviceFrames(t, here.DeviceID, "mls.commit_needed")
}

// The Bot does not commit: a week before its leaf ends it is removed and queued to be added again, and that
// once a day. It is not added while its Remove is outstanding.
func TestTheBotIsRemovedAndAddedAgain(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	ctx := context.Background()
	member, bot := h.connectable(t, g, 3), h.connectable(t, g, 5)
	now := h.clk.Now().Unix()
	if err := h.repo.CreateUser(ctx, store.UserRow{ID: bot.UserID, Username: "bot", Display: "bot", Kind: 1,
		UMKPub: bytes.Repeat([]byte{1}, 32), SSKPub: bytes.Repeat([]byte{2}, 32), SigUMKSSK: bytes.Repeat([]byte{3}, 64), Created: now}); err != nil {
		t.Fatalf("CreateUser: %v", err)
	}
	h.accountWithKey(t, bot.UserID, bot.DeviceID, bytes.Repeat([]byte{9}, 32))
	h.markBot(bot.DeviceID)
	h.online(member.DeviceID, bot.DeviceID)
	putPackage := func(left time.Duration) {
		t.Helper()
		if err := h.repo.PutKeyPackages(ctx, bot.DeviceID, []store.KeyPackageRow{{DeviceID: bot.DeviceID, KPRef: bytes.Repeat([]byte{byte(left / day)}, 32),
			Blob: []byte{1}, Expires: h.clk.Now().Add(left).Unix(), Created: now}}); err != nil {
			t.Fatalf("PutKeyPackages: %v", err)
		}
	}
	removes := func(left time.Duration) int {
		t.Helper()
		end := uint64(h.clk.Now().Add(left).Unix())
		ds.SetLeafEndsForTest(h.ds, g.id, g.epoch, map[uint32]uint64{5: end})
		ds.SweepLeafLivesForTest(ctx, h.ds)
		rows, err := h.repo.ListProposals(ctx, g.id, g.epoch, false)
		if err != nil {
			t.Fatalf("ListProposals: %v", err)
		}
		return len(rows)
	}
	if n := removes(8 * day); n != 0 {
		t.Fatalf("8 days before its end: %d proposals, want none", n)
	}
	if err := h.repo.PutKeyPackages(ctx, bot.DeviceID, []store.KeyPackageRow{{DeviceID: bot.DeviceID, KPRef: bytes.Repeat([]byte{99}, 32),
		Blob: []byte{1}, LastResort: 1, Expires: h.clk.Now().Add(80 * day).Unix(), Created: now}}); err != nil {
		t.Fatalf("PutKeyPackages: %v", err)
	}
	if n := removes(6 * day); n != 0 {
		t.Fatalf("with a last-resort KeyPackage alone: %d proposals, want none", n)
	}
	putPackage(day)
	if n := removes(6 * day); n != 0 {
		t.Fatalf("with a KeyPackage that ends in a day: %d proposals, want none", n)
	}
	putPackage(6 * day) // as old as its leaf
	if n := removes(6 * day); n != 1 {
		t.Fatalf("6 days before its end: %d proposals, want its Remove", n)
	}
	if _, err := ds.DrainPendingJoinsForTest(ctx, h.ds, g.id); err != nil {
		t.Fatalf("DrainPendingJoins: %v", err)
	}
	if n := removes(6 * day); n != 1 {
		t.Errorf("while its Remove is outstanding: %d proposals, want that one", n)
	}
	queued, err := h.repo.ListPendingJoins(ctx, g.id, 10)
	if err != nil || !slices.Equal(queued, []id.ID{bot.DeviceID}) {
		t.Errorf("queued = %v, %v; want the Bot", queued, err)
	}
}

// botWhoseLeafEnds is the group with a Bot at leaf 5 that has a KeyPackage and whose leaf ends in six days, and
// with a member online that can commit.
func (h *dsHarness) botWhoseLeafEnds(t *testing.T) (*dsMessageGroup, id.ID, func()) {
	t.Helper()
	ctx := context.Background()
	g := h.group(t)
	bot := h.eligibleDeviceWithKeyPackage(t)
	h.markBot(bot)
	user := id.New()
	if err := h.repo.CreateUser(ctx, store.UserRow{ID: user, Username: "bot", Display: "bot", Kind: 1,
		UMKPub: bytes.Repeat([]byte{1}, 32), SSKPub: bytes.Repeat([]byte{2}, 32), SigUMKSSK: bytes.Repeat([]byte{3}, 64),
		Created: h.clk.Now().Unix()}); err != nil {
		t.Fatalf("CreateUser: %v", err)
	}
	members, err := h.repo.ListMembers(ctx, g.id)
	if err != nil {
		t.Fatalf("ListMembers: %v", err)
	}
	for i := range members {
		if members[i].LeafIndex == 5 {
			members[i].DeviceID, members[i].UserID = bot, user
		}
	}
	if err := h.repo.ReplaceMembers(ctx, g.id, g.epoch, members); err != nil {
		t.Fatalf("ReplaceMembers: %v", err)
	}
	h.online(h.connectable(t, g, 3).DeviceID)
	end := uint64(h.clk.Now().Add(6 * day).Unix())
	return g, bot, func() {
		ds.SetLeafEndsForTest(h.ds, g.id, g.epoch, map[uint32]uint64{5: end})
		ds.SweepLeafLivesForTest(ctx, h.ds)
	}
}

// A member that has read the Bot's Remove may still commit it after it ran out, so the Bot stays queued and
// is then added again.
func TestTheBotIsAddedAgainWhenItsRemoveRanOutBeforeTheCommit(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	g, bot, sweep := h.botWhoseLeafEnds(t)
	sweep()
	if rows := h.proposalsAt(t, g.id, g.epoch, false); len(rows) != 1 {
		t.Fatalf("%d proposals, want the Bot's Remove", len(rows))
	}
	h.offline(h.memberSession(t, g.id, 3).DeviceID)
	h.clk.Advance(25 * time.Hour)
	if _, err := h.ds.Sweep(ctx); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	rows := h.proposalsAt(t, g.id, g.epoch, true)
	if len(rows) != 1 || rows[0].VoidAt == nil {
		t.Fatalf("proposals %+v, want the Bot's Remove, run out", rows)
	}
	// What the commit of the Remove leaves behind.
	h.dropMember(t, g.id, 5)
	if err := h.repo.DeleteProposals(ctx, g.id, [][]byte{rows[0].Ref}); err != nil {
		t.Fatalf("DeleteProposals: %v", err)
	}
	if _, err := ds.DrainPendingJoinsForTest(ctx, h.ds, g.id); err != nil {
		t.Fatalf("DrainPendingJoins: %v", err)
	}
	if adds := h.outstandingAdds(t, g.id); len(adds) != 1 || *adds[0].TargetDevice != bot {
		t.Errorf("Adds %+v, want one of the Bot", adds)
	}
}

// A failure of the store does not use up the Bot's one renewal of the day.
func TestTheBotsRenewalIsTriedAgainAfterAFailure(t *testing.T) {
	for _, fault := range []string{"QueuePendingJoins", "AppendHandshake"} {
		t.Run(fault, func(t *testing.T) {
			h := newDSHarness(t)
			g, bot, sweep := h.botWhoseLeafEnds(t)
			h.repo.failNext(fault)
			sweep()
			if rows := h.proposalsAt(t, g.id, g.epoch, false); len(rows) != 0 {
				t.Fatalf("%d proposals with %s failing, want none", len(rows), fault)
			}
			h.clk.Advance(time.Minute)
			sweep()
			if rows := h.proposalsAt(t, g.id, g.epoch, false); len(rows) != 1 {
				t.Errorf("%d proposals a sweep later, want the Bot's Remove", len(rows))
			}
			queued, err := h.repo.ListPendingJoins(context.Background(), g.id, 10)
			if err != nil || !slices.Equal(queued, []id.ID{bot}) {
				t.Errorf("queued = %v, %v; want the Bot", queued, err)
			}
		})
	}
}

// After a start the groups are looked at a few trees a sweep, and a few devices are asked.
func TestTheGroupsAreNotAllLookedAtInOneSweep(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	ctx := context.Background()
	row, err := h.repo.GetGroup(ctx, g.id)
	if err != nil {
		t.Fatalf("GetGroup: %v", err)
	}
	const groups = 200
	for range groups - 1 {
		row.GroupID, row.TargetID = id.New(), id.New()
		if err := h.repo.CreateGroup(ctx, row); err != nil {
			t.Fatalf("CreateGroup: %v", err)
		}
	}
	// The copies cannot be opened, which costs a sweep the same try as a tree that can.
	const tries = "public_group_import_state"
	before := h.wasmCalls(tries)
	for range groups / 8 {
		at := h.wasmCalls(tries)
		ds.SweepLeafLivesForTest(ctx, h.ds)
		if n := h.wasmCalls(tries) - at; n > 8 {
			t.Fatalf("a sweep read %d trees, want at most 8", n)
		}
	}
	if n := h.wasmCalls(tries) - before; n != groups-1 && n != groups {
		t.Errorf("%d trees read in %d sweeps, want each of the %d once", n, groups/8, groups)
	}
}

// Who reads the GroupInfo while a commit is under way gets the epoch the commit made.
func TestTheGroupInfoIsOfTheEpochAfterTheWait(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	member := h.connectable(t, g, 3)
	unlock := ds.LockGroupForTest(h.ds, g.id)
	type answer struct {
		info ds.GroupInfo
		err  error
	}
	got := make(chan answer, 1)
	go func() {
		info, err := h.ds.Info(context.Background(), g.id, member)
		got <- answer{info, err}
	}()
	time.Sleep(200 * time.Millisecond) // it waits for the lock now
	want := h.advanceGroupEpoch(t, g.id)
	unlock()
	if a := <-got; a.err != nil || a.info.Epoch != want {
		t.Errorf("Info = epoch %d, %v; want %d", a.info.Epoch, a.err, want)
	}
}

// Who waits for the group and may not read it any more afterwards gets nothing of it, nor who waits for a
// group that is gone then.
func TestTheGroupInfoIsRefusedAfterTheWait(t *testing.T) {
	for _, c := range []struct {
		name   string
		change func(h *dsHarness, g *dsMessageGroup, user id.ID)
	}{
		{"access has ended", func(h *dsHarness, _ *dsMessageGroup, user id.ID) { h.acl.forbid(user) }},
		{"the group is gone", func(h *dsHarness, g *dsMessageGroup, _ id.ID) { h.repo.dropGroup(g.id) }},
	} {
		t.Run(c.name, func(t *testing.T) {
			h := newDSHarness(t)
			g := h.group(t)
			joiner := h.sessionOfAnotherUser(t, g)
			h.acl.allow(joiner.UserID)
			unlock := ds.LockGroupForTest(h.ds, g.id)
			got := make(chan error, 1)
			go func() {
				_, err := h.ds.Info(context.Background(), g.id, joiner)
				got <- err
			}()
			select {
			case err := <-got:
				t.Fatalf("Info did not wait: %v", err)
			case <-time.After(200 * time.Millisecond):
			}
			c.change(h, g, joiner.UserID)
			unlock()
			if err := <-got; !hasCode(err, "E_NOT_FOUND") {
				t.Errorf("Info: %v, want E_NOT_FOUND", err)
			}
		})
	}
}

// With a tree that is known and no leaf that has ended, nobody waits for the group.
func TestTheGroupInfoDoesNotWaitWithoutNeed(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	member := h.connectable(t, g, 3)
	ds.SetLeafEndsForTest(h.ds, g.id, g.epoch, nil)
	defer ds.LockGroupForTest(h.ds, g.id)()
	got := make(chan error, 1)
	go func() {
		_, err := h.ds.Info(context.Background(), g.id, member)
		got <- err
	}()
	select {
	case err := <-got:
		if err != nil {
			t.Errorf("Info: %v", err)
		}
	case <-time.After(5 * time.Second):
		t.Error("Info waited for the group's lock")
	}
}

// Somebody wants to join: a device keeps its ended leaf while it may only be connecting anew, after its
// connection ended as after a start of the server.
func TestADeviceThatReconnectsKeepsItsLeaf(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	h.repo.bindCommunity(g.id, id.New())
	here, away := h.connectable(t, g, 3), h.connectable(t, g, 5)
	h.account(t, away.UserID, away.DeviceID)
	h.online(here.DeviceID)
	ended := uint64(h.clk.Now().Unix())
	know := func() { ds.SetLeafEndsForTest(h.ds, g.id, g.epoch, map[uint32]uint64{5: ended}) }
	expect := func(when string, want ...uint32) {
		t.Helper()
		know()
		h.wantsToJoin(t, g, here)
		if got := h.endedRemoves(t, g); !slices.Equal(got, want) {
			t.Errorf("%s: Removes of the leaves %v, want of %v", when, got, want)
		}
	}
	expect("at the start")
	h.later(9*time.Minute, here)
	expect("9 minutes after the start")
	h.online(away.DeviceID)
	h.offline(away.DeviceID)
	h.later(9*time.Minute, here)
	expect("9 minutes after it was connected")
	h.later(time.Minute, here)
	expect("after 10 minutes", 5)
}

// leavesOnlyOf gives the user these leaves of the group and no other.
func (h *dsHarness) leavesOnlyOf(t *testing.T, g *dsMessageGroup, user id.ID, leaves ...uint32) {
	t.Helper()
	members, err := h.repo.ListMembers(context.Background(), g.id)
	if err != nil {
		t.Fatalf("ListMembers: %v", err)
	}
	for i := range members {
		if slices.Contains(leaves, members[i].LeafIndex) {
			members[i].UserID = user
		}
	}
	if err := h.repo.ReplaceMembers(context.Background(), g.id, g.epoch, members); err != nil {
		t.Fatalf("ReplaceMembers: %v", err)
	}
}

// Of a person's devices in a DM whose leaves have ended, the one that was used last keeps its leaf, whatever
// the order of the leaves.
func TestTheDeviceInUseKeepsItsLeafInADM(t *testing.T) {
	for _, c := range []struct {
		name         string
		current, old uint32
		unseen       time.Duration // the old one
	}{
		{"unseen for a month", 5, 9, 31 * day},
		{"unseen for a month, the lower leaf", 9, 5, 31 * day},
		{"unseen for a day", 5, 9, day},
		{"unseen for a day, the lower leaf", 9, 5, day},
	} {
		t.Run(c.name, func(t *testing.T) {
			h := newDSHarness(t)
			g := h.group(t)
			here, current, old := h.connectable(t, g, 3), h.connectable(t, g, c.current), h.connectable(t, g, c.old)
			owner := id.New()
			h.leavesOnlyOf(t, g, owner, c.current, c.old)
			h.account(t, owner, current.DeviceID)
			h.account(t, owner, old.DeviceID)
			h.unseenFor(t, old.DeviceID, c.unseen)
			h.later(10*time.Minute, here)
			ended := uint64(h.clk.Now().Unix())
			ds.SetLeafEndsForTest(h.ds, g.id, g.epoch, map[uint32]uint64{5: ended, 9: ended})
			h.wantsToJoin(t, g, here)
			if got := h.endedRemoves(t, g); !slices.Equal(got, []uint32{c.old}) {
				t.Errorf("Removes of the leaves %v, want of %d alone", got, c.old)
			}
		})
	}
}

// An ended leaf that is not renewed goes a day after somebody wanted to join, though its device is connected
// or comes back every few minutes; not a person's last one in a DM, and not that of a device that is connected
// with nobody beside it whose leaf has not ended.
func TestAnEndedLeafIsInTheWayForADayAtMost(t *testing.T) {
	for _, c := range []struct {
		name           string
		flaps          bool // it connects for a moment every nine minutes, and is away when the group is looked at
		dm, wanted     bool
		other, renewed bool // a second member is online; its leaf was renewed
		want           bool
	}{
		{"connected", false, false, true, true, true, true},
		{"connecting for a moment again and again", true, false, true, true, true, true},
		{"nobody wants to join", false, false, false, true, true, false},
		{"in a DM", false, true, true, true, true, false},
		{"nobody else is online", false, false, true, false, true, false},
		{"the others do not renew either", false, false, true, true, false, false},
	} {
		t.Run(c.name, func(t *testing.T) {
			h := newDSHarness(t)
			g := h.group(t)
			if !c.dm {
				h.repo.bindCommunity(g.id, id.New())
			}
			stuck, other, joiner := h.connectable(t, g, 5), h.connectable(t, g, 3), h.connectable(t, g, 9)
			stuck.UserID = id.New()
			h.leavesOnlyOf(t, g, stuck.UserID, 5)
			h.sessions[stuck.DeviceID] = stuck
			h.account(t, stuck.UserID, stuck.DeviceID)
			h.account(t, other.UserID, other.DeviceID)
			online := []auth.Session{stuck}
			if c.other {
				online = append(online, other)
			}
			ended := uint64(h.clk.Now().Unix())
			look := func(after time.Duration) []uint32 {
				h.later(after, online...)
				if c.flaps {
					h.offline(stuck.DeviceID)
				}
				ends := map[uint32]uint64{5: ended}
				if !c.renewed {
					ends[3] = ended
				}
				ds.SetLeafEndsForTest(h.ds, g.id, g.epoch, ends)
				return h.endedRemoves(t, g)
			}
			look(0)
			if c.wanted { // once: they need not come again
				h.wantsToJoin(t, g, joiner)
			}
			for _, after := range []time.Duration{9 * time.Minute, 12 * time.Hour, 11 * time.Hour} {
				if got := look(after); len(got) != 0 {
					t.Fatalf("within a day the leaves %v were removed", got)
				}
			}
			var want []uint32
			if c.want {
				want = []uint32{5}
			}
			if got := look(time.Hour); !slices.Equal(got, want) {
				t.Errorf("after a day the leaves %v were removed, want %v", got, want)
			}
		})
	}
}

// Beside Adds other Removes may be outstanding. Whom they are for does not count: not as a person's other leaf
// in a DM, not as the one who commits, not as the one whose own leaf is good. No leaf gets a second Remove.
func TestADeviceThatIsLeavingDoesNotCount(t *testing.T) {
	for _, c := range []struct {
		name      string
		dm        bool
		leaving   uint32
		noRemove  bool // it was removed from the account, and its Remove is not proposed yet
		online    []uint32
		ended     []uint32
		overdue   bool
		want      []uint32
		wantFirst []uint32 // with nobody leaving
	}{
		{"a person's other device in a DM", true, 9, false, []uint32{3}, []uint32{5}, false, nil, []uint32{5}},
		{"the same, without its Remove yet", true, 9, true, []uint32{3}, []uint32{5}, false, nil, []uint32{5}},
		{"the only one online", false, 3, false, []uint32{3}, []uint32{5}, false, nil, []uint32{5}},
		{"the only one with a good leaf", false, 3, false, []uint32{3, 5}, []uint32{5}, true, nil, []uint32{5}},
		{"one whose leaf has ended", false, 5, false, []uint32{3}, []uint32{5, 9}, false, []uint32{9}, []uint32{5, 9}},
	} {
		for _, leaving := range []bool{false, true} {
			t.Run(fmt.Sprintf("%s, leaving %t", c.name, leaving), func(t *testing.T) {
				h := newDSHarness(t)
				ctx := context.Background()
				g := h.group(t)
				if !c.dm {
					h.repo.bindCommunity(g.id, id.New())
				}
				other, owner := h.connectable(t, g, 3), id.New()
				h.leavesOnlyOf(t, g, owner, 5, 9)
				devices := map[uint32]auth.Session{3: other, 5: h.connectable(t, g, 5), 9: h.connectable(t, g, 9)}
				for _, s := range devices {
					h.account(t, s.UserID, s.DeviceID)
				}
				var online []auth.Session
				for _, leaf := range c.online {
					online = append(online, devices[leaf])
				}
				h.later(0, online...)
				ends := map[uint32]uint64{}
				for _, leaf := range c.ended {
					ends[leaf] = uint64(h.clk.Now().Unix())
				}
				know := func() { ds.SetLeafEndsForTest(h.ds, g.id, g.epoch, ends) }
				if c.overdue {
					know()
					ds.RemoveEndedBesideForTest(ctx, h.ds, g.id)
					h.later(day, online...)
				} else {
					h.later(10*time.Minute, online...)
				}
				known := map[uint32]bool{}
				if leaving && c.noRemove {
					if err := h.repo.RevokeDevice(ctx, devices[c.leaving].DeviceID, h.clk.Now().Unix()); err != nil {
						t.Fatalf("RevokeDevice: %v", err)
					}
				} else if leaving {
					if err := h.ds.ProposeRemove(ctx, g.id, c.leaving, id.New()); err != nil {
						t.Fatalf("ProposeRemove: %v", err)
					}
					known[c.leaving] = true
				}
				know()
				ds.RemoveEndedBesideForTest(ctx, h.ds, g.id)
				rows, err := h.repo.ListProposals(ctx, g.id, g.epoch, false)
				if err != nil {
					t.Fatalf("ListProposals: %v", err)
				}
				var got []uint32
				for _, r := range rows {
					if known[*r.TargetLeaf] {
						delete(known, *r.TargetLeaf) // the first one; a second is an error
						continue
					}
					got = append(got, *r.TargetLeaf)
				}
				slices.Sort(got)
				want := c.wantFirst
				if leaving {
					want = c.want
				}
				if !slices.Equal(got, want) {
					t.Errorf("Removes of the leaves %v, want of %v", got, want)
				}
			})
		}
	}
}

// A member's own Remove, which no commit has to take, keeps no ended leaf in the group; and who posted one is not
// counted on to commit.
func TestAMembersOwnRemoveKeepsNoEndedLeaf(t *testing.T) {
	for _, c := range []struct {
		name string
		own  uint32
		want int
	}{
		{"of the ended leaf", 5, 1},
		{"of the only one online", 3, 0},
	} {
		t.Run(c.name, func(t *testing.T) {
			h := newDSHarness(t)
			ctx := context.Background()
			g := h.group(t)
			h.repo.bindCommunity(g.id, id.New())
			online, away := h.connectable(t, g, 3), h.connectable(t, g, 5)
			h.account(t, online.UserID, online.DeviceID)
			h.account(t, away.UserID, away.DeviceID)
			h.later(10*time.Minute, online)
			h.putMemberRemove(t, g.id, c.own, 86400)
			ds.SetLeafEndsForTest(h.ds, g.id, g.epoch, map[uint32]uint64{5: uint64(h.clk.Now().Unix())})
			ds.RemoveEndedBesideForTest(ctx, h.ds, g.id)
			rows, err := h.repo.ListProposals(ctx, g.id, g.epoch, false)
			if err != nil {
				t.Fatalf("ListProposals: %v", err)
			}
			if got := len(rows) - 1; got != c.want {
				t.Errorf("%d Removes by the instance, want %d", got, c.want)
			}
		})
	}
}

// Whom a commit has to tell is known after a restart too, from the Remove and the tree: the device whose ended
// leaf goes, and no other that is removed.
func TestWhoIsToldIsKnownAfterARestart(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	g := h.group(t)
	h.repo.bindCommunity(g.id, id.New())
	h.leavesOnlyOf(t, g, id.New(), 3)
	out, removed, kicked := h.memberSession(t, g.id, 5), h.memberSession(t, g.id, 9), h.memberSession(t, g.id, 3)
	h.acl.forbid(kicked.UserID)
	for _, s := range []auth.Session{out, removed, kicked} {
		h.account(t, s.UserID, s.DeviceID)
	}
	if err := h.repo.RevokeDevice(ctx, removed.DeviceID, h.clk.Now().Unix()); err != nil {
		t.Fatalf("RevokeDevice: %v", err)
	}
	for _, leaf := range []uint32{5, 9, 3} {
		if err := h.ds.ProposeRemove(ctx, g.id, leaf, id.New()); err != nil {
			t.Fatalf("ProposeRemove: %v", err)
		}
	}
	told := func() []id.ID {
		t.Helper()
		h.restartDS()
		devices, err := ds.EndedLeavesGoingForTest(ctx, h.ds, g.id)
		if err != nil {
			t.Fatalf("EndedLeavesGoing: %v", err)
		}
		return devices
	}
	if got := told(); len(got) != 0 {
		t.Errorf("before their leaves end %d devices are told, want none", len(got))
	}
	h.clk.Advance(100 * day)
	if got := told(); !slices.Equal(got, []id.ID{out.DeviceID}) {
		t.Errorf("%d devices are told, want the one whose leaf has ended and nothing else", len(got))
	}
}

// The day begins anew with a leaf that was renewed and ends again.
func TestARenewedLeafIsNoLongerInTheWay(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	h.repo.bindCommunity(g.id, id.New())
	member, other := h.connectable(t, g, 5), h.connectable(t, g, 3)
	h.account(t, member.UserID, member.DeviceID)
	h.online(member.DeviceID, other.DeviceID)
	for range 2 {
		ds.SetLeafEndsForTest(h.ds, g.id, g.epoch, map[uint32]uint64{5: uint64(h.clk.Now().Unix())})
		h.wantsToJoin(t, g, other)
		h.later(20*time.Hour, member, other)
		if got := h.endedRemoves(t, g); len(got) != 0 {
			t.Fatalf("the leaves %v were removed", got)
		}
	}
}

// A connected device whose ended leaf a commit removed is told, for the commit does not go to it: it is asked
// again, meets E_NOT_FOUND and joins anew. A device that was removed for another reason is not. One that has lost
// its connection, before the commit or after it, cannot resume it: only a new one says what it is a member of. That
// new one can be resumed again, and so can the connections of the person's other devices.
func TestADeviceWhoseEndedLeafIsRemovedIsTold(t *testing.T) {
	for _, c := range []struct{ ended, away bool }{{ended: true}, {}, {ended: true, away: true}, {away: true}} {
		ended := c.ended
		h := newDSHarness(t)
		ctx := context.Background()
		reg, committer := h.mustRegister(t)
		g := &dsMessageGroup{id: reg.GroupID, epoch: 6}
		rows, err := h.repo.ListMembers(ctx, g.id)
		if err != nil {
			t.Fatalf("ListMembers: %v", err)
		}
		// The tree of the commit does not hold this one.
		out := rows[0]
		out.LeafIndex, out.DeviceID, out.UserID = 4000, id.New(), id.New()
		h.account(t, out.UserID, out.DeviceID)
		if err := h.repo.ReplaceMembers(ctx, g.id, g.epoch, append(rows, out)); err != nil {
			t.Fatalf("ReplaceMembers: %v", err)
		}
		h.sessions = map[id.ID]auth.Session{}
		member := h.connectable(t, g, out.LeafIndex)
		h.sessions[committer.DeviceID] = committer
		other := auth.Session{UserID: out.UserID, DeviceID: id.New(), Scope: auth.ScopeEnrolled}
		h.account(t, other.UserID, other.DeviceID)
		h.sessions[other.DeviceID] = other
		h.online(committer.DeviceID, member.DeviceID, other.DeviceID)
		// Its Remove has run out, so this commit may leave it out; to a member that read it it still counts.
		ref := bytes.Repeat([]byte{7}, 32)
		if err := errors.Join(
			h.repo.PutProposal(ctx, store.ProposalRow{GroupID: g.id, Ref: ref, Epoch: g.epoch, Kind: 3,
				TargetLeaf: &out.LeafIndex, TargetDevice: &out.DeviceID, ActionID: id.New(), IssuedAt: h.clk.Now().Unix(), TTL: 1}),
			h.repo.VoidProposal(ctx, g.id, ref, h.clk.Now().Unix())); err != nil {
			t.Fatalf("its Remove: %v", err)
		}
		if ended {
			ds.SetLeafEndsForTest(h.ds, g.id, g.epoch, map[uint32]uint64{out.LeafIndex: uint64(h.clk.Now().Unix())})
		}
		if c.away {
			h.offline(member.DeviceID)
			h.resumable(t, 1)
		}
		committed := make(chan error, 1)
		go func() {
			_, err := h.ds.Commit(ctx, committer, g.id, selfUpdateCommit(t))
			committed <- err
		}()
		if ended && !c.away {
			payload := h.waitDeviceFrame(t, member.DeviceID, "mls.commit_needed").payload
			// It reads at once: the store has the commit already.
			if _, err := h.ds.Proposals(ctx, g.id, member); !hasCode(err, "E_NOT_FOUND") {
				t.Errorf("Proposals = %v, want E_NOT_FOUND", err)
			}
			var epoch uint64
			var refs [][]byte
			if err := errors.Join(cborx.Unmarshal(payload[0], &epoch), cborx.Unmarshal(payload[1], &refs)); err != nil ||
				epoch != g.epoch || len(refs) != 0 {
				t.Errorf("epoch %d, refs %x, %v; want no more than the epoch it was in, %d", epoch, refs, err, g.epoch)
			}
		}
		if err := <-committed; err != nil {
			t.Fatalf("the commit was refused: %v", err)
		}
		if !c.away {
			if n := h.commitNeededFrames(t, member.DeviceID); n != 0 {
				t.Errorf("its leaf had ended: %t; it was asked %d times more, want none", ended, n)
			}
		}
		if n := h.commitNeededFrames(t, committer.DeviceID); n != 0 {
			t.Errorf("the committer was asked %d times", n)
		}
		h.offline(committer.DeviceID, member.DeviceID, other.DeviceID)
		if !ended {
			h.resumable(t, 3)
			continue
		}
		h.resumable(t, 2)
		h.online(member.DeviceID)
		if _, err := h.ds.Sweep(ctx); err != nil {
			t.Fatalf("Sweep: %v", err)
		}
		h.offline(member.DeviceID)
		h.resumable(t, 3)
	}
}

// resumable checks that n lost connections can be resumed.
func (h *dsHarness) resumable(t *testing.T, n int) {
	t.Helper()
	time.Sleep(100 * time.Millisecond) // expectNoFrames' settle
	if got := h.gw.Suspended(); got != n {
		t.Errorf("%d connections can be resumed, want %d", got, n)
	}
}
