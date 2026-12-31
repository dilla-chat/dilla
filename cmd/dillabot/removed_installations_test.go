//go:build linux

package main

import (
	"bytes"
	"context"
	"errors"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/pressly/goose/v3"
	"golang.org/x/sys/unix"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/bot/client"
	botruntime "github.com/dilla-chat/dilla/internal/bot/runtime"
	"github.com/dilla-chat/dilla/internal/clock"
	dillaconfig "github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
	"github.com/dilla-chat/dilla/internal/store/sqlite"
	"github.com/dilla-chat/dilla/internal/store/sqlite/migrations"
)

const testDay = 24 * time.Hour

// removedFixture is a state directory with the folder of one installation the host lists (stays) and of one it names as
// removed (gone), and a host whose answers a test sets.
type removedFixture struct {
	*removedInstallations
	t           *testing.T
	at          time.Time
	stays, gone id.ID
	generation  uint64
	confirmed   uint64
	confirmErr  error
	stated      []client.RemovedInstallation // what the host says was removed
	statedErr   error
	journal     bytes.Buffer
}

func newRemovedFixture(t *testing.T) *removedFixture {
	t.Helper()
	f := &removedFixture{t: t, at: time.Unix(1_800_000_000, 0), stays: id.New(), gone: id.New(), generation: 3, confirmed: 3}
	dir := t.TempDir()
	if err := os.Chmod(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	f.removedInstallations = newRemovedInstallations(dir, id.New(), []byte("credential"), slog.New(slog.NewTextHandler(&f.journal, nil)))
	f.now = func() time.Time { return f.at }
	f.confirm = func(context.Context) (uint64, error) { return f.confirmed, f.confirmErr }
	f.statement = func(_ context.Context, visit func(client.RemovedInstallation)) (uint64, error) {
		for _, x := range f.stated {
			visit(x) // also before an error, as the pages before the one that fails
		}
		return f.generation, f.statedErr
	}
	f.folder(f.stays.String())
	f.folder(f.gone.String())
	f.says(f.gone)
	return f
}

func (f *removedFixture) path(parts ...string) string {
	return filepath.Join(append([]string{f.stateDir}, parts...)...)
}

func (f *removedFixture) folder(name string) {
	f.t.Helper()
	if err := os.Mkdir(f.path(name), 0o700); err != nil {
		f.t.Fatal(err)
	}
	for _, file := range []string{"state.db", "state.db-wal", "health.txt", "database.key", "state.db-shm", "state.lock"} {
		if err := os.WriteFile(f.path(name, file), []byte("words"), 0o600); err != nil {
			f.t.Fatal(err)
		}
	}
}

func rows(ids ...id.ID) []client.Installation {
	out := make([]client.Installation, len(ids))
	for i, v := range ids {
		out[i] = client.Installation{ID: v, State: 3}
	}
	return out
}

// says has the host name the installations it removed.
func (f *removedFixture) says(ids ...id.ID) {
	f.stated, f.statedErr = nil, nil
	for _, v := range ids {
		f.stated = append(f.stated, client.RemovedInstallation{ID: v, RemovedAt: 1})
	}
}

// restart is a new process of the same Bot.
func (f *removedFixture) restart() {
	n := newRemovedInstallations(f.stateDir, f.instance, []byte("credential"), f.log)
	n.now, n.confirm, n.statement, n.list, n.unlink = f.now, f.confirm, f.statement, f.list, f.unlink
	f.removedInstallations = n
}

// lists has the host answer with stays alone.
func (f *removedFixture) lists() { f.observe(f.t.Context(), rows(f.stays)) }

// days moves the clock a day at a time and has the host answer after each.
func (f *removedFixture) days(n int) {
	for range n {
		f.at = f.at.Add(testDay)
		f.lists()
	}
}

func (f *removedFixture) has(parts ...string) bool {
	f.t.Helper()
	_, err := os.Lstat(f.path(parts...))
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		f.t.Fatal(err)
	}
	return err == nil
}

// kept fails unless the folder of the installation the host does not list still has its key and store.
func (f *removedFixture) kept(when string) {
	f.t.Helper()
	if !f.has(f.gone.String(), "database.key") || !f.has(f.gone.String(), "state.db") {
		f.t.Fatalf("%s: the folder lost its key or store", when)
	}
}

func (f *removedFixture) cleared(when string) {
	f.t.Helper()
	if f.has(f.gone.String()) {
		f.t.Fatalf("%s: the folder is still there", when)
	}
	if !f.has(f.stays.String(), "database.key") || !f.has(f.stays.String(), "state.db") {
		f.t.Fatalf("%s: the listed installation's folder was touched", when)
	}
}

func TestARemovedInstallationsFolderGoesAfterSevenDays(t *testing.T) {
	f := newRemovedFixture(t)
	f.lists()
	f.days(6)
	f.at = f.at.Add(testDay - time.Second)
	f.lists()
	f.kept("a second before seven days")
	f.restart() // one process looks at the same folders once an hour
	f.at = f.at.Add(time.Second)
	f.lists()
	f.cleared("at seven days")
	for _, line := range strings.Split(f.journal.String(), "\n") {
		if strings.Contains(line, f.gone.String()[:8]) || strings.Contains(line, f.stateDir) {
			t.Fatalf("the journal names the installation: %s", line)
		}
	}
	if !strings.Contains(f.journal.String(), "count=1") {
		t.Fatalf("the journal does not say that a folder went: %q", f.journal.String())
	}
}

// Whatever an answer that does not count says, and for however long, nothing goes.
func TestAFailedOrPartialAnswerDeletesNothing(t *testing.T) {
	for name, set := range map[string]func(*removedFixture) []client.Installation{
		"fails":                    func(f *removedFixture) []client.Installation { f.statedErr = errors.New("503"); return nil },
		"names no generation":      func(f *removedFixture) []client.Installation { f.generation, f.confirmed = 0, 0; return nil },
		"names another":            func(f *removedFixture) []client.Installation { f.says(id.New()); return nil },
		"host not confirmed":       func(f *removedFixture) []client.Installation { f.confirmErr = errors.New("gone"); return nil },
		"restored between the two": func(f *removedFixture) []client.Installation { f.confirmed++; return nil },
		"named and still listed":   func(f *removedFixture) []client.Installation { return rows(f.gone) },
	} {
		t.Run(name, func(t *testing.T) {
			f := newRemovedFixture(t)
			f.lists()
			f.days(3)
			answer := set(f)
			for range 30 {
				f.at = f.at.Add(testDay)
				f.observe(t.Context(), answer)
			}
			f.kept("after 30 such answers")
		})
	}
	t.Run("the list fails", func(t *testing.T) {
		f := newRemovedFixture(t)
		calls := 0
		f.list = func(context.Context) ([]client.Installation, error) {
			calls++
			return rows(f.stays), errors.New("page 2 failed")
		}
		f.lists()
		for range 30 {
			f.at = f.at.Add(testDay)
			if err := f.maintain(t.Context()); err == nil || strings.Contains(err.Error(), "page 2") {
				t.Fatalf("maintain = %v, want a plain error", err)
			}
		}
		f.kept("after 30 failed lists")
		if calls != 30 {
			t.Fatalf("%d lists asked for, want 30", calls)
		}
	})
}

// A host restored from a backup, or a new credential, within the week: it starts anew.
func TestARestoreOrANewCredentialStartsTheWeekAnew(t *testing.T) {
	for name, change := range map[string]func(*removedFixture){
		"restored":         func(f *removedFixture) { f.generation++; f.confirmed++ },
		"new credential":   func(f *removedFixture) { f.credential[0] ^= 1 },
		"another instance": func(f *removedFixture) { f.instance = id.New() },
	} {
		t.Run(name, func(t *testing.T) {
			f := newRemovedFixture(t)
			f.lists()
			f.days(6)
			change(f)
			f.days(7)
			f.kept("six days after the change")
			f.days(1)
			f.cleared("seven days after the change")
		})
	}
}

// The usual self-hosted case: one server, and the Bot is removed from it. The list is empty, and the host says outright
// that the installation is gone.
func TestTheOnlyInstallationsFolderGoesWhenTheHostSaysSo(t *testing.T) {
	f := newRemovedFixture(t)
	f.folder(id.New().String()) // one that nobody says anything about
	f.says(f.gone, f.stays)
	for range 7 {
		f.observe(t.Context(), nil)
		f.kept("before seven days")
		f.at = f.at.Add(testDay)
	}
	f.observe(t.Context(), nil)
	if f.has(f.gone.String()) || f.has(f.stays.String()) {
		t.Fatal("a folder the host said was removed is still there")
	}
	left, err := os.ReadDir(f.stateDir)
	if err != nil || len(left) != 1 {
		t.Fatalf("%d folders left, want the one the host did not name; %v", len(left), err)
	}
}

// Absence is no removal: while the host does not name the installation the folder stays, also with another installation on
// the list, and however long.
func TestAHostThatNamesNoRemovalKeepsTheFolder(t *testing.T) {
	t.Run("a new runtime", func(t *testing.T) {
		// `dillad admin bot-runtime create`: the installations here live on under the old runtime. For the new one the
		// host lists only the server the Bot was added to since, and names none of the others.
		f := newRemovedFixture(t)
		more := id.New()
		f.folder(more.String())
		f.observe(t.Context(), rows(f.stays, f.gone, more))
		f.credential[0] ^= 1
		f.says()
		added := id.New()
		f.folder(added.String())
		for range 60 {
			f.at = f.at.Add(testDay)
			f.observe(t.Context(), rows(added))
		}
		f.kept("60 days of a new runtime")
		if !f.has(f.stays.String(), "database.key") || !f.has(more.String(), "database.key") {
			t.Fatal("another living installation lost its key")
		}
		if n := strings.Count(f.journal.String(), "is kept"); n != 1 || !strings.Contains(f.journal.String(), "count=3") {
			t.Fatalf("the journal says %d times that folders are kept, want once with the count: %q", n, f.journal.String())
		}
		// The old credential is back, and the host lists them again.
		f.credential[0] ^= 1
		f.at = f.at.Add(testDay)
		f.observe(t.Context(), rows(f.stays, f.gone, more))
		f.kept("the old credential is back")
	})
	t.Run("a backup from before the installation", func(t *testing.T) {
		f := newRemovedFixture(t)
		f.says()
		f.observe(t.Context(), rows(f.stays, f.gone))
		f.generation, f.confirmed = 4, 4
		f.days(60)
		f.kept("60 days of a host that does not know it")
		f.generation, f.confirmed = 5, 5 // the right backup
		f.at = f.at.Add(testDay)
		f.observe(t.Context(), rows(f.stays, f.gone))
		f.says(f.gone)
		f.days(7)
		f.kept("removed in earnest, six days after the first list without it")
		f.days(1)
		f.cleared("removed in earnest")
	})
	t.Run("a host that predates the question", func(t *testing.T) {
		f := newRemovedFixture(t)
		f.stated, f.statedErr = nil, client.ErrNoRemovedList
		f.lists()
		f.days(60)
		f.kept("60 days")
		if n := strings.Count(f.journal.String(), "is kept"); n != 1 || strings.Contains(f.journal.String(), "level=WARN") {
			t.Fatalf("want one quiet line: %q", f.journal.String())
		}
		f.says(f.gone) // it was upgraded
		f.days(7)
		f.kept("six days after it first said so")
		f.days(1)
		f.cleared("seven days after it first said so")
	})
}

// An answer that fails deletes nothing, for as long as it fails, so the journal has to say it: once, and again after it
// had worked in between.
func TestAFailedStatementIsSaidOnce(t *testing.T) {
	const line = "the host's answer about removed installations is unavailable"
	for name, fail := range map[string]func(*removedFixture){
		"no answer":         func(f *removedFixture) { f.statedErr = errors.New("503 of " + f.gone.String()) },
		"no one generation": func(f *removedFixture) { f.generation = 0 },
		"not confirmed":     func(f *removedFixture) { f.confirmErr = errors.New("gone " + f.gone.String()) },
	} {
		t.Run(name, func(t *testing.T) {
			f := newRemovedFixture(t)
			f.says(f.gone)
			f.lists()
			fail(f)
			f.days(5)
			if n := strings.Count(f.journal.String(), line); n != 1 || !strings.Contains(f.journal.String(), "error_class=") {
				t.Fatalf("said %d times in five days, want once with a class: %q", n, f.journal.String())
			}
			if strings.Contains(f.journal.String(), f.gone.String()[:8]) {
				t.Fatalf("the journal names the installation: %q", f.journal.String())
			}
			f.says(f.gone)
			f.generation, f.confirmErr = 3, nil
			f.days(1)
			fail(f)
			f.days(1)
			if n := strings.Count(f.journal.String(), line); n != 2 {
				t.Fatalf("said %d times, want again after an answer that worked: %q", n, f.journal.String())
			}
		})
	}
}

// A Bot that is being stopped has no answer either, and that is no news.
func TestAStoppedBotSaysNothing(t *testing.T) {
	f := newRemovedFixture(t)
	f.statedErr = context.Canceled
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	f.observe(ctx, rows(f.stays))
	if f.journal.Len() != 0 {
		t.Fatalf("said %q", f.journal.String())
	}
}

// Passes come every few seconds on a busy Bot. The same folders cost requests once an hour.
func TestWaitingFoldersCostRequestsOnceAnHour(t *testing.T) {
	f := newRemovedFixture(t)
	asked := 0
	inner := f.statement
	f.statement = func(ctx context.Context, visit func(client.RemovedInstallation)) (uint64, error) {
		asked++
		return inner(ctx, visit)
	}
	for range 60 {
		f.lists()
		f.at = f.at.Add(time.Minute)
	}
	if asked != 1 {
		t.Fatalf("asked %d times in an hour, want once", asked)
	}
	more := id.New()
	f.folder(more.String())
	f.says(f.gone, more)
	f.lists()
	if asked != 2 || !f.has(more.String(), removedFile) {
		t.Fatalf("a folder that is new among them waits: asked %d times", asked)
	}
}

func TestADisabledInstallationKeepsItsFolder(t *testing.T) {
	f := newRemovedFixture(t)
	for _, state := range []uint64{4, 5} {
		listed := rows(f.stays, f.gone)
		listed[1].State = state
		for range 30 {
			f.at = f.at.Add(testDay)
			f.observe(t.Context(), listed)
		}
		f.kept("disabled for 30 days")
	}
}

func TestAnInstallationThatReturnsLosesItsMark(t *testing.T) {
	f := newRemovedFixture(t)
	f.lists()
	f.days(6)
	f.at = f.at.Add(time.Hour)
	f.observe(t.Context(), rows(f.stays, f.gone))
	f.days(7)
	f.kept("six days after its return") // the first of these lists is the first absence
	f.days(1)
	f.cleared("seven days after it went again")
}

// Killed after any of the files, the key being the first, the next pass finishes without another week.
func TestTheKeyGoesFirst(t *testing.T) {
	for killedAfter := 1; killedAfter <= 7; killedAfter++ {
		f := newRemovedFixture(t)
		f.lists()
		f.days(6)
		// Newer than the note, so that the note is not the last of the folder by chance.
		if err := os.WriteFile(f.path(f.gone.String(), "state.db-journal"), []byte("words"), 0o600); err != nil {
			t.Fatal(err)
		}
		var order []string
		f.unlink = func(dir int, name string, flags int) error {
			if len(order) == killedAfter {
				panic("killed")
			}
			order = append(order, name)
			return unix.Unlinkat(dir, name, flags)
		}
		func() {
			defer func() {
				if recover() == nil {
					t.Error("nothing was deleted at seven days")
				}
			}()
			f.days(1)
		}()
		if len(order) != killedAfter || order[0] != "database.key" {
			t.Fatalf("deleted: %v", order)
		}
		if f.has(f.gone.String(), "database.key") || !f.has(f.gone.String()) {
			t.Fatal("the kill did not leave the folder without its key")
		}
		f.unlink = unix.Unlinkat
		f.restart()
		f.at = f.at.Add(time.Minute)
		f.lists()
		f.cleared("the pass after the kill")
	}
}

func TestTheWeekIsTheClocks(t *testing.T) {
	t.Run("a mark from the future", func(t *testing.T) {
		f := newRemovedFixture(t)
		f.lists()
		f.at = f.at.Add(-30 * testDay)
		f.lists()
		f.days(6)
		f.kept("six days after the clock went back")
		f.days(1)
		f.cleared("seven days after the clock went back")
	})
	t.Run("the Bot was off for weeks", func(t *testing.T) {
		f := newRemovedFixture(t)
		f.lists()
		f.at = f.at.Add(40 * testDay)
		f.restart()
		f.statedErr = errors.New("503")
		f.lists()
		f.kept("back, and no answer yet")
		f.says(f.gone)
		f.at = f.at.Add(testDay)
		f.lists()
		f.cleared("the host still says so")
	})
}

func TestOnlyInstallationFoldersAreTouched(t *testing.T) {
	f := newRemovedFixture(t)
	outside := filepath.Join(t.TempDir(), "outside")
	if err := os.Mkdir(outside, 0o700); err != nil {
		t.Fatal(err)
	}
	put := func(path string) {
		t.Helper()
		if err := os.WriteFile(path, []byte("not ours"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	link := func(target, path string) {
		t.Helper()
		if err := os.Symlink(target, path); err != nil {
			t.Fatal(err)
		}
	}
	put(f.path("runtime.token"))
	put(filepath.Join(outside, "database.key"))
	put(filepath.Join(outside, "state.db"))
	f.folder("backups")
	f.folder(strings.ToUpper(id.New().String()[:30]) + "AB")
	ids := []id.ID{id.New(), id.New(), id.New()}
	f.says(append(ids, f.gone)...) // the host names them all
	linked, file, open := ids[0].String(), ids[1].String(), ids[2].String()
	link(outside, f.path(linked))
	put(f.path(file))
	f.folder(open)
	if err := os.Chmod(f.path(open), 0o755); err != nil {
		t.Fatal(err)
	}
	// A link inside the removed folder goes itself; what it names stays.
	link(filepath.Join(outside, "state.db"), f.path(f.gone.String(), "linked"))
	link(outside, f.path(f.gone.String(), "linked-folder"))
	before, err := os.ReadDir(f.stateDir)
	if err != nil {
		t.Fatal(err)
	}
	f.lists()
	f.days(30)
	f.cleared("after 30 days")
	after, err := os.ReadDir(f.stateDir)
	if err != nil {
		t.Fatal(err)
	}
	if len(after) != len(before)-1 {
		t.Fatalf("%d entries left of %d, want one fewer", len(after), len(before))
	}
	for _, path := range []string{f.path("runtime.token"), f.path("backups", "database.key"), f.path(file), f.path(open, "database.key"), f.path(linked), filepath.Join(outside, "database.key"), filepath.Join(outside, "state.db")} {
		if _, err := os.Lstat(path); err != nil {
			t.Errorf("touched: %v", err)
		}
	}
	if entries, _ := os.ReadDir(outside); len(entries) != 2 {
		t.Errorf("the linked folder has %d entries, want 2", len(entries))
	}
}

// The mark itself may be a link, or damaged: a link is left alone with its folder, damage starts the week anew.
func TestAMarkThatIsNoMarkDeletesNothing(t *testing.T) {
	f := newRemovedFixture(t)
	target := filepath.Join(t.TempDir(), "target")
	if err := os.WriteFile(target, []byte("not ours"), 0o600); err != nil {
		t.Fatal(err)
	}
	mark := f.path(f.gone.String(), removedFile)
	if err := os.Symlink(target, mark); err != nil {
		t.Fatal(err)
	}
	f.lists()
	f.days(30)
	f.kept("a link as mark")
	if raw, _ := os.ReadFile(target); string(raw) != "not ours" {
		t.Fatal("the link was followed")
	}
	if err := os.Remove(mark); err != nil {
		t.Fatal(err)
	}
	f.lists()
	f.days(6)
	if err := os.WriteFile(mark, []byte("origin=\x00\nsince=1\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	f.days(7)
	f.kept("six days after the damage")
	f.days(1)
	f.cleared("seven days after the damage")
}

// A helper holds state.lock from the store's opening to its exit, also one that outlived its Bot.
func TestAFolderInUseIsLeft(t *testing.T) {
	f := newRemovedFixture(t)
	lock, err := os.OpenFile(f.path(f.gone.String(), "state.lock"), os.O_RDWR, 0)
	if err != nil {
		t.Fatal(err)
	}
	if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_EX); err != nil {
		t.Fatal(err)
	}
	f.lists()
	f.days(10)
	f.kept("while a helper holds the store")
	_ = lock.Close()
	f.days(1)
	f.cleared("after the helper's exit")
}

// What is not a file is not the Bot's: it stays, is said once, and the rest is gone.
func TestAFolderWithSomethingElseInItIsReported(t *testing.T) {
	f := newRemovedFixture(t)
	if err := os.Mkdir(f.path(f.gone.String(), "photos"), 0o700); err != nil {
		t.Fatal(err)
	}
	f.lists()
	f.days(9)
	if f.has(f.gone.String(), "database.key") || f.has(f.gone.String(), "state.db") || !f.has(f.gone.String(), "photos") {
		t.Fatal("want the key and store gone and the folder inside left")
	}
	if n := strings.Count(f.journal.String(), "error_class=state_not_deleted"); n != 1 {
		t.Fatalf("reported %d times: %s", n, f.journal.String())
	}
}

// With nothing to wait for the tick sends nothing; with a removed installation it asks once a day.
func TestTheTickAsksOnceADay(t *testing.T) {
	f := newRemovedFixture(t)
	calls := 0
	listed := rows(f.stays, f.gone)
	f.list = func(context.Context) ([]client.Installation, error) {
		calls++
		return listed, nil
	}
	tick := func(d time.Duration) {
		t.Helper()
		for end := f.at.Add(d); f.at.Before(end); f.at = f.at.Add(10 * time.Second) {
			if err := f.maintain(t.Context()); err != nil {
				t.Fatal(err)
			}
		}
	}
	f.observe(t.Context(), listed)
	tick(3 * testDay)
	if calls != 0 {
		t.Fatalf("%d lists with every folder listed, want none", calls)
	}
	listed = rows(f.stays)
	f.lists()
	tick(7*testDay + time.Hour)
	if calls != 7 {
		t.Fatalf("%d lists in seven days, want 7", calls)
	}
	f.cleared("a quiet Bot after seven days")
	tick(3 * testDay)
	if calls != 7 {
		t.Fatalf("%d more lists after the folder went", calls-7)
	}
	var none *removedInstallations
	none.observe(t.Context(), nil)
	if err := none.maintain(t.Context()); err != nil {
		t.Fatal(err)
	}
}

// The whole way, for an instance with one server, against the host's own routes: the Bot is there, it is removed, and a
// week of passes later its state directory is empty.
func TestFromRemovalToAnEmptyStateDirectory(t *testing.T) {
	ctx := t.Context()
	clk := clock.NewFake(time.Unix(1_800_000_000, 0))
	repo := openTestRepo(t)
	instance := store.InstanceRow{InstanceID: id.New(), ExternalSenderKeyID: id.New(), KeyHistory: []byte{1}, FrankingKeyID: id.New(), Generation: 7, PolicyVersion: 1, Created: 1}
	if err := repo.CreateInstance(ctx, instance); err != nil {
		t.Fatal(err)
	}
	owner := store.UserRow{ID: id.New(), Username: "owner", UMKPub: make([]byte, 32), SSKPub: make([]byte, 32), SigUMKSSK: make([]byte, 64), Created: 1}
	if err := repo.CreateUser(ctx, owner); err != nil {
		t.Fatal(err)
	}
	community := id.New()
	if err := repo.CreateCommunity(ctx, store.CommunityRow{ID: community, Owner: owner.ID, Name: "c", PolicyJSON: []byte(`{}`), PolicyVersion: 1, Created: 1}); err != nil {
		t.Fatal(err)
	}
	manager := botruntime.New(repo, clk.Now)
	var credential string
	runtimeID, err := manager.Create(ctx, func(_ id.ID, token string) error { credential = token; return nil })
	if err != nil {
		t.Fatal(err)
	}
	row := store.BotInstallationRow{ID: id.New(), CommunityID: community, RuntimeID: &runtimeID, State: store.BotInstallationReady, Revision: 1, ApprovedBy: owner.ID, ApprovedAt: 1, Created: 1, Updated: 1}
	if err := repo.CreateBotInstallation(ctx, row); err != nil {
		t.Fatal(err)
	}
	mux := server.NewMux()
	cfg := dillaconfig.Default()
	cfg.Instance.Domain = "chat.example"
	api.Register(mux, api.Deps{Repo: repo, Clock: clk, Log: slog.New(slog.DiscardHandler), Instance: instance, Config: cfg, BotRuntime: manager,
		Sessions: auth.NewSessions(repo, clk, cfg.Auth.Session, instance.InstanceID, instance.Generation), ExternalSenderPub: make([]byte, 32)})
	bot, err := client.New(client.Config{BaseURL: "https://example.invalid", InstanceID: instance.InstanceID,
		HTTPClient: &http.Client{Transport: runtimeRoundTripper(func(r *http.Request) (*http.Response, error) {
			rec := httptest.NewRecorder()
			rec.Header().Set("X-Dilla-Generation", "7") // dillad's generationHeader, around every route
			mux.ServeHTTP(rec, r)
			return rec.Result(), nil
		})}})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := bot.Discover(ctx); err != nil {
		t.Fatal(err)
	}
	runtime, err := bot.Runtime(credential)
	if err != nil {
		t.Fatal(err)
	}
	logger := slog.New(slog.DiscardHandler)
	r := newBotGatewayRuntime(ctx, bot, false, logger)
	defer r.Close()
	registry := newMusicQueueRegistry()
	defer func() { _ = registry.Close() }()
	stateDir := t.TempDir()
	if err := os.Chmod(stateDir, 0o700); err != nil {
		t.Fatal(err)
	}
	botCfg := config{StateDir: stateDir, InstanceID: instance.InstanceID, HelperExecutable: filepath.Join(t.TempDir(), "none")}
	r.removed = watchRemovedInstallations(botCfg, bot, runtime, []byte(credential), logger)
	r.removed.now = clk.Now
	pass := func() {
		t.Helper()
		// Without a helper the installation's own part of a pass fails; its folder and key are made before that.
		_ = reconcile(ctx, botCfg, bot, runtime, nil, registry, r, newRuntimeStatusTracker("test"), logger, nil)
		r.starts.wg.Wait()
	}
	folder := filepath.Join(stateDir, row.ID.String())
	pass()
	if _, err := os.Stat(filepath.Join(folder, "database.key")); err != nil {
		t.Fatalf("the Bot made no state: %v", err)
	}
	if err := os.WriteFile(filepath.Join(folder, "state.db"), []byte("words"), 0o600); err != nil {
		t.Fatal(err)
	}
	clk.Advance(testDay)
	pass()
	at := clk.Now().Unix()
	row.State, row.Revision, row.Updated, row.RemovedAt = store.BotInstallationDisabled, 2, at, &at
	if err := repo.Tx(ctx, func(tx store.Repository) error { return tx.UpdateBotInstallation(ctx, row.ID, 1, row) }); err != nil {
		t.Fatal(err)
	}
	for range 7 {
		pass()
		if _, err := os.Stat(filepath.Join(folder, "state.db")); err != nil {
			t.Fatalf("the folder went early: %v", err)
		}
		clk.Advance(testDay)
	}
	pass()
	if left, err := os.ReadDir(stateDir); err != nil || len(left) != 0 {
		t.Fatalf("%d entries left in the state directory, want none; %v", len(left), err)
	}
}

func openTestRepo(t *testing.T) store.Repository {
	t.Helper()
	path := filepath.Join(t.TempDir(), "host.db")
	write, err := sqlite.OpenWrite(path)
	if err != nil {
		t.Fatal(err)
	}
	provider, err := goose.NewProvider(goose.DialectSQLite3, write, migrations.FS)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := provider.Up(t.Context()); err != nil {
		t.Fatal(err)
	}
	read, err := sqlite.OpenRead(path)
	if err != nil {
		t.Fatal(err)
	}
	repo := sqlite.New(write, read)
	t.Cleanup(func() { _ = repo.Close() })
	return repo
}
