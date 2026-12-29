package store

import "time"

const (
	// keyPackageUse is what a KeyPackage must have left when it is taken: longer than the 24 hours an
	// Add stays outstanding, so it does not end before the commit that carries it.
	keyPackageUse = 25 * time.Hour
	// keyPackageStock is what it must have left to be published and counted. A device tops up by that
	// count, so it has new packages days before its old ones can no longer be taken.
	keyPackageStock = 7 * 24 * time.Hour
)

// KeyPackageTakeable is the time (unix seconds) that a KeyPackage taken now must outlive.
func KeyPackageTakeable(now int64) int64 { return now + int64(keyPackageUse/time.Second) }

// KeyPackageStocked is the time (unix seconds) that a KeyPackage published or counted now must outlive.
func KeyPackageStocked(now int64) int64 { return now + int64(keyPackageStock/time.Second) }
