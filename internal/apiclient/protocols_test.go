package apiclient

import (
	"net/http"
	"testing"

	"github.com/google/go-cmp/cmp"
)

func TestListProtocolsHTTP(t *testing.T) {
	t.Parallel()
	svc, err := New(&Options{Files: newMemFiles()})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	got := svc.ListProtocols()
	want := []ProtocolInfo{
		{
			ID:          ProtocolHTTP,
			DisplayName: "HTTP",
			Methods: []string{
				http.MethodGet, http.MethodPost, http.MethodPut, http.MethodPatch,
				http.MethodDelete, http.MethodHead, http.MethodOptions,
			},
			BodyKinds: []string{BodyNone, BodyText, BodyJSON, BodyXML, BodyFormURLEncoded, BodyMultipart, BodyFile},
			AuthKinds: []string{AuthInherit, AuthNone, AuthBasic, AuthBearer, AuthAPIKey},
			Settings:  []string{"timeout_seconds", "follow_redirects", "verify_tls"},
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
	if diff := cmp.Diff(want, got); diff != "" {
		t.Fatalf("ListProtocols mismatch (-want +got):\n%s", diff)
	}
}
