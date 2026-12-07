package claude

// Live MCP server controls (FUG-188, vendor-runtime §5.1): the adapter asks
// the running CLI about its own MCP servers through the vendor's control
// channel — status, reconnect, toggle and the OAuth login pair. The answers
// are vendor data: only the fields the host reads decode, an auth URL is
// sealed in the returned struct (never logged, never echoed into an error,
// VR-05/§12), and a refusal fails typed without carrying the vendor's text.

import (
	"context"
	"encoding/json"
	"strings"
	"time"
	"unicode"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	controlMCPStatus       = "mcp_status"
	controlMCPReconnect    = "mcp_reconnect"
	controlMCPToggle       = "mcp_toggle"
	controlMCPAuthenticate = "mcp_authenticate"
	controlMCPCallbackURL  = "mcp_oauth_callback_url"
	mcpRequestIDPrefix     = "req-mcp-"
	maxMCPNameLength       = 128
	// mcpReconnectTimeout and mcpAuthTimeout follow the SDK's own budgets for
	// the slow MCP controls; the rest use the shared control answer budget.
	mcpReconnectTimeout = 30 * time.Second
	mcpAuthTimeout      = 15 * time.Second
)

// McpServerStatus is one MCP server of the running session as the vendor
// reports it: the server's own name and its connection state.
type McpServerStatus struct {
	Name   string
	Status string
}

// McpAuth is what an OAuth login attempt reports: the URL the user must open
// (untrusted, sealed here) and whether the CLI itself waits for the browser
// redirect or the host submits the callback URL.
type McpAuth struct {
	AuthURL          string
	CallbackExpected bool
}

type wireMcpServer struct {
	Name   string `json:"name"`
	Status string `json:"status"`
}

// The status list has been seen under two spellings across CLI builds; both
// decode and the first non-empty one wins.
type wireMcpStatusPayload struct {
	Servers    []wireMcpServer `json:"servers"`
	MCPServers []wireMcpServer `json:"mcpServers"`
}

type wireMcpAuthPayload struct {
	AuthURL          string `json:"authUrl"`
	CallbackExpected bool   `json:"callbackExpected"`
}

type wireMcpToggleRequest struct {
	Subtype string `json:"subtype"`
	Name    string `json:"name"`
	Enabled bool   `json:"enabled"`
}

type wireMcpNameRequest struct {
	Subtype string `json:"subtype"`
	Name    string `json:"name"`
}

type wireMcpCallbackRequest struct {
	Subtype     string `json:"subtype"`
	Name        string `json:"name"`
	CallbackURL string `json:"callbackUrl"`
}

// validateMcpName refuses an empty, oversized or control-character name: a
// server name travels in a protocol message, never as argv, but the same
// hygiene applies (§8).
func validateMcpName(name string) error {
	if name == "" || len(name) > maxMCPNameLength || strings.TrimSpace(name) == "" || IsDenylistedFlag(name) {
		return errcode.New(errcode.InvalidArgument, "claude: invalid mcp server name")
	}
	for _, r := range name {
		if unicode.IsControl(r) {
			return errcode.New(errcode.InvalidArgument, "claude: invalid mcp server name")
		}
	}
	return nil
}

// McpStatus lists the running session's MCP servers and their states.
func (s *Session) McpStatus(ctx context.Context) ([]McpServerStatus, error) {
	got, err := s.requestControl(ctx, wireControlSubtype{Subtype: controlMCPStatus}, controlAnswerTimeout, "mcp status request")
	if err != nil {
		return nil, err
	}
	var payload wireMcpStatusPayload
	if json.Unmarshal(got.payload.raw, &payload) != nil {
		return nil, errcode.New(errcode.FailedPrecondition, "claude returned no mcp status")
	}
	entries := payload.Servers
	if len(entries) == 0 {
		entries = payload.MCPServers
	}
	status := make([]McpServerStatus, 0, len(entries))
	for _, e := range entries {
		if e.Name == "" || len(status) >= maxContextUsageCategories {
			continue
		}
		status = append(status, McpServerStatus(e))
	}
	return status, nil
}

// McpReconnect asks the CLI to reconnect one MCP server and waits for its
// answer; the connection state afterwards is read through McpStatus.
func (s *Session) McpReconnect(ctx context.Context, name string) error {
	if err := validateMcpName(name); err != nil {
		return err
	}
	_, err := s.requestControl(ctx, wireMcpNameRequest{Subtype: controlMCPReconnect, Name: name}, mcpReconnectTimeout, "mcp reconnect request")
	return err
}

// McpToggle enables or disables one MCP server for the running session, the
// way the vendor's own panel does.
func (s *Session) McpToggle(ctx context.Context, name string, enabled bool) error {
	if err := validateMcpName(name); err != nil {
		return err
	}
	_, err := s.requestControl(ctx, wireMcpToggleRequest{Subtype: controlMCPToggle, Name: name, Enabled: enabled}, controlAnswerTimeout, "mcp toggle request")
	return err
}

// McpAuthenticate starts the OAuth login of one MCP server. The auth URL is
// the vendor's own untrusted data: it travels only in the returned struct.
func (s *Session) McpAuthenticate(ctx context.Context, name string) (McpAuth, error) {
	if err := validateMcpName(name); err != nil {
		return McpAuth{}, err
	}
	got, err := s.requestControl(ctx, wireMcpNameRequest{Subtype: controlMCPAuthenticate, Name: name}, mcpAuthTimeout, "mcp authentication request")
	if err != nil {
		return McpAuth{}, err
	}
	var payload wireMcpAuthPayload
	if json.Unmarshal(got.payload.raw, &payload) != nil {
		// An unreadable auth answer maps to an empty result: the login simply
		// did not report a URL (VR-02).
		payload = wireMcpAuthPayload{}
	}
	return McpAuth(payload), nil
}

// McpSubmitOAuthCallbackURL hands the CLI the callback URL the user pasted
// after the OAuth redirect. The URL carries the authorization code: it is
// written to the vendor's stdin and never logged (§12).
func (s *Session) McpSubmitOAuthCallbackURL(ctx context.Context, name, callbackURL string) error {
	if err := validateMcpName(name); err != nil {
		return err
	}
	if err := validateCallbackURL(callbackURL); err != nil {
		return err
	}
	_, err := s.requestControl(ctx, wireMcpCallbackRequest{
		Subtype:     controlMCPCallbackURL,
		Name:        name,
		CallbackURL: callbackURL,
	}, mcpAuthTimeout, "mcp callback request")
	return err
}

// validateCallbackURL refuses an empty, oversized or control-character URL;
// the URL's shape stays the vendor's business.
func validateCallbackURL(callbackURL string) error {
	if callbackURL == "" || len(callbackURL) > maxModelLength*8 || strings.TrimSpace(callbackURL) == "" {
		return errcode.New(errcode.InvalidArgument, "claude: invalid mcp callback url")
	}
	for _, r := range callbackURL {
		if unicode.IsControl(r) {
			return errcode.New(errcode.InvalidArgument, "claude: invalid mcp callback url")
		}
	}
	return nil
}

// requestControl sends one control request and returns its success answer.
func (s *Session) requestControl(ctx context.Context, request any, timeout time.Duration, what string) (controlAnswer, error) {
	return s.requestControlWith(ctx, mcpRequestIDPrefix, request, timeout, what)
}

// requestControlWith is requestControl under a caller-chosen request id prefix.
func (s *Session) requestControlWith(ctx context.Context, prefix string, request any, timeout time.Duration, what string) (controlAnswer, error) {
	answer, err := s.sendControl(ctx, prefix, request)
	if err != nil {
		return controlAnswer{}, err
	}
	got, err := s.awaitControlFor(ctx, answer, timeout, what)
	if err != nil {
		return controlAnswer{}, err
	}
	if got.resp.Subtype != controlResponseSuccess {
		return controlAnswer{}, errcode.New(errcode.FailedPrecondition, "claude refused the "+what)
	}
	return got, nil
}
