//go:build linux

package main

import (
	"context"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"os"
	"slices"
	"strconv"
	"strings"
	"time"

	"golang.org/x/sys/unix"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/id"
)

// A removed installation leaves nothing behind (protocol/10 § Installation and enrollment API). Its id never comes back: a new enable
// gets a new one. So its folder <state_dir>/<installation>, with the key and the store, goes a week after the Bot first
// saw the host say that it was removed.
//
// It is the only code of the Bot that deletes state, so it has one rule: the host names the installation as removed now,
// and did so a week ago, with the same instance id and restore generation, for the same runtime credential. Absence from
// the list says nothing: the Bot may have a new runtime, or the host a backup older than the installation, or it cannot
// answer the question (client.ErrNoRemovedList). An answer that fails is no answer. After a restore or with a new
// credential the week starts anew, and so it does from a mark that lies in the future. A folder whose store is open in
// any process (state.lock) is left for the next look.
const (
	removedAfter = 7 * 24 * time.Hour
	// listingEvery is how often the tick asks while a folder waits, and listingRetry after an answer that failed.
	listingEvery = 24 * time.Hour
	listingRetry = time.Hour
	// listingLook is the least time between two looks at the same waiting folders: a busy Bot's passes are seconds apart.
	listingLook = time.Hour
)

// removedFile is the note in an installation's folder of when the host was first seen to name it. It names no one.
const (
	removedFile    = "removed.txt"
	removedFileTmp = ".removed.tmp"
	maxRemovedFile = 256
)

// removedNote is removedFile's content: who said it (originNow), and the unix second in which the Bot first saw it.
type removedNote struct {
	origin string
	since  int64
}

func (n removedNote) encode() string { return fmt.Sprintf("origin=%s\nsince=%d\n", n.origin, n.since) }

// decodeRemovedNote is the zero note for anything encode did not write.
func decodeRemovedNote(raw string) removedNote {
	origin, since, _ := strings.Cut(strings.TrimPrefix(raw, "origin="), "\nsince=")
	n := removedNote{origin: origin}
	n.since, _ = strconv.ParseInt(strings.TrimSuffix(since, "\n"), 10, 64)
	if n.encode() != raw {
		return removedNote{}
	}
	return n
}

// removedInstallations runs on the Bot's loop only: observe at each pass, maintain at each tick.
type removedInstallations struct {
	stateDir   string
	instance   id.ID
	credential [sha256.Size]byte
	log        *slog.Logger
	now        func() time.Time
	list       func(context.Context) ([]client.Installation, error)
	// confirm asks the host for its restore generation; it fails when another instance answers.
	confirm func(context.Context) (uint64, error)
	unlink  func(dir int, name string, flags int) error
	// statement asks the host which installations of this runtime were removed for good, one visit for each, and for its
	// restore generation (client.ErrNoRemovedList from a host that predates the question).
	statement func(context.Context, func(client.RemovedInstallation)) (uint64, error)

	waiting bool      // a folder is here that the last list did not hold
	next    time.Time // when the tick asks for a list while one waits
	looked  time.Time // when the host was last asked about gone, the folders that waited then
	gone    []string
	said    string // the last thing logged, so that nothing is logged at every list
}

func newRemovedInstallations(stateDir string, instance id.ID, credential []byte, log *slog.Logger) *removedInstallations {
	return &removedInstallations{stateDir: stateDir, instance: instance, credential: sha256.Sum256(credential), log: log, now: time.Now, unlink: unix.Unlinkat}
}

func watchRemovedInstallations(cfg config, api *client.Client, runtime *client.Runtime, credential []byte, log *slog.Logger) *removedInstallations {
	r := newRemovedInstallations(cfg.StateDir, cfg.InstanceID, credential, log)
	r.list, r.statement = runtime.ListInstallations, runtime.EachRemovedInstallation
	r.confirm = func(ctx context.Context) (uint64, error) {
		discovery, err := api.Discover(ctx)
		return discovery.Generation, err
	}
	return r
}

// originNow is who answers: the instance, its restore generation and the credential, in a hash that names none of them.
func (r *removedInstallations) originNow(generation uint64) string {
	h := sha256.New()
	h.Write([]byte("dillabot-removed-origin-1"))
	h.Write(r.instance[:])
	h.Write(binary.BigEndian.AppendUint64(nil, generation))
	h.Write(r.credential[:])
	return hex.EncodeToString(h.Sum(nil)[:16])
}

// maintain asks for a list when a folder waits for one: a Bot whose installations are quiet runs no pass for weeks. With
// nothing waiting it sends nothing.
func (r *removedInstallations) maintain(ctx context.Context) error {
	if r == nil || !r.waiting || r.now().Before(r.next) {
		return nil
	}
	r.next = r.now().Add(listingRetry)
	listed, err := r.list(ctx)
	if err != nil {
		return errors.New("installation list for removed installations unavailable")
	}
	r.observe(ctx, listed)
	return nil
}

// observe takes a whole list of the host. When a folder's installation is not on it, it asks the host which ones were
// removed, notes that in their folders, and clears those whose week is over.
func (r *removedInstallations) observe(ctx context.Context, listed []client.Installation) {
	if r == nil {
		return
	}
	r.waiting = false
	root, err := os.Open(r.stateDir)
	if err != nil {
		r.say(slog.LevelWarn, "bot state directory cannot be read", "error_class", "state_dir")
		return
	}
	defer func() { _ = root.Close() }()
	names, err := root.Readdirnames(-1)
	if err != nil {
		r.say(slog.LevelWarn, "bot state directory cannot be read", "error_class", "state_dir")
		return
	}
	here := make(map[string]bool, len(listed))
	for _, installation := range listed {
		here[installation.ID.String()] = true
	}
	var gone []string
	for _, name := range names {
		if _, err := id.Parse(name); err != nil {
			continue
		}
		if !here[name] {
			gone = append(gone, name)
			continue
		}
		if dir, err := openInstallationFolder(root, name); err == nil {
			_ = unix.Unlinkat(int(dir.Fd()), removedFile, 0) // listed is not removed, whatever was said before
			_ = dir.Close()
		}
	}
	if len(gone) == 0 {
		return
	}
	r.waiting = true
	slices.Sort(gone)
	if since := r.now().Sub(r.looked); slices.Equal(gone, r.gone) && since >= 0 && since < listingLook {
		return
	}
	r.looked, r.gone, r.next = r.now(), gone, r.now().Add(listingEvery)
	removed := make(map[string]bool, len(gone)) // of the folders that wait here; the host may name any number
	for _, name := range gone {
		removed[name] = false
	}
	generation, err := r.statement(ctx, func(x client.RemovedInstallation) {
		if _, waits := removed[x.ID.String()]; waits {
			removed[x.ID.String()] = true
		}
	})
	if errors.Is(err, client.ErrNoRemovedList) {
		err, removed = nil, nil // a host that predates the question names none
	} else if err == nil && generation == 0 {
		err = errors.New("the answer names no one restore generation")
	}
	if err != nil {
		r.unanswered(ctx, passErrorClass(err))
		return
	}
	// The host is asked who it is only when a note would change or a folder would go, and after its answers.
	asked, confirmed := false, false
	confirm := func() bool {
		if !asked {
			got, err := r.confirm(ctx)
			asked, confirmed = true, err == nil && got == generation
		}
		return confirmed
	}
	origin, now := r.originNow(generation), r.now().Unix()
	var cleared, failed, unsaid int
	for _, name := range gone {
		dir, err := openInstallationFolder(root, name)
		if err != nil {
			continue // a file, a link, or a folder that is not the Bot's own
		}
		note, err := readRemovedNote(dir)
		switch {
		case !removed[name]:
			unsaid++
		case err != nil:
			failed++
		case !confirm():
		case note.origin != origin || note.since > now:
			if r.writeNote(dir, removedNote{origin: origin, since: now}) != nil {
				failed++
			}
		case now-note.since >= int64(removedAfter/time.Second):
			if err := r.clear(root, dir, name); err == nil {
				cleared++
			} else if !errors.Is(err, errStateInUse) {
				failed++
			}
		}
		_ = dir.Close()
	}
	if cleared > 0 {
		r.log.Info("bot state of removed installations deleted", "count", cleared)
		r.waiting = cleared < len(gone)
	}
	switch {
	case asked && !confirmed:
		r.unanswered(ctx, "not_confirmed")
	case failed > 0:
		r.say(slog.LevelWarn, "bot state of removed installations could not be deleted", "count", failed, "error_class", "state_not_deleted")
	case unsaid > 0:
		r.say(slog.LevelInfo, "bot state of installations not listed is kept: the host does not say that they were removed", "count", unsaid)
	default:
		r.said = "" // what comes next is news again
	}
}

// unanswered has the tick ask again soon. Nothing is deleted without that answer, so the journal says it, unless it is
// the Bot that stopped.
func (r *removedInstallations) unanswered(ctx context.Context, class string) {
	r.next = r.now().Add(listingRetry)
	if client.CooperativeCheckpoint(ctx) != nil {
		return
	}
	r.say(slog.LevelWarn, "the host's answer about removed installations is unavailable", "error_class", class)
}

// say logs a line once, until another one is due.
func (r *removedInstallations) say(level slog.Level, message string, args ...any) {
	line := fmt.Sprint(append([]any{message}, args...)...)
	if line == r.said {
		return
	}
	r.said = line
	r.log.Log(context.Background(), level, message, args...)
}

var errStateInUse = errors.New("installation state is in use")

// openInstallationFolder opens name in root: a real folder on the same file system that only the Bot can read.
func openInstallationFolder(root *os.File, name string) (*os.File, error) {
	fd, err := unix.Openat(int(root.Fd()), name, unix.O_RDONLY|unix.O_DIRECTORY|unix.O_NOFOLLOW|unix.O_CLOEXEC, 0)
	if err != nil {
		return nil, errors.New("not an installation folder")
	}
	dir := os.NewFile(uintptr(fd), "installation")
	var parent, st unix.Stat_t
	if unix.Fstat(int(root.Fd()), &parent) != nil || unix.Fstat(fd, &st) != nil ||
		st.Dev != parent.Dev || int64(st.Uid) != int64(os.Geteuid()) || st.Mode&0o077 != 0 {
		_ = dir.Close()
		return nil, errors.New("not an installation folder of the Bot")
	}
	return dir, nil
}

// clear deletes the folder dir, name in root: the key first, then every other file, the note last, so that a Bot killed
// on the way finds the week over again. Every step goes through the open folder; a link goes itself, and a folder inside
// stays, as the Bot makes none.
func (r *removedInstallations) clear(root, dir *os.File, name string) error {
	fd := int(dir.Fd())
	lock, err := unix.Openat(fd, "state.lock", unix.O_RDWR|unix.O_NOFOLLOW|unix.O_NONBLOCK|unix.O_CLOEXEC, 0)
	switch {
	case err == nil:
		defer func() { _ = unix.Close(lock) }()
		if err := unix.Flock(lock, unix.LOCK_EX|unix.LOCK_NB); err != nil {
			return errStateInUse
		}
	case !errors.Is(err, unix.ENOENT):
		return errors.New("installation lock is unavailable")
	}
	if err := r.unlink(fd, "database.key", 0); err != nil && !errors.Is(err, unix.ENOENT) {
		return errors.New("database key could not be deleted")
	}
	if err := dir.Sync(); err != nil {
		return errors.New("deletion could not be persisted")
	}
	names, err := dir.Readdirnames(-1)
	if err != nil {
		return errors.New("installation folder cannot be read")
	}
	names = slices.DeleteFunc(names, func(n string) bool { return n == removedFile })
	left := false
	for _, file := range names {
		if err := r.unlink(fd, file, 0); err != nil && !errors.Is(err, unix.ENOENT) {
			left = true
		}
	}
	if left {
		return errors.New("installation folder could not be emptied")
	}
	if err := r.unlink(fd, removedFile, 0); err != nil && !errors.Is(err, unix.ENOENT) {
		return errors.New("installation folder could not be emptied")
	}
	// AT_REMOVEDIR takes only an empty folder.
	if err := r.unlink(int(root.Fd()), name, unix.AT_REMOVEDIR); err != nil {
		return errors.New("installation folder could not be deleted")
	}
	if err := root.Sync(); err != nil {
		return errors.New("deletion could not be persisted")
	}
	return nil
}

// readRemovedNote is the zero note without the file or when it is damaged, and an error when it is no plain file.
func readRemovedNote(dir *os.File) (removedNote, error) {
	fd, err := unix.Openat(int(dir.Fd()), removedFile, unix.O_RDONLY|unix.O_NOFOLLOW|unix.O_NONBLOCK|unix.O_CLOEXEC, 0)
	if errors.Is(err, unix.ENOENT) {
		return removedNote{}, nil
	}
	if err != nil {
		return removedNote{}, errors.New("removal note is unavailable or unsafe")
	}
	f := os.NewFile(uintptr(fd), "removed-note")
	defer func() { _ = f.Close() }()
	info, err := f.Stat()
	if err != nil || !info.Mode().IsRegular() {
		return removedNote{}, errors.New("removal note is unavailable or unsafe")
	}
	raw, err := io.ReadAll(io.LimitReader(f, maxRemovedFile))
	if err != nil {
		return removedNote{}, errors.New("removal note cannot be read")
	}
	return decodeRemovedNote(string(raw)), nil
}

// writeNote replaces the note through the open folder.
func (r *removedInstallations) writeNote(dir *os.File, n removedNote) error {
	failed := errors.New("removal note could not be written")
	fd := int(dir.Fd())
	if err := r.unlink(fd, removedFileTmp, 0); err != nil && !errors.Is(err, unix.ENOENT) {
		return failed
	}
	tmp, err := unix.Openat(fd, removedFileTmp, unix.O_WRONLY|unix.O_CREAT|unix.O_EXCL|unix.O_NOFOLLOW|unix.O_CLOEXEC, 0o600)
	if err != nil {
		return failed
	}
	f := os.NewFile(uintptr(tmp), "removed-note")
	_, err = f.WriteString(n.encode())
	if err == nil {
		err = f.Sync()
	}
	if closeErr := f.Close(); err == nil {
		err = closeErr
	}
	if err == nil {
		err = unix.Renameat(fd, removedFileTmp, fd, removedFile)
	}
	if err != nil {
		_ = r.unlink(fd, removedFileTmp, 0)
		return failed
	}
	return nil
}
