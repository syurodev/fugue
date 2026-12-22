package agy

import (
	"context"
	"encoding/json"
	"slices"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

// The reasoning effort of an agy session (vendor-runtime §7.2): the ACP config
// option thought_level, changed with session/set_config_option, whose answer
// carries the options with the value now in effect.
const configThoughtLevel = "thought_level"

var (
	_ vendor.EffortSwitcher = (*Session)(nil)
	_ vendor.EffortLister   = (*Session)(nil)
)

func thoughtLevel(options []ConfigOption) (current string, offered []string) {
	i := slices.IndexFunc(options, func(o ConfigOption) bool { return o.ID == configThoughtLevel })
	if i < 0 {
		return "", nil
	}
	if json.Unmarshal(options[i].CurrentValue, &current) != nil {
		current = ""
	}
	raw := make([]string, 0, len(options[i].Options))
	for _, o := range options[i].Options {
		raw = append(raw, o.Value)
	}
	return current, vendor.NormalizeEfforts(raw)
}

func (s *Session) rememberDefaultEffort() {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.defaultEffort, _ = thoughtLevel(s.configOptions)
}

// adoptConfigOptions keeps the options a set_config_option answer reports:
// they follow the model the session now runs.
func (s *Session) adoptConfigOptions(frame *Frame) {
	var result struct {
		ConfigOptions []ConfigOption `json:"configOptions"`
	}
	if json.Unmarshal(frame.Result, &result) != nil {
		return
	}
	if _, offered := thoughtLevel(result.ConfigOptions); offered == nil {
		return
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	s.configOptions = result.ConfigOptions
}

// EffortDropped reports a resume that could not restore the recorded effort.
func (s *Session) EffortDropped() bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.effortDropped
}

// AutoEffortAvailable is false for a loaded session, whose opening value is
// unknown.
func (s *Session) AutoEffortAvailable() bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.defaultEffort != ""
}

// AvailableEfforts returns the levels this session's thought_level offers.
func (s *Session) AvailableEfforts() []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	_, offered := thoughtLevel(s.configOptions)
	return offered
}

// SetEffort sets thought_level and counts it only when the answer reports the
// value asked for. The empty effort goes back to the session's opening value.
func (s *Session) SetEffort(ctx context.Context, effort string) (string, error) {
	s.mu.Lock()
	closed, acpSID, value := s.state == stateClosed, s.acpSessionID, effort
	if value == "" {
		value = s.defaultEffort
	}
	s.mu.Unlock()
	if closed {
		return "", s.closedErr()
	}
	if value == "" {
		return "", vendor.ErrEffortSwitchUnsupported
	}
	ch, cid, raw, err := s.prepareRPC(MethodSessionSetConfigOption, SessionSetConfigOptionParams{
		SessionID: acpSID, ConfigID: configThoughtLevel, Value: value,
	})
	if err != nil {
		return "", err
	}
	defer s.removePendingRPC(cid)
	if writeErr := s.writeRawLine(ctx, raw); writeErr != nil {
		return "", writeErr
	}
	timer := s.clock.NewTimer(modeSwitchTimeout)
	defer timer.Stop()
	select {
	case frame := <-ch:
		return effort, s.adoptThoughtLevel(&frame, value)
	case <-timer.C():
		return "", errcode.New(errcode.DeadlineExceeded, "agy did not answer the effort change")
	case <-s.closeNotify:
		return "", s.closedErr()
	case <-ctx.Done():
		return "", errcode.Wrap(errcode.Canceled, "effort change canceled", ctx.Err())
	}
}

// adoptThoughtLevel keeps the answered options; a refusal or another value
// leaves the previous level, and agy's error text stays in the adapter.
func (s *Session) adoptThoughtLevel(frame *Frame, asked string) error {
	var result struct {
		ConfigOptions []ConfigOption `json:"configOptions"`
	}
	if frame.Error != nil || json.Unmarshal(frame.Result, &result) != nil {
		return vendor.ErrEffortSwitchUnsupported
	}
	if current, _ := thoughtLevel(result.ConfigOptions); current != asked {
		return vendor.ErrEffortSwitchUnsupported
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	s.configOptions = result.ConfigOptions
	return nil
}
