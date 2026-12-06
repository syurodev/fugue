package claude

// Outbound control requests beyond the permission mode (FUG-187,
// vendor-runtime §5.1): set_model switches the model of the running session
// and get_context_usage reads the /context breakdown. Both reuse the
// controlWaiters routing of mode.go, wait on the vendor's own answer and
// never echo the vendor's error text. They stay methods of the Claude session:
// Codex and AGY have no such control channel and their adapters are unchanged.

import (
	"context"
	"encoding/json"
	"math"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	controlSetModel        = "set_model"
	controlGetContextUsage = "get_context_usage"
	modelRequestIDPrefix   = "req-model-"
	usageRequestIDPrefix   = "req-usage-"
	// controlAnswerTimeout bounds both requests; get_context_usage can make a
	// token-count API call on the CLI side, so it stays under the §13 budget
	// but above a local round trip.
	controlAnswerTimeout = 5 * time.Second
)

// ContextUsage is the /context breakdown the vendor reports for the running
// session (get_context_usage, claude 2.1.257+): the model, the tokens in the
// window, the window's size and fill percentage, the per-category breakdown,
// and the auto-compact threshold when auto-compact is on.
type ContextUsage struct {
	Model              string
	UsedTokens         int64
	WindowTokens       int64
	Percentage         float64
	Categories         []ContextUsageCategory
	AutoCompactEnabled bool
	AutoCompactAt      int64
}

// ContextUsageCategory is one row of the breakdown: what the tokens are for.
type ContextUsageCategory struct {
	Name     string
	Tokens   int64
	Deferred bool
}

// controlPayload is what an answer to an adapter-sent control request carries
// beyond the permission mode: the model echo of set_model, the context
// breakdown of get_context_usage and the raw inner payload the later
// controls (mcp answers, interrupt receipt) read field by field. It travels
// from the normalizer's decode to the session's routing by request id.
type controlPayload struct {
	model string
	usage *ContextUsage
	raw   json.RawMessage
}

// maxContextUsageCategories bounds the vendor's untrusted category list: a
// breakdown is for a display, not for a catalog dump.
const maxContextUsageCategories = 64

// controlPayloadOf extracts what the adapter's own requests read from an
// answer payload. A success with no usable window — the numbers the vendor
// did not fill or filled with negatives — carries no usage, and the caller
// fails typed on it. A payload the typed decode cannot read still keeps its
// raw bytes for the controls that read fewer fields.
func controlPayloadOf(raw json.RawMessage) controlPayload {
	payload := controlPayload{raw: raw}
	if len(raw) == 0 {
		return payload
	}
	var typed wireControlPayload
	if json.Unmarshal(raw, &typed) != nil {
		return payload
	}
	payload.model = typed.Model
	if typed.TotalTokens >= 0 && typed.RawMaxTokens >= 0 && typed.MaxTokens >= 0 && typed.TotalTokens+typed.RawMaxTokens+typed.MaxTokens > 0 {
		payload.usage = contextUsageOf(&typed)
	}
	return payload
}

// contextUsageOf maps the wire numbers onto the typed breakdown: the raw
// window wins over the effective one, an absent percentage is derived, and a
// row without a name is dropped.
func contextUsageOf(p *wireControlPayload) *ContextUsage {
	window := p.RawMaxTokens
	if window == 0 {
		window = p.MaxTokens
	}
	percentage := p.Percentage
	if percentage == 0 && window > 0 {
		percentage = math.Round(float64(p.TotalTokens) / float64(window) * 100)
	}
	categories := make([]ContextUsageCategory, 0, len(p.Categories))
	for _, c := range p.Categories {
		if len(categories) >= maxContextUsageCategories || c.Name == "" {
			continue
		}
		categories = append(categories, ContextUsageCategory{Name: c.Name, Tokens: c.Tokens, Deferred: c.IsDeferred})
	}
	return &ContextUsage{
		Model:              p.Model,
		UsedTokens:         p.TotalTokens,
		WindowTokens:       window,
		Percentage:         percentage,
		Categories:         categories,
		AutoCompactEnabled: p.IsAutoCompactEnabled,
		AutoCompactAt:      p.AutoCompactThreshold,
	}
}

// rememberControlData stores an answer's decoded payload for the routing that
// follows it in the same read; it runs under the normalizer lock.
func (n *Normalizer) rememberControlData(id string, payload controlPayload) {
	if n.controlData == nil {
		n.controlData = map[string]controlPayload{}
	}
	n.controlData[id] = payload
}

// takeControlData removes and returns the payload stored for a request id.
func (n *Normalizer) takeControlData(id string) controlPayload {
	n.mu.Lock()
	defer n.mu.Unlock()
	payload := n.controlData[id]
	delete(n.controlData, id)
	return payload
}

type wireSetModelRequest struct {
	Subtype string `json:"subtype"`
	Model   string `json:"model,omitempty"`
}

type wireControlEnvelope struct {
	Type      string `json:"type"`
	RequestID string `json:"request_id"`
	Request   any    `json:"request"`
}

// SetModel switches the model of the running Claude session through the
// vendor's own set_model control request. The empty model is the vendor's
// reset to the account default (the SDK's setModel(undefined)); its field is
// omitted so the CLI resets instead of rejecting a blank name. The change
// counts only on the vendor's success answer; the vendor's error text never
// leaves the adapter.
func (s *Session) SetModel(ctx context.Context, model string) error {
	if err := validateModel(model); err != nil {
		return err
	}
	answer, err := s.sendControl(ctx, modelRequestIDPrefix, wireSetModelRequest{
		Subtype: controlSetModel,
		Model:   model,
	})
	if err != nil {
		return err
	}
	got, err := s.awaitControl(ctx, answer, "model change")
	if err != nil {
		return err
	}
	if got.resp.Subtype != controlResponseSuccess {
		return errcode.New(errcode.FailedPrecondition, "claude refused the model change")
	}
	return nil
}

// ContextUsage asks the running session for its /context breakdown. An older
// CLI that refuses the request fails typed, and so does a success without a
// usable breakdown; both leave the display empty rather than guessing.
func (s *Session) ContextUsage(ctx context.Context) (ContextUsage, error) {
	answer, err := s.sendControl(ctx, usageRequestIDPrefix, wireControlSubtype{
		Subtype: controlGetContextUsage,
	})
	if err != nil {
		return ContextUsage{}, err
	}
	got, err := s.awaitControl(ctx, answer, "context usage request")
	if err != nil {
		return ContextUsage{}, err
	}
	if got.resp.Subtype != controlResponseSuccess {
		return ContextUsage{}, errcode.New(errcode.FailedPrecondition, "claude refused the context usage request")
	}
	if got.payload.usage == nil {
		return ContextUsage{}, errcode.New(errcode.FailedPrecondition, "claude returned no context usage")
	}
	return *got.payload.usage, nil
}

// sendControl validates the session, mints a request id, encodes the request
// and writes it; the caller then waits on the returned answer channel.
func (s *Session) sendControl(ctx context.Context, prefix string, request any) (<-chan controlAnswer, error) {
	s.mu.Lock()
	closed := s.state == stateClosed
	s.mu.Unlock()
	if closed {
		return nil, s.closedErr()
	}
	suffix, err := s.idGen.NewID()
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "generate control request id", err)
	}
	id := prefix + suffix
	raw, err := json.Marshal(wireControlEnvelope{
		Type:      controlRequestFrame,
		RequestID: id,
		Request:   request,
	})
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode control request", err)
	}
	answer := s.registerControlWaiter(id)
	if err := s.writeControl(ctx, raw, controlRequestFrame); err != nil {
		s.dropControlWaiter(id)
		return nil, err
	}
	return answer, nil
}

// awaitControl waits for the vendor's answer to an adapter-sent request: the
// typed deadline and the session's closure end the wait like a mode switch.
func (s *Session) awaitControl(ctx context.Context, answer <-chan controlAnswer, what string) (controlAnswer, error) {
	return s.awaitControlFor(ctx, answer, controlAnswerTimeout, what)
}

func (s *Session) awaitControlFor(ctx context.Context, answer <-chan controlAnswer, timeout time.Duration, what string) (controlAnswer, error) {
	timer := s.clock.NewTimer(timeout)
	defer timer.Stop()
	select {
	case got := <-answer:
		return got, nil
	case <-timer.C():
		return controlAnswer{}, errcode.New(errcode.DeadlineExceeded, "claude did not answer the "+what)
	case <-s.closeNotify:
		return controlAnswer{}, s.closedErr()
	case <-ctx.Done():
		return controlAnswer{}, errcode.Wrap(errcode.Canceled, what+" canceled", ctx.Err())
	}
}
