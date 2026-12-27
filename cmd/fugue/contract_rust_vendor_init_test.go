package main

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1/vendorsv1connect"
)

// initReleasePipe is the pipe beside the workspace at which a scripted vendor
// holds its init line back.
const initReleasePipe = "contract-init-release"

// contractInit is the init line of one vendor process. A host reads that line
// beside the start it answers, so an answer held the resume handle, and the
// records of the first turn held the mode, or not, by timing on both hosts. A
// held line is printed when the case releases it, and at the latest at the first
// prompt. Until then the handshake is the answer to the initialize request.
type contractInit struct {
	once    sync.Once
	printed atomic.Bool
}

func startContractInit(ctx context.Context, args []string) *contractInit {
	i := &contractInit{}
	// A model listing is no session: it has no init line to hold, and a pipe it
	// read would pass for the session's.
	if slices.Contains(args, listingArg) {
		reportListingDir()
		i.printed.Store(true)
		return i
	}
	if !flagged(initReleasePipe) {
		i.print()
		return i
	}
	supervise.Go(ctx, "test.init-release", func(context.Context) error {
		// Opening a pipe to read waits for its writer, the case.
		pipe, err := os.Open(besideWorkspace(initReleasePipe))
		if err != nil {
			return fmt.Errorf("open the release pipe: %w", err)
		}
		i.print()
		return pipe.Close()
	})
	return i
}

func (i *contractInit) print() {
	i.once.Do(func() {
		i.printed.Store(true)
		emitFailureUXLine(strings.TrimSuffix(fakeE2EInitLine, "\n"))
	})
}

// answers reports whether it has answered line, which a held init line asks for:
// the handshake, and the mode a resume, which knows none yet, asks to set.
func (i *contractInit) answers(line string) bool {
	if i.printed.Load() {
		return false
	}
	if !isControlRequestLine(line) {
		i.print()
		return false
	}
	var request contractControlRequest
	if json.Unmarshal([]byte(line), &request) != nil {
		return false
	}
	body := `{}`
	switch request.Request.Subtype {
	case "initialize":
	case "set_permission_mode":
		body = `{"mode":` + quoted(request.Request.Mode) + `}`
	default:
		return false
	}
	emitFailureUXLine(`{"type":"control_response","response":{"subtype":"success","request_id":` +
		quoted(request.ID) + `,"response":` + body + `}}`)
	return true
}

// listingDirFile is where a model listing leaves, in the vendor's home, the
// directory it runs in and the mode of that directory.
const listingDirFile = "listing-dir"

func reportListingDir() {
	dir, err := os.Getwd()
	if err != nil {
		return
	}
	info, err := os.Stat(dir)
	if err != nil {
		return
	}
	home, err := os.UserHomeDir()
	if err != nil {
		return
	}
	// Renamed into place, so that a case never reads half of it. A report that
	// is not written fails the case, which waits for it.
	file := filepath.Join(home, listingDirFile)
	if err := os.WriteFile(file+".new", []byte(dir+"\n"+info.Mode().Perm().String()), 0o600); err != nil {
		return
	}
	if err := os.Rename(file+".new", file); err != nil {
		return
	}
}

// expectPrivateListingDir requires that the host listed the models in its own
// directory of the data directory, which only the user can enter.
func (h *contractHost) expectPrivateListingDir() {
	h.t.Helper()
	// The home the host was given, beside its data directory.
	file := filepath.Join(filepath.Dir(h.dataDir), "h", listingDirFile)
	var reported []byte
	testutil.Poll(h.t, "a model listing to report its directory", func() bool {
		h.bounded()
		var err error
		reported, err = os.ReadFile(filepath.Clean(file))
		return err == nil
	})
	data, err := filepath.EvalSymlinks(h.dataDir)
	if err != nil {
		h.t.Fatalf("resolve the data directory: %v", err)
	}
	if want := filepath.Join(data, "vendor-listing") + "\n-rwx------"; string(reported) != want {
		h.t.Fatalf("the %s host listed the models in %q, want %q", h.kind, reported, want)
	}
}

// releaseInit has the vendor of the session just started print its init line,
// and waits for the host to have taken it: what is asked next comes after it.
func (h *contractHost) releaseInit(client vendorsv1connect.VendorServiceClient) {
	h.t.Helper()
	pipe := filepath.Join(filepath.Dir(h.dataDir), initReleasePipe)
	testutil.Poll(h.t, "the vendor to wait for its release", func() bool {
		// Without a reader yet, this fails at once instead of waiting.
		f, err := os.OpenFile(filepath.Clean(pipe), os.O_WRONLY|syscall.O_NONBLOCK, 0)
		return err == nil && f.Close() == nil
	})
	// Both hosts store the mode of the init line after its handle.
	testutil.Poll(h.t, "the session to be resumable and to have its mode", func() bool {
		h.bounded()
		res, err := client.ListSessions(h.context(), connect.NewRequest(&vendorsv1.ListSessionsRequest{}))
		if err != nil || len(res.Msg.GetSessions()) != 1 {
			return false
		}
		session := res.Msg.GetSessions()[0]
		return session.GetResumable() && session.GetPermissionMode() != ""
	})
}
