package claude

import (
	"context"
	"encoding/json"
	"slices"

	"github.com/syurodev/fugue/internal/vendor"
)

// The reasoning effort of a Claude session (vendor-runtime §7.2). The CLI
// answers apply_flag_settings with success even when the level does not change
// (an unknown value, CLAUDE_CODE_EFFORT_LEVEL), so only the level get_settings
// reads back counts.
const (
	controlApplyFlagSettings = "apply_flag_settings"
	controlGetSettings       = "get_settings"
	effortRequestIDPrefix    = "req-effort-"
)

type wireApplyFlagSettings struct {
	Subtype  string           `json:"subtype"`
	Settings wireFlagSettings `json:"settings"`
}

// wireFlagSettings sends null to go back to the model's default.
type wireFlagSettings struct {
	EffortLevel *string `json:"effortLevel"`
}

type wireAppliedSettings struct {
	Applied *struct {
		Effort string `json:"effort"`
	} `json:"applied"`
}

var _ vendor.EffortSwitcher = (*Session)(nil)

// SetEffort applies effort on the running session and returns the level to
// record: the one read back, or empty for the default.
func (s *Session) SetEffort(ctx context.Context, effort string) (string, error) {
	if err := validateEffort(effort); err != nil {
		return "", vendor.ErrInvalidEffort
	}
	before, err := s.appliedEffort(ctx)
	if err != nil {
		return "", err
	}
	if applyErr := s.applyEffort(ctx, effort); applyErr != nil {
		return "", applyErr
	}
	after, err := s.appliedEffort(ctx)
	if err != nil {
		return "", err
	}
	switch {
	case effort == "" || after == effort:
		s.storeEffort(effort)
		return effort, nil
	case after != before && slices.Contains(vendor.CapabilityEfforts(true, nil), after):
		// The CLI capped the level to what the model takes.
		s.storeEffort(after)
		return after, nil
	}
	// The flag layer may still hold the refused value: send the old one again.
	if err := s.applyEffort(ctx, s.currentEffort()); err != nil {
		return "", err
	}
	return "", vendor.ErrEffortSwitchUnsupported
}

func (s *Session) currentEffort() string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.effort
}

func (s *Session) storeEffort(effort string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.effort = effort
}

func (s *Session) applyEffort(ctx context.Context, effort string) error {
	var level *string
	if effort != "" {
		level = &effort
	}
	_, err := s.effortControl(ctx, wireApplyFlagSettings{Subtype: controlApplyFlagSettings, Settings: wireFlagSettings{EffortLevel: level}})
	return err
}

func (s *Session) appliedEffort(ctx context.Context) (string, error) {
	got, err := s.effortControl(ctx, wireControlSubtype{Subtype: controlGetSettings})
	if err != nil {
		return "", err
	}
	var settings wireAppliedSettings
	if json.Unmarshal(got.payload.raw, &settings) != nil || settings.Applied == nil {
		return "", vendor.ErrEffortSwitchUnsupported
	}
	return settings.Applied.Effort, nil
}

// effortControl sends one control request; a CLI that does not know it refuses.
func (s *Session) effortControl(ctx context.Context, request any) (controlAnswer, error) {
	answer, err := s.sendControl(ctx, effortRequestIDPrefix, request)
	if err != nil {
		return controlAnswer{}, err
	}
	got, err := s.awaitControl(ctx, answer, "effort change")
	if err != nil {
		return controlAnswer{}, err
	}
	if got.resp.Subtype != controlResponseSuccess {
		return controlAnswer{}, vendor.ErrEffortSwitchUnsupported
	}
	return got, nil
}
