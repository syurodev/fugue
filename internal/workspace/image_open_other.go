//go:build !unix

package workspace

import "os"

// imageOpenFlags has no O_NOFOLLOW here; os.Root still confines symlinks to the zone.
const imageOpenFlags = os.O_RDONLY
