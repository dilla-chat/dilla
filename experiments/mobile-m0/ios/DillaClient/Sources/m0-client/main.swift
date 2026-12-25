// area: none
// The client under test on a computer: scripts/check-b.mjs says what it reads and answers.
import DillaClient
import Foundation

/// A failure of this program's own, as a code.
struct Failure: Error { let code: String }

FileHandle.standardError.write(Data("m0-client: not built yet, signing in is proved by its tests\n".utf8))
exit(2)
