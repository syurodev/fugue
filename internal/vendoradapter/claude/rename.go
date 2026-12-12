package claude

// The rename_session control request (FUG-189, vendor-runtime §5.1.1): the
// user's own name for a session, sent to the CLI so the name its own session
// list shows matches Fugue's. The title goes through the same sanitiser as a
// title read from the vendor, so what reaches stdin is one plain line, and the
// CLI echoes the accepted name back as system/session_title_changed, which the
// normalizer already turns into Observation.Title. Only the user's name is
// ever sent: never a model-written one.

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	controlRenameSession = "rename_session"
	renameRequestPrefix  = "req-rename-"
	// renameSourceHost tells the CLI the user chose the name in the hosting
	// application, which it counts as a user rename (and never overwrites with
	// its own generated title).
	renameSourceHost = "host"
)

type wireRenameSessionRequest struct {
	Subtype string `json:"subtype"`
	Title   string `json:"title"`
	Source  string `json:"source"`
}

// RenameSession names the running Claude session. A title that is empty after
// sanitising is refused before it reaches the vendor (the CLI rejects an empty
// one). The rename counts only on the vendor's success answer; its error text
// never leaves the adapter.
func (s *Session) RenameSession(ctx context.Context, title string) error {
	clean := vendor.SanitizeTitle(title)
	if clean == "" {
		return errcode.New(errcode.InvalidArgument, "claude: session title is empty")
	}
	answer, err := s.sendControl(ctx, renameRequestPrefix, wireRenameSessionRequest{
		Subtype: controlRenameSession,
		Title:   clean,
		Source:  renameSourceHost,
	})
	if err != nil {
		return err
	}
	got, err := s.awaitControl(ctx, answer, "session rename")
	if err != nil {
		return err
	}
	if got.resp.Subtype != controlResponseSuccess {
		return errcode.New(errcode.FailedPrecondition, "claude refused the session rename")
	}
	return nil
}
