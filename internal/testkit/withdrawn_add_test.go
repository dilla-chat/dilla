package testkit_test

import (
	"bytes"
	"context"
	"errors"
	"testing"

	"github.com/dilla-chat/dilla/internal/dillad/dilladtest"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
	"github.com/dilla-chat/dilla/internal/testkit"
)

const (
	withdrawnChannel   = "c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7"
	withdrawnCommunity = "c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8"
)

// lostPlace is one way in which a device loses the place that its Add was issued for.
type lostPlace struct {
	name string
	lose func(ctx context.Context, h *dilladtest.Host, owner id.ID, dev store.DeviceRow) error
}

func waysToLoseAPlace(t *testing.T) []lostPlace {
	t.Helper()
	channel, err := id.Parse(withdrawnChannel)
	if err != nil {
		t.Fatal(err)
	}
	community, err := id.Parse(withdrawnCommunity)
	if err != nil {
		t.Fatal(err)
	}
	return []lostPlace{
		{"access lost", func(ctx context.Context, h *dilladtest.Host, owner id.ID, dev store.DeviceRow) error {
			return h.DenyView(ctx, channel, owner, dev.ID)
		}},
		{"put out of the server", func(ctx context.Context, h *dilladtest.Host, owner id.ID, dev store.DeviceRow) error {
			return h.KickFromCommunity(ctx, community, owner, dev.ID)
		}},
		{"device removed", func(ctx context.Context, h *dilladtest.Host, _ id.ID, dev store.DeviceRow) error {
			return h.Server().Sessions().RevokeDevice(ctx, dev.ID)
		}},
		{"device quarantined", func(ctx context.Context, h *dilladtest.Host, _ id.ID, dev store.DeviceRow) error {
			return h.Server().Repo().QuarantineDevice(ctx, dev.ID, h.Clock().Now().Unix(), "test")
		}},
		{"no longer listed", func(ctx context.Context, h *dilladtest.Host, _ id.ID, dev store.DeviceRow) error {
			return h.ListOtherwise(ctx, dev.ID)
		}},
		{"account deleted", func(ctx context.Context, h *dilladtest.Host, _ id.ID, dev store.DeviceRow) error {
			return errors.Join(h.Server().Repo().TombstoneUser(ctx, dev.UserID, h.Clock().Now().Unix()),
				h.Server().Sessions().RevokeUser(ctx, dev.UserID))
		}},
		{"Bot taken out", func(ctx context.Context, h *dilladtest.Host, _ id.ID, dev store.DeviceRow) error {
			repo, now := h.Server().Repo(), h.Clock().Now().Unix()
			runtime := store.BotRuntimeRow{ID: id.New(), TokenHash: bytes.Repeat([]byte{1}, 32), Created: now, Rotated: now}
			return errors.Join(repo.CreateBotRuntime(ctx, runtime),
				repo.CreateBotInstallation(ctx, store.BotInstallationRow{ID: id.New(), CommunityID: community,
					RuntimeID: &runtime.ID, UserID: &dev.UserID, DeviceID: &dev.ID, State: store.BotInstallationDisabled,
					Revision: 1, ApprovedBy: dev.UserID, ApprovedAt: now, CredentialVerifiedAt: &now, RemovedAt: &now,
					Created: now, Updated: now}),
				h.RecordLeafCredential(ctx, dev.ID), h.MarkBot(ctx, dev.ID))
		}},
	}
}

// eachLostPlace runs the scenario once for every way to lose a place, before and after the instance has
// looked at the Add again, and hands the instance over as the scenario left it.
func eachLostPlace(t *testing.T, scenario string, after func(t *testing.T, h *testkit.Harness)) {
	for _, way := range waysToLoseAPlace(t) {
		for _, voided := range []bool{false, true} {
			name := way.name
			if voided {
				name += ", withdrawn"
			}
			t.Run(name, func(t *testing.T) {
				h := runProduction(t, scenario, testkit.Options{
					MarkRevoked: func(ctx context.Context, h *dilladtest.Host, device id.ID) error {
						repo := h.Server().Repo()
						g := textGroupOf(t, repo, withdrawnChannel)
						dev, err := repo.GetDevice(ctx, device)
						if err != nil {
							return err
						}
						if err := way.lose(ctx, h, deviceOf(t, repo, "alice").ID, dev); err != nil {
							return err
						}
						if voided {
							return h.Server().DS().VoidIneligibleAdds(ctx, g.GroupID)
						}
						return nil
					},
				})
				after(t, h)
			})
		}
	}
}

// protocol/02 invariant 4: an Add that has gone out stays committable for its whole epoch, whatever happens
// to its device or account. The scenario's 425 is the freeze of the Remove that follows the commit.
func TestAWithdrawnAddIsCommittedAndTakenOutWhateverTheReason(t *testing.T) {
	eachLostPlace(t, "withdrawn_add_whatever_the_reason.scn", func(t *testing.T, h *testkit.Harness) {
		repo := h.Repo()
		g := textGroupOf(t, repo, withdrawnChannel)
		if n := liveMembers(t, h, g.GroupID); n != 2 {
			t.Errorf("%d members after alice's commits, want alice and bob", n)
		}
		carol := deviceOf(t, repo, "carol").ID
		if ws, err := repo.ListWelcomes(context.Background(), carol, 0, 16); err != nil || len(ws) != 0 {
			t.Errorf("carol's Welcomes = %d, %v, want none", len(ws), err)
		}
	})
}

// protocol/02 invariant 11: the history that a heal replays is not judged by what holds today. Here the Add is in the
// backup.
func TestAHealTakesAnAddOfTheBackupWhateverBecameOfItsDevice(t *testing.T) {
	aliceAndBobAreLeftAfterTheHeal(t, "heal_add_of_the_backup.scn")
}

// Here the Add is in the tail that the healer uploads.
func TestAHealTakesAnAddOfTheTailWhateverBecameOfItsDevice(t *testing.T) {
	aliceAndBobAreLeftAfterTheHeal(t, "heal_add_of_the_tail.scn")
}

func aliceAndBobAreLeftAfterTheHeal(t *testing.T, scenario string) {
	eachLostPlace(t, scenario, func(t *testing.T, h *testkit.Harness) {
		if n := liveMembers(t, h, textGroupOf(t, h.Repo(), withdrawnChannel).GroupID); n != 2 {
			t.Errorf("%d members after the heal and alice's commit, want alice and bob", n)
		}
	})
}

// protocol/02 invariant 4: the first member to come back ends an epoch whose Add has ended.
func TestAMemberWhoComesBackEndsAnEpochWhoseAddEnded(t *testing.T) {
	runDSScenario(t, "epoch_whose_add_ended.scn")
}
