package config_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/dilla-chat/dilla/internal/config"
)

// Part C wave 3: backups.archive_quota_bytes_per_user bounds one user's archive (backup kinds 2 and
// 3). It defaults to 2 GiB, or to blobs.store_max_bytes when that is set and smaller (Ruling R43:
// an upgrade never stops dillad from starting). 0 turns it off, a negative quota is refused, and a
// written quota larger than a set blobs.store_max_bytes is refused: no user could ever reach it, so
// the operator meant something else.
func TestArchiveQuotaValidates(t *testing.T) {
	if got := config.Default().Backups.ArchiveQuotaBytesPerUser; got != 2<<30 {
		t.Fatalf("backups.archive_quota_bytes_per_user default = %d, want 2 GiB", got)
	}
	body, err := os.ReadFile("testdata/minimal.toml")
	if err != nil {
		t.Fatal(err)
	}
	c, err := loadTestdata(t, "legacy-generated.toml")
	if err != nil {
		t.Fatalf("Load: %v", err)
	}
	if c.Backups.ArchiveQuotaBytesPerUser != 2<<30 {
		t.Fatalf("a file without the key = %d, want the default", c.Backups.ArchiveQuotaBytesPerUser)
	}
	dir := t.TempDir()
	writeSecrets(t, dir)
	t.Chdir(dir)
	path := filepath.Join(dir, "dilla.toml")
	// quota "" is a file without the key; want is the loaded quota when valid.
	for _, tc := range []struct {
		quota, storeMax string
		valid           bool
		want            int64
		says            string
	}{
		{quota: "0", valid: true, want: 0},
		{quota: "1", valid: true, want: 1},
		{quota: "1073741824", valid: true, want: 1 << 30},
		{quota: "-1", says: "backups.archive_quota_bytes_per_user"},
		{quota: "1000", storeMax: "1000", valid: true, want: 1000},
		{quota: "1001", storeMax: "1000", says: "blobs.store_max_bytes"},
		{quota: "0", storeMax: "1000", valid: true, want: 0},
		{quota: "1099511627776", storeMax: "0", valid: true, want: 1 << 40},
		// Ruling R43: an upgrade never stops dillad from starting. Unset with a store cap under
		// 2 GiB, the quota is the cap; unset with no cap or a larger one, 2 GiB.
		{quota: "", storeMax: "1073741824", valid: true, want: 1 << 30},
		{quota: "", valid: true, want: 2 << 30},
		{quota: "", storeMax: "0", valid: true, want: 2 << 30},
		{quota: "", storeMax: "4294967296", valid: true, want: 2 << 30},
		// An explicit value above the cap is the operator's mistake, and refused.
		{quota: "2147483648", storeMax: "1073741824", says: "blobs.store_max_bytes"},
	} {
		file := append([]byte{}, body...)
		if tc.quota != "" {
			file = append(file, []byte("\n[backups]\narchive_quota_bytes_per_user = "+tc.quota+"\n")...)
		}
		if tc.storeMax != "" {
			file = append(file, []byte("\n[blobs]\nstore_max_bytes = "+tc.storeMax+"\n")...)
		}
		if err := os.WriteFile(path, file, 0o600); err != nil {
			t.Fatal(err)
		}
		c, err := config.Load(path)
		if (err == nil) != tc.valid {
			t.Fatalf("archive quota %q (store max %q): valid = %v, error %v", tc.quota, tc.storeMax, tc.valid, err)
		}
		if !tc.valid && !strings.Contains(err.Error(), tc.says) {
			t.Fatalf("archive quota %q (store max %q): error %q does not name %s", tc.quota, tc.storeMax, err, tc.says)
		}
		if tc.valid && c.Backups.ArchiveQuotaBytesPerUser != tc.want {
			t.Fatalf("archive quota %q (store max %q) loaded as %d, want %d", tc.quota, tc.storeMax, c.Backups.ArchiveQuotaBytesPerUser, tc.want)
		}
	}
}

// Part C wave 4 (Task 20): the [history] section bounds history requests (protocol/09 § History).
// Every key defaults as shipped and must be at least 1: a zero claim lifetime or limit would make
// every claim fail.
func TestHistoryLimitsValidate(t *testing.T) {
	h := config.Default().History
	if h.ClaimSeconds != 600 || h.MaxClaimsPerChannel != 2 || h.SharesPerDay != 20 || h.ShareBytesPerDay != 256<<20 {
		t.Fatalf("history defaults = %+v, want 600 s, 2 claims, 20 shares and 256 MiB", h)
	}
	body, err := os.ReadFile("testdata/minimal.toml")
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	writeSecrets(t, dir)
	t.Chdir(dir)
	path := filepath.Join(dir, "dilla.toml")
	for _, tc := range []struct {
		section string
		valid   bool
		says    string
	}{
		{section: "claim_seconds = 60\nmax_claims_per_channel = 5\nshares_per_day = 1\nshare_bytes_per_day = 1048576", valid: true},
		{section: "claim_seconds = 0", says: "history.claim_seconds"},
		{section: "max_claims_per_channel = 0", says: "history.max_claims_per_channel"},
		{section: "shares_per_day = -1", says: "history.shares_per_day"},
		{section: "share_bytes_per_day = 0", says: "history.share_bytes_per_day"},
	} {
		file := append(append([]byte{}, body...), []byte("\n[history]\n"+tc.section+"\n")...)
		if err := os.WriteFile(path, file, 0o600); err != nil {
			t.Fatal(err)
		}
		c, err := config.Load(path)
		if (err == nil) != tc.valid {
			t.Fatalf("[history] %q: valid = %v, error %v", tc.section, tc.valid, err)
		}
		if !tc.valid && !strings.Contains(err.Error(), tc.says) {
			t.Fatalf("[history] %q: error %q does not name %s", tc.section, err, tc.says)
		}
		if tc.valid && (c.History.ClaimSeconds != 60 || c.History.MaxClaimsPerChannel != 5 || c.History.SharesPerDay != 1 ||
			c.History.ShareBytesPerDay != 1<<20) {
			t.Fatalf("[history] loaded as %+v", c.History)
		}
	}
}
