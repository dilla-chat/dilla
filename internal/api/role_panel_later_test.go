package api_test

import (
	"net/http"
	"testing"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/store"
)

// later wants the panel action to be answered "not now": a 503 with a delay, which a client sends again, and no role.
func (f *panelFixture) later(t *testing.T, what string, seq uint64) {
	t.Helper()
	status, body := f.act(t, f.group, seq, panelEmoji, 1)
	if status != http.StatusServiceUnavailable {
		t.Fatalf("%s = %d (%x), want 503", what, status, body)
	}
	if code, _ := refusal(t, body); code != "E_UNAVAILABLE" {
		t.Fatalf("%s is answered %s, want E_UNAVAILABLE", what, code)
	}
	if f.holds(t) {
		t.Fatalf("%s granted the role", what)
	}
}

func (f *panelFixture) botState(t *testing.T, change func(*store.BotInstallationRow)) {
	t.Helper()
	row, err := f.e.Repo.GetBotInstallation(t.Context(), f.installation)
	f.must(t, err)
	revision := row.Revision
	change(&row)
	row.Revision++
	f.must(t, f.e.Repo.Tx(t.Context(), func(tx store.Repository) error {
		return tx.UpdateBotInstallation(t.Context(), f.installation, revision, row)
	}))
}

// The client may not read a refusal's detail (protocol/02 § Errors), so what passes by itself must not share a final
// refusal's status: it would drop the member's choice, or keep asking about a role they may not have.
func TestAPanelActionWaitsForABotThatIsNotReady(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPanelFixture(t, repo)
		seq := f.own(t)
		for name, state := range map[string]uint8{
			"pending": store.BotInstallationPending, "enrolling": store.BotInstallationEnrolling,
			"joining": store.BotInstallationJoining, "error": store.BotInstallationError,
		} {
			f.botState(t, func(row *store.BotInstallationRow) { row.State = state })
			f.later(t, "an action while the Bot is "+name, seq)
		}
		f.botState(t, func(row *store.BotInstallationRow) { row.State = store.BotInstallationReady })
		f.accepted(t, "the same action once the Bot is ready", seq, 1)
	})
}

func TestAPanelActionIsRefusedForABotThatWasTurnedOffOrRemoved(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPanelFixture(t, repo)
		seq := f.own(t)
		f.botState(t, func(row *store.BotInstallationRow) { row.State = store.BotInstallationDisabled })
		f.refused(t, "an action while the Bot is disabled", f.group, seq, panelEmoji, "role panel is no longer active")
		f.botState(t, func(row *store.BotInstallationRow) { row.RemovedAt = &row.Updated })
		f.refused(t, "an action once the Bot is removed", f.group, seq, panelEmoji, "role panel is no longer active")
	})
}

func TestAPanelActionWaitsForADeviceThatIsComingBack(t *testing.T) {
	const notHere = "reaction sender is not a current channel device"
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		fault := &storeFault{}
		f := newPanelFixture(t, faultyStore{repo, fault})
		seq := f.own(t)
		f.must(t, repo.ReplaceMembers(t.Context(), f.group, 0, []store.MemberRow{
			{GroupID: f.group, LeafIndex: 1, UserID: f.other, DeviceID: f.otherDevice, SignatureKey: append([]byte{1}, make([]byte, 31)...)},
		}))
		f.later(t, "an action from a device without a leaf", seq)
		eachFault(t, fault, []faultCase{
			{"whether the member sees the channel", storeFault{read: "channel", skip: 1}},
			{"the device", storeFault{read: "device", of: f.device}},
		}, func(t *testing.T) (int, []byte) { return f.act(t, f.group, seq, panelEmoji, 1) }, func(*testing.T) {})

		everyone := f.everyone(t)
		overwrite(t, repo, f.channel, 0, everyone, 0, api.PermViewChannel)
		f.refused(t, "an action from a member who lost the channel", f.group, seq, panelEmoji, notHere)
		noOverwrite(t, repo, f.channel, 0, everyone)

		f.seat(t, f.group)
		f.accepted(t, "the same action once the device is back", seq, 1)
	})
}

// A revoked device may not join again. Its sessions end with the revocation, so only a request that was under way when it
// was revoked gets this far: here the revocation leaves the session, as such a request sees it.
func TestAPanelActionIsRefusedForARevokedDevice(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPanelFixture(t, repo)
		seq := f.own(t)
		f.must(t, repo.ReplaceMembers(t.Context(), f.group, 0, []store.MemberRow{
			{GroupID: f.group, LeafIndex: 1, UserID: f.other, DeviceID: f.otherDevice, SignatureKey: append([]byte{1}, make([]byte, 31)...)},
		}))
		f.must(t, repo.RevokeDevice(t.Context(), f.device, f.e.Clk.Now().Unix()))
		f.refused(t, "an action from a revoked device", f.group, seq, panelEmoji, "reaction sender is not a current channel device")
	})
}

// A quarantined device may not join again (protocol/02 invariant 9), so waiting is no use to it. Neither is it to a device
// with no accepted event of its own.
func TestAPanelActionIsRefusedForAQuarantinedDevice(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPanelFixture(t, repo)
		seq := f.own(t)
		f.must(t, repo.ReplaceMembers(t.Context(), f.group, 0, []store.MemberRow{
			{GroupID: f.group, LeafIndex: 1, UserID: f.other, DeviceID: f.otherDevice, SignatureKey: append([]byte{1}, make([]byte, 31)...)},
		}))
		// Waiting would not make another device's event, or one that never was, this device's own.
		const notItsEvent = "reaction event is not an accepted message from this device"
		f.refused(t, "an action for another member's event", f.group, f.event(t, f.group, f.channel, f.otherDevice, f.other, classOf(1)), panelEmoji, notItsEvent)
		f.refused(t, "an action for an event that never was", f.group, seq+1000, panelEmoji, notItsEvent)
		f.must(t, repo.QuarantineDevice(t.Context(), f.device, f.e.Clk.Now().Unix(), "fork"))
		f.refused(t, "an action from a quarantined device", f.group, seq, panelEmoji, "reaction sender is not a current channel device")
	})
}
