package api

import (
	"bytes"
	"context"
	"errors"
	"math"

	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

const (
	fileRemovalDomain   = "dilla moderation file removal v1"
	maxFileRemovalProof = 446
	maxFilesPerRemoval  = 10
	fileIDBytes         = 32
)

// fileRemoval removes files of a message and leaves the message (protocol/10 § Removing files of a message).
var fileRemoval = removalKind{
	maxBody:   768,
	decode:    decodeFileRemoval,
	ofDeleted: true,
	apply:     applyFileRemoval,
	announce:  announceFileRemoval,
	get:       store.ModerationRemovals.GetModerationFileRemoval,
	receipt:   store.ModerationRemovals.GetModerationFileRemovalByRequest,
	page:      store.ModerationRemovals.ListModerationFileRemovals,
}

// fileRemovalProof is the array of protocol/10 § Signed file removal.
type fileRemovalProof struct {
	_                                                       struct{} `cbor:",toarray"`
	Version                                                 uint64
	RequestID, ActorUser, ActorDevice, CommunityID, GroupID id.ID
	TargetSequence                                          uint64
	Files                                                   [][]byte
	Expires                                                 uint64
}

func decodeFileRemoval(raw []byte) (signedRemoval, error) {
	if len(raw) > maxFileRemovalProof {
		return signedRemoval{}, protocol.ErrLimit
	}
	var p fileRemovalProof
	if err := cborx.UnmarshalExact(raw, &p); err != nil || !p.valid() {
		return signedRemoval{}, protocol.ErrInvalid
	}
	return signedRemoval{
		RemovalProof: protocol.RemovalProof{RequestID: p.RequestID, ActorUser: p.ActorUser, ActorDevice: p.ActorDevice,
			CommunityID: p.CommunityID, GroupID: p.GroupID, TargetSequence: p.TargetSequence, Expires: p.Expires},
		preimage: append([]byte(fileRemovalDomain), raw...),
		files:    p.Files,
	}, nil
}

func (p fileRemovalProof) valid() bool {
	if p.Version != 1 || p.RequestID.IsZero() || p.ActorUser.IsZero() || p.ActorDevice.IsZero() || p.CommunityID.IsZero() || p.GroupID.IsZero() ||
		p.TargetSequence == 0 || p.TargetSequence > math.MaxInt64 || p.Expires == 0 || p.Expires > math.MaxInt64 ||
		len(p.Files) == 0 || len(p.Files) > maxFilesPerRemoval {
		return false
	}
	// Strictly ascending from above the all-zero id, so none is zero and none repeats.
	last := make([]byte, fileIDBytes)
	for _, file := range p.Files {
		if len(file) != fileIDBytes || bytes.Compare(file, last) <= 0 {
			return false
		}
		last = file
	}
	return true
}

// fileFate is what became of one named file.
type fileFate int

const (
	fileUnreferenced fileFate = iota // the channel has no reference to it
	fileOfAnother                    // its uploader is not the author of the message; it stays
	fileRemoved
)

// applyFileRemoval deletes the channel's references to those of the named files that the author of the target message
// uploaded, and writes the feed's row. The others are passed over. When nothing was removed the answer is 403
// E_NOT_UPLOADER if a file was somebody else's, and 404 if none has a reference. No structural event is written, because
// none of its actions means the removal of a file.
func applyFileRemoval(ctx context.Context, tx store.Repository, target removalTarget, proof signedRemoval, row store.ModerationRemovalRow) (store.ModerationRemovalRow, error) {
	removed, anothers := false, false
	// In the proof's ascending order, so two removals never wait for each other's blobs.
	for _, file := range proof.files {
		fate, err := removeFile(ctx, tx, target, row, file)
		if err != nil {
			return row, err
		}
		removed = removed || fate == fileRemoved
		anothers = anothers || fate == fileOfAnother
	}
	if !removed && anothers {
		return row, server.Errorf(server.CodeNotUploader, "somebody else uploaded this file")
	}
	if !removed {
		return row, notFound(store.ErrNotFound)
	}
	accepted, err := tx.AcceptModerationFileRemoval(ctx, row)
	if errors.Is(err, store.ErrConflict) {
		// The id is another group's removal: this group's was looked up before.
		return accepted, removalConflict()
	}
	return accepted, err
}

// removeFile deletes the reference to one file that the author of the target message uploaded, from any of their devices.
// The instance cannot read the message, and anybody can write another's file into theirs, so what somebody else
// uploaded, or somebody the instance has no record of, stays. The author stands below the moderator (authorizeRemoval),
// and so does the uploader then. A part of a history bundle goes by the same rule.
func removeFile(ctx context.Context, tx store.Repository, target removalTarget, row store.ModerationRemovalRow, file []byte) (fileFate, error) {
	if err := tx.LockBlob(ctx, file); err != nil {
		return fileUnreferenced, err
	}
	ref, err := tx.GetBlobRef(ctx, file, target.channel)
	if errors.Is(err, store.ErrNotFound) {
		return fileUnreferenced, nil
	} else if err != nil {
		return fileUnreferenced, err
	}
	uploader, err := tx.GetDevice(ctx, ref.UploaderDevice)
	if errors.Is(err, store.ErrNotFound) || err == nil && uploader.UserID != target.author {
		return fileOfAnother, nil
	} else if err != nil {
		return fileUnreferenced, err
	}
	if err := tx.DeleteBlobRef(ctx, file, target.channel); err != nil {
		return fileUnreferenced, err
	}
	return fileRemoved, tx.MarkBlobUnreferenced(ctx, file, row.AcceptedAt)
}

func announceFileRemoval(d Deps, row store.ModerationRemovalRow) {
	if d.FilesRemoved != nil {
		d.FilesRemoved(row.GroupID, row.Revision)
	}
}
