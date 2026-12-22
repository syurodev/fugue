package apiclient

import (
	"context"
	"io"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
)

// ExchangeEventKind identifies the type of event emitted on an Exchange stream.
type ExchangeEventKind string

// Ordered Exchange lifecycle event kinds (api-client.mdx AC-02, §5.1).
const (
	EventStarted         ExchangeEventKind = "started"
	EventConnected       ExchangeEventKind = "connected"
	EventSent            ExchangeEventKind = "sent"
	EventReceived        ExchangeEventKind = "received"
	EventClosed          ExchangeEventKind = "closed"
	EventError           ExchangeEventKind = "error"
	EventWarning         ExchangeEventKind = "warning"
	EventWarningRequired ExchangeEventKind = "warning_required"
)

// Transport is the protocol-neutral boundary implemented by each protocol
// engine (api-client.mdx AC-03). Future streaming protocols (gRPC, WebSocket,
// SSE, raw sockets) implement Transport and Conn without changing Exchange.
type Transport interface {
	Protocol() string
	Open(ctx context.Context, in *TransportOpenInput) (Conn, error)
}

// Conn is a single opened exchange connection.
type Conn interface {
	// Send takes ownership of msg.Body and closes it on every path, possibly after returning.
	Send(ctx context.Context, msg *OutboundMessage) (SentMeta, error)
	Receive(ctx context.Context, emit func(ExchangeEvent) error) (CloseSummary, error)
	Timings() PhaseTimings
	Close() error
}

// TransportOpenInput configures opening a connection for a typed target.
type TransportOpenInput struct {
	ExchangeID        string
	WorkspaceID       string
	RootName          string
	EnvironmentName   string
	Caller            CallerKind
	TargetURL         redact.Secret
	DisplayURL        string
	FollowRedirects   bool
	VerifyTLS         bool
	MetadataConfirmed bool
	PreResolved       *PinnedTarget
	SaveBodyPath      string
	SaveOverwrite     bool
	SpendSaveGrant    func() (path string, overwrite bool, err error)
	PreviewCapBytes   int64
	MaxResponseBytes  int64
	Redactor          *Redactor
}

// OutboundMessage is a single protocol-neutral message sent over a Conn.
type OutboundMessage struct {
	Action                 string
	TargetURL              redact.Secret
	Metadata               []SecretKeyValue
	AuthHeaderName         string
	ContentType            string
	Body                   io.ReadCloser
	BodySize               int64
	BodyFactory            func(context.Context) (io.ReadCloser, int64, error)
	BodyHasSecretOrUnknown bool
}

// SentMeta summarizes a sent outbound message with masked metadata.
type SentMeta struct {
	Action       string
	Metadata     []KeyValue
	BytesSent    int64
	ProtocolUsed string
}

// PhaseTimings reports elapsed milliseconds for each connection phase.
type PhaseTimings struct {
	DNSMs       int64
	TCPMs       int64
	TLSMs       int64
	FirstByteMs int64
	TotalMs     int64
}

// RedirectHop records a single redirect hop with a sanitized URL.
type RedirectHop struct {
	StatusCode int
	URL        string
	Downgraded bool
}

// CloseSummary summarizes the completed exchange.
type CloseSummary struct {
	Timings        PhaseTimings
	BytesSent      int64
	BytesReceived  int64
	BodyTruncated  bool
	SavedToFile    bool
	SavedPath      string
	RedirectChain  []RedirectHop
	InsecureTLS    bool
	MetadataTarget bool
}

// ExchangeEvent is one ordered event emitted during an Exchange.
type ExchangeEvent struct {
	ExchangeID      string
	Kind            ExchangeEventKind
	Timestamp       time.Time
	Started         *StartedEvent
	Connected       *ConnectedEvent
	Sent            *SentEvent
	Received        *ReceivedEvent
	Closed          *ClosedEvent
	Error           *ErrorEvent
	Warning         *WarningEvent
	WarningRequired *WarningRequiredEvent
}

// StartedEvent is emitted when an exchange starts. URL keeps secrets as {{name}}.
type StartedEvent struct {
	Protocol   string
	Method     string
	DisplayURL string
	EnvName    string
	EnvLabel   string
}

// ConnectedEvent is emitted once a connection is established.
type ConnectedEvent struct {
	ProtocolUsed    string
	Timings         PhaseTimings
	InsecureTLS     bool
	MetadataAddress bool
}

// SentEvent is emitted once the request headers/body are transmitted.
type SentEvent struct {
	Method       string
	Headers      []KeyValue
	BytesSent    int64
	ProtocolUsed string
}

// ReceivedEvent is emitted once for response metadata (IsHead=true) and zero or
// more times for preview body chunks (up to PreviewCapBytes).
type ReceivedEvent struct {
	IsHead     bool
	StatusCode int
	StatusText string
	Headers    []KeyValue
	Chunk      []byte
	Truncated  bool
}

// ClosedEvent is emitted when the exchange completes normally.
type ClosedEvent struct {
	StatusCode      int
	Timings         PhaseTimings
	BytesSent       int64
	BytesReceived   int64
	BodyTruncated   bool
	SavedToFile     bool
	SavedPath       string
	RedirectChain   []RedirectHop
	InsecureTLS     bool
	MetadataAddress bool
}

// ErrorEvent carries a typed, sanitized failure on the exchange stream.
type ErrorEvent struct {
	Code    errcode.Code
	Phase   string
	Message string
}

// WarningEvent reports a non-fatal warning during the exchange (for example
// HTTPS to HTTP downgrade on a user redirect).
type WarningEvent struct {
	Code    string
	Message string
}

// WarningItem describes one warning requiring user confirmation before sending.
type WarningItem struct {
	Code       string
	Message    string
	CanDisable bool
}

// WarningRequiredEvent is emitted when a user send needs explicit confirmation.
// An unconfirmed send stops here without opening secrets or connecting.
type WarningRequiredEvent struct {
	Method            string
	DisplayURL        string
	EnvName           string
	EnvLabel          string
	ConfirmationToken string
	Warnings          []WarningItem
}
