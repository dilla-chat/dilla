package dillad

import "context"

// Sweep is one run of the maintenance tick, for the tests outside the package.
func Sweep(ctx context.Context, s *Server) { s.sweep(ctx) }
