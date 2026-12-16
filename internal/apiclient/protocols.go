package apiclient

import "net/http"

// ProtocolCapabilities describes what UI tabs and transport features a
// protocol supports so the UI can show or hide tabs without hard-coding.
type ProtocolCapabilities struct {
	SupportsQuery     bool
	SupportsHeaders   bool
	SupportsBody      bool
	SupportsAuth      bool
	SupportsCookies   bool
	SupportsRedirects bool
	SupportsTLS       bool
	SupportsStreaming bool
}

// ProtocolInfo describes one supported protocol and its capabilities.
type ProtocolInfo struct {
	ID           string
	DisplayName  string
	Methods      []string
	BodyKinds    []string
	AuthKinds    []string
	Settings     []string
	Capabilities ProtocolCapabilities
}

// ListProtocols returns the protocols supported by the engine and their
// capabilities (api-client.mdx §11).
func (s *Service) ListProtocols() []ProtocolInfo {
	return ListProtocols()
}

// ListProtocols returns the protocols supported by the engine and their
// capabilities.
func ListProtocols() []ProtocolInfo {
	return []ProtocolInfo{
		{
			ID:          ProtocolHTTP,
			DisplayName: "HTTP",
			Methods: []string{
				http.MethodGet,
				http.MethodPost,
				http.MethodPut,
				http.MethodPatch,
				http.MethodDelete,
				http.MethodHead,
				http.MethodOptions,
			},
			BodyKinds: []string{
				BodyNone,
				BodyText,
				BodyJSON,
				BodyXML,
				BodyFormURLEncoded,
				BodyMultipart,
				BodyFile,
			},
			AuthKinds: []string{
				AuthInherit,
				AuthNone,
				AuthBasic,
				AuthBearer,
				AuthAPIKey,
			},
			Settings: []string{
				"timeout_seconds",
				"follow_redirects",
				"verify_tls",
			},
			Capabilities: ProtocolCapabilities{
				SupportsQuery:     true,
				SupportsHeaders:   true,
				SupportsBody:      true,
				SupportsAuth:      true,
				SupportsCookies:   true,
				SupportsRedirects: true,
				SupportsTLS:       true,
				SupportsStreaming: false,
			},
		},
	}
}
