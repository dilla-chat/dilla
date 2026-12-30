package ds

import (
	"context"
	"crypto/sha256"
	"errors"
	"fmt"
	"sync"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

// maxRehearsals bounds what the DS remembers of the KeyPackages it rehearsed.
const maxRehearsals = 4_096

// rehearsals is the KeyPackages the guest has built into a commit. That answer depends on the package
// and on what every dilla group has in common, so a package is rehearsed once and not at every commit.
type rehearsals struct {
	mu   sync.Mutex
	done map[[sha256.Size]byte]struct{}
}

func (r *rehearsals) has(keyPackage []byte) bool {
	r.mu.Lock()
	defer r.mu.Unlock()
	_, ok := r.done[sha256.Sum256(keyPackage)]
	return ok
}

func (r *rehearsals) add(keyPackage []byte) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.done == nil {
		r.done = map[[sha256.Size]byte]struct{}{}
	}
	if len(r.done) >= maxRehearsals { // half of them go, whichever they are, so that not all are due at once
		for key := range r.done {
			if delete(r.done, key); len(r.done) <= maxRehearsals/2 {
				break
			}
		}
	}
	r.done[sha256.Sum256(keyPackage)] = struct{}{}
}

// judgeNewProposal asks, of an Add that has just been put into the guest's queue, whether a member can
// commit it with everything else the member holds. The newcomer is what is refused, never a member or
// what was queued before it. A voided Add is still in the queue of every client that read it, so its keys
// count until the epoch ends. keyPackage is the Add's own.
func (d *DS) judgeNewProposal(ctx context.Context, g *mlswasi.PublicGroup, ref, keyPackage []byte) error {
	return d.judgeProposal(ctx, g, true, ref, keyPackage)
}

// judgeReplayedProposal is judgeNewProposal for a proposal of a heal's tail, after checkMemberKind if the
// instance did not make it. It is held against the members alone: which of the tail's others were voided since the backup is not known, and a later commit of the
// tail may name either of two.
func (d *DS) judgeReplayedProposal(ctx context.Context, g *mlswasi.PublicGroup, ref []byte, p mlswasi.Processed, userOf func(leaf uint32) (id.ID, error)) error {
	if p.Kind != mlswasi.KindProposal || p.SenderLeaf != nil {
		detail, err := g.ProposalInspect(ctx, ref)
		if err != nil {
			return err
		}
		if err := checkMemberKind(detail.Kind, detail.SenderLeaf, detail.TargetLeaf, userOf); err != nil {
			return err
		}
	}
	return d.judgeProposal(ctx, g, false, ref, nil)
}

func (d *DS) judgeProposal(ctx context.Context, g *mlswasi.PublicGroup, againstQueue bool, ref, keyPackage []byte) error {
	verdicts, err := g.QueueJudge(ctx, againstQueue, []mlswasi.QueuedRef{{Ref: ref, Rehearsed: d.rehearsed.has(keyPackage)}})
	if err != nil {
		return err
	}
	if !verdicts[0].Fits {
		return fmt.Errorf("%w: %s", errLeafRefused, verdicts[0].Rule)
	}
	if len(keyPackage) != 0 {
		d.rehearsed.add(keyPackage)
	}
	return nil
}

// judgeOutstanding answers which of rows, the group's live proposals, no member can commit with what the
// members hold. Of two that exclude each other neither fits. A row that the guest's queue does not
// hold is not judged.
func (d *DS) judgeOutstanding(ctx context.Context, groupID id.ID, rows []store.ProposalRow) ([]store.ProposalRow, error) {
	judged := rows[:0:0]
	for _, r := range rows {
		if k := mlswasi.ProposalKind(r.Kind); k == mlswasi.ProposalAdd || k == mlswasi.ProposalUpdate {
			judged = append(judged, r)
		}
	}
	if len(judged) == 0 {
		return nil, nil
	}
	verdicts, err := d.queueVerdicts(ctx, groupID, judged)
	if trapped(ctx, err) {
		verdicts, err = d.queueVerdicts(ctx, groupID, judged)
	}
	if trapped(ctx, err) {
		// One of them is what the guest traps on, so each is asked about alone.
		return d.judgeOneByOne(ctx, groupID, judged)
	}
	if err != nil {
		return nil, err
	}
	var refused []store.ProposalRow
	for i, v := range verdicts {
		if d.refuses(judged[i], v) {
			refused = append(refused, judged[i])
		}
	}
	return refused, nil
}

// refuses reports whether no member can commit r, by its verdict. While the clock is behind the time at which r was
// issued, a refusal that may be for its KeyPackage's life says nothing.
func (d *DS) refuses(r store.ProposalRow, v mlswasi.QueueVerdict) bool {
	return !v.Fits && !v.Missing && (r.IssuedAt <= d.now() || !v.MayBeLife())
}

func (d *DS) judgeOneByOne(ctx context.Context, groupID id.ID, rows []store.ProposalRow) ([]store.ProposalRow, error) {
	var refused []store.ProposalRow
	for _, r := range rows {
		var verdicts []mlswasi.QueueVerdict
		err := askTwice(ctx, func() (err error) {
			verdicts, err = d.queueVerdicts(ctx, groupID, []store.ProposalRow{r})
			return err
		})
		switch {
		case errors.Is(err, errLeafRefused), err == nil && d.refuses(r, verdicts[0]):
			refused = append(refused, r)
		case err != nil:
			return refused, err
		}
	}
	return refused, nil
}

func (d *DS) queueVerdicts(ctx context.Context, groupID id.ID, rows []store.ProposalRow) ([]mlswasi.QueueVerdict, error) {
	refs := make([]mlswasi.QueuedRef, 0, len(rows))
	for _, r := range rows {
		refs = append(refs, mlswasi.QueuedRef{Ref: r.Ref, Rehearsed: d.rehearsed.has(r.KeyPackage)})
	}
	var verdicts []mlswasi.QueueVerdict
	err := d.withGroup(ctx, groupID, func(g *mlswasi.PublicGroup) (err error) {
		verdicts, err = g.QueueJudge(ctx, true, refs)
		return err
	})
	if err != nil {
		return nil, err
	}
	for i, r := range rows {
		if verdicts[i].Fits && len(r.KeyPackage) != 0 {
			d.rehearsed.add(r.KeyPackage)
		}
	}
	return verdicts, nil
}
