package agy

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

// The model and effort of a start profile, set through config options after
// session/new or session/load.

func (s *Session) applyProfileConfigOptions(
	ctx context.Context,
	timer clock.Timer,
	readerErrCh <-chan error,
	acpSessionID string,
	spec *vendor.StartSpec,
) error {
	if spec.Model != "" {
		frame, err := s.callHandshakeRPC(ctx, timer, readerErrCh, MethodSessionSetConfigOption, SessionSetConfigOptionParams{
			SessionID: acpSessionID,
			ConfigID:  "model",
			Value:     spec.Model,
		})
		if err != nil {
			return err
		}
		s.adoptConfigOptions(&frame)
	}
	if spec.ResumeSessionID == "" {
		// The value a new session opens with is what "Auto" goes back to.
		s.rememberDefaultEffort()
	}
	if spec.Effort == "" {
		return nil
	}
	return s.applyProfileEffort(ctx, timer, readerErrCh, acpSessionID, spec)
}

// applyProfileEffort sets the profile's thought_level. A model may not offer
// it: a new session is then an invalid profile, while a resumed one keeps the
// vendor's level and reports the recorded one as dropped, so the session never
// becomes impossible to resume.
func (s *Session) applyProfileEffort(
	ctx context.Context,
	timer clock.Timer,
	readerErrCh <-chan error,
	acpSessionID string,
	spec *vendor.StartSpec,
) error {
	frame, err := s.exchangeHandshake(ctx, timer, readerErrCh, MethodSessionSetConfigOption, SessionSetConfigOptionParams{
		SessionID: acpSessionID,
		ConfigID:  configThoughtLevel,
		Value:     spec.Effort,
	})
	switch {
	case err != nil:
		return err
	case frame.Error == nil:
		s.adoptConfigOptions(&frame)
		return nil
	case spec.ResumeSessionID == "":
		s.cleanupStartup(ctx)
		return errcode.New(errcode.VendorInvalidProfile, "a session profile value is not allowed")
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	s.effortDropped = true
	return nil
}
