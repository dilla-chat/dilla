// When this program's own initialisers run: every library is loaded by then, and has run its own.
#include <sys/time.h>

static double loaded;

__attribute__((constructor)) static void mark(void) {
  struct timeval now;
  gettimeofday(&now, 0);
  loaded = now.tv_sec * 1000.0 + now.tv_usec / 1000.0;
}

double probe_loaded(void) { return loaded; }
