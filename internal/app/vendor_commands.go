package app

import (
	"context"
	"strings"
	"unicode"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

// VendorCommandGroup is one command menu group, kept separate from transcript metadata.
type VendorCommandGroup struct {
	Name           string
	VendorCommands []vendor.SlashCommand
	FugueCommands  []FugueCommand
}

// FugueCommand names a host command and the roadmap item that owns its behavior.
type FugueCommand struct {
	Name, Owner string
	Available   bool
}

// Commands returns the current vendor list and the host command registry.
func (s *VendorService) Commands(ctx context.Context, principal, sessionID string) ([]VendorCommandGroup, uint64, error) {
	if err := authorizeVendor(principal); err != nil {
		return nil, 0, err
	}
	ctx, cancel := context.WithTimeout(ctx, VendorUnaryLimit)
	defer cancel()
	commands, err := s.sessions.SlashCommands(ctx, sessionID)
	if err != nil {
		return nil, 0, publicVendorError(err)
	}
	revision, err := s.store.CommandRevision(ctx, sessionID)
	if err != nil {
		return nil, 0, publicVendorError(err)
	}
	if revision < 0 {
		return nil, 0, errcode.New(errcode.Internal, "the vendor command revision is invalid")
	}
	return []VendorCommandGroup{
		{Name: "vendor", VendorCommands: commands},
		{Name: "fugue", FugueCommands: fugueCommandRegistry()},
	}, uint64(revision), nil
}

func fugueCommandRegistry() []FugueCommand {
	return []FugueCommand{
		{Name: "/fugue:team", Owner: "F11.2"},
		{Name: "/fugue:solo", Owner: "F11.2"},
		{Name: "/fugue:account", Owner: "F9.10"},
	}
}

func fugueCommandError(text string) error {
	command := strings.TrimLeftFunc(text, unicode.IsSpace)
	if !strings.HasPrefix(command, "/fugue:") {
		return nil
	}
	for _, entry := range fugueCommandRegistry() {
		if command == entry.Name {
			return errcode.New(errcode.VendorCommandUnavailable, "the /fugue: command is not available yet")
		}
	}
	return errcode.New(errcode.VendorUnknownCommand, "the /fugue: command is not available")
}
