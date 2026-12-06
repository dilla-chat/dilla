package config_test

import (
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/dilla-chat/dilla/internal/config"
)

// Part C wave 3: backups.archive_quota_bytes_per_user bounds one user's archive (backup kinds 2 and
// 3). It defaults to 2 GiB, 0 turns it off, a negative quota is refused, and a quota larger than
// blobs.store_max_bytes is refused when that is set: no user could ever reach it, so the operator
// meant something else.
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
	for _, tc := range []struct {
		quota, storeMax string
		valid           bool
		says            string
	}{
		{quota: "0", valid: true},
		{quota: "1", valid: true},
		{quota: "1073741824", valid: true},
		{quota: "-1", says: "backups.archive_quota_bytes_per_user"},
		{quota: "1000", storeMax: "1000", valid: true},
		{quota: "1001", storeMax: "1000", says: "blobs.store_max_bytes"},
		{quota: "0", storeMax: "1000", valid: true},
		{quota: "1099511627776", storeMax: "0", valid: true},
	} {
		file := append([]byte{}, body...)
		file = append(file, []byte("\n[backups]\narchive_quota_bytes_per_user = "+tc.quota+"\n")...)
		if tc.storeMax != "" {
			file = append(file, []byte("\n[blobs]\nstore_max_bytes = "+tc.storeMax+"\n")...)
		}
		if err := os.WriteFile(path, file, 0o600); err != nil {
			t.Fatal(err)
		}
		c, err := config.Load(path)
		if (err == nil) != tc.valid {
			t.Fatalf("archive quota %s (store max %q): valid = %v, error %v", tc.quota, tc.storeMax, tc.valid, err)
		}
		if !tc.valid && !strings.Contains(err.Error(), tc.says) {
			t.Fatalf("archive quota %s (store max %q): error %q does not name %s", tc.quota, tc.storeMax, err, tc.says)
		}
		if tc.valid && strconv.FormatInt(c.Backups.ArchiveQuotaBytesPerUser, 10) != tc.quota {
			t.Fatalf("archive quota %s loaded as %d", tc.quota, c.Backups.ArchiveQuotaBytesPerUser)
		}
	}
}
