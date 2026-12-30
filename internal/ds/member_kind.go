package ds

import (
	"errors"
	"fmt"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
)

// errMemberKind marks a proposal that its sender may not make, whatever it holds.
var errMemberKind = errors.New("ds: not a proposal that a member may make")

func refusedMemberKind(rule, detail string) error {
	return fmt.Errorf("%w: %w", errCommitInvalid(rule, detail), errMemberKind)
}

// checkMemberKind is the one rule for what a member proposes (protocol/01, "Client policy for proposals from
// members"): the Remove of a leaf of its own user, and nothing else. The sender is the leaf that the PublicGroup
// authenticated, never a value the uploading client supplied. userOf names the user at a leaf.
//
// The live path (queueMemberProposal), a heal's replay and every commit (checkCommittedKind) ask it, and
// so agree.
func checkMemberKind(kind mlswasi.ProposalKind, sender, target *uint32, userOf func(leaf uint32) (id.ID, error)) error {
	switch {
	case sender == nil:
		return refusedMemberKind("structural", "the proposal is not a member's")
	case kind == mlswasi.ProposalAdd:
		return refusedMemberKind("structural", "in this group only the instance adds a device")
	case kind != mlswasi.ProposalRemove || target == nil:
		return refusedMemberKind("structural", "the commit carries a proposal kind that clients refuse")
	}
	removed, err := userOf(*target)
	if err != nil {
		return err
	}
	owner, err := userOf(*sender)
	if err != nil {
		return err
	}
	if removed != owner {
		return refusedMemberKind("member_remove_scope", "a member-originated Remove may only target its proposer's own user")
	}
	return nil
}

// checkCommittedKind is checkMemberKind for one proposal that the commit p applies, with what a commit adds to
// it. A proposal without a sender leaf is the instance's or an external joiner's own, whose scope others check.
func checkCommittedKind(groupKind uint8, p mlswasi.Processed, a mlswasi.AppliedProposal, userOf func(leaf uint32) (id.ID, error)) error {
	switch {
	case a.SenderLeaf == nil && a.Kind != mlswasi.ProposalPSK && a.Kind != mlswasi.ProposalReInit:
		return nil
	case a.SenderLeaf == nil:
		return refusedMemberKind("structural", "the commit carries a proposal kind that clients refuse")
	case a.Kind == mlswasi.ProposalAdd && !isGovernedGroupKind(groupKind):
		return nil // a device of the user brings in the next one
	case a.Kind == mlswasi.ProposalUpdate:
		// A committer who wants to rotate its own leaf uses the commit's UpdatePath, which is not a proposal.
		if p.SenderLeaf != nil && *a.SenderLeaf == *p.SenderLeaf {
			return refusedMemberKind("committer_update", "the commit carries the committer's own Update")
		}
		// Another member's is taken. The core has checked its leaf, and a client cannot leave it out of its commit.
		return nil
	}
	return checkMemberKind(a.Kind, a.SenderLeaf, a.TargetLeaf, userOf)
}
