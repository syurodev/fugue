package apiclient

// Limits and layout constants from api-client.mdx §4 and §14.
const (
	// CurrentSchemaVersion is the highest request/folder/environment YAML
	// schema version this host supports.
	CurrentSchemaVersion = 1

	// ProtocolHTTP is the only protocol supported in FUG-348.
	ProtocolHTTP = "http"

	// MaxRequestsPerCollection caps the number of request files in a collection.
	MaxRequestsPerCollection = 5000
	// MaxFileBytes caps any single YAML or side body file (1 MiB).
	MaxFileBytes = 1 << 20
	// SideBodyThresholdBytes moves inline bodies above 256 KiB into a side file.
	SideBodyThresholdBytes = 256 * 1024
	// MaxOrigins caps the number of origin entries in an environment file.
	MaxOrigins = 64
	// MaxLabelRunes caps env_label length.
	MaxLabelRunes = 32

	// APIRootDir is the workspace-relative root of API collections.
	APIRootDir = ".fugue/api"
	// EnvironmentsDir holds environment YAML files.
	EnvironmentsDir = ".fugue/api/environments"
	// CollectionFileName is the folder metadata file name.
	CollectionFileName = "collection.yaml"
	// RequestFileSuffix identifies a request YAML file.
	RequestFileSuffix = ".request.yaml"

	// MaxYAMLNodes caps nodes in a single parsed YAML document.
	MaxYAMLNodes = 20000
	// MaxYAMLAliases caps alias nodes in a single YAML document.
	MaxYAMLAliases = 64
	// MaxYAMLAliasDepth caps nested alias expansion depth.
	MaxYAMLAliasDepth = 16
	// MaxYAMLExpandedNodes caps total nodes after expanding aliases.
	MaxYAMLExpandedNodes = 20000
)

// Auth types (api-client.mdx §4.2).
const (
	AuthInherit = "inherit"
	AuthNone    = "none"
	AuthBasic   = "basic"
	AuthBearer  = "bearer"
	AuthAPIKey  = "api_key"
)

// Body kinds (api-client.mdx §4.2).
const (
	BodyNone           = "none"
	BodyText           = "text"
	BodyJSON           = "json"
	BodyXML            = "xml"
	BodyFormURLEncoded = "form_urlencoded"
	BodyMultipart      = "multipart"
	BodyFile           = "file"
	BodyGraphQL        = "graphql"
)

// Target is the typed protocol-specific portion of a Request.
// Later protocols add a new concrete type implementing Target without
// changing the rest of the request model.
type Target interface {
	Protocol() string
}

// HTTPTarget holds the HTTP-specific fields of a request.
type HTTPTarget struct {
	Method   string        `yaml:"method"`
	URL      string        `yaml:"url"`
	Query    []KeyValue    `yaml:"query,omitempty"`
	Headers  []KeyValue    `yaml:"headers,omitempty"`
	Body     *Body         `yaml:"body,omitempty"`
	Settings *HTTPSettings `yaml:"settings,omitempty"`
}

// Protocol returns ProtocolHTTP.
func (HTTPTarget) Protocol() string { return ProtocolHTTP }

// KeyValue is an ordered key/value entry used for query parameters, headers
// and form fields. Enabled defaults to true when nil.
type KeyValue struct {
	Key     string `yaml:"key"`
	Value   string `yaml:"value"`
	Enabled *bool  `yaml:"enabled,omitempty"`
}

// IsEnabled reports whether the entry is active (nil defaults to true).
func (kv KeyValue) IsEnabled() bool {
	return kv.Enabled == nil || *kv.Enabled
}

// Body describes the request body (api-client.mdx §4.2).
type Body struct {
	Kind      string          `yaml:"kind"`
	Text      string          `yaml:"text,omitempty"`
	BodyFile  string          `yaml:"body_file,omitempty"`
	Form      []KeyValue      `yaml:"form,omitempty"`
	Multipart []MultipartPart `yaml:"multipart,omitempty"`
	FilePath  string          `yaml:"file_path,omitempty"`
	GraphQL   *GraphQLBody    `yaml:"graphql,omitempty"`
}

// MultipartPart describes a single part of a multipart/form-data body.
type MultipartPart struct {
	Name        string `yaml:"name"`
	Value       string `yaml:"value,omitempty"`
	FilePath    string `yaml:"file_path,omitempty"`
	ContentType string `yaml:"content_type,omitempty"`
	Enabled     *bool  `yaml:"enabled,omitempty"`
}

// IsEnabled reports whether the part is active (nil defaults to true).
func (p MultipartPart) IsEnabled() bool {
	return p.Enabled == nil || *p.Enabled
}

// GraphQLBody is stored as data in stage 1 (no execution yet).
type GraphQLBody struct {
	Query     string `yaml:"query,omitempty"`
	Variables string `yaml:"variables,omitempty"`
}

// HTTPSettings holds per-request HTTP transport settings.
type HTTPSettings struct {
	TimeoutSeconds  int   `yaml:"timeout_seconds,omitempty"`
	FollowRedirects *bool `yaml:"follow_redirects,omitempty"`
	VerifyTLS       *bool `yaml:"verify_tls,omitempty"`
}

// Auth configures request or folder authentication.
type Auth struct {
	Type        string `yaml:"type"`
	Username    string `yaml:"username,omitempty"`
	Password    string `yaml:"password,omitempty"`
	Token       string `yaml:"token,omitempty"`
	APIKeyName  string `yaml:"api_key_name,omitempty"`
	APIKeyValue string `yaml:"api_key_value,omitempty"`
	APIKeyIn    string `yaml:"api_key_in,omitempty"`
}

// ExtractRule is a declarative response extraction rule (parsed and
// round-tripped; not executed in FUG-348).
type ExtractRule struct {
	Name       string `yaml:"name"`
	Source     string `yaml:"source"`
	Expression string `yaml:"expression"`
	Secret     bool   `yaml:"secret,omitempty"`
}

// AssertRule is a declarative response assertion rule (parsed and
// round-tripped; not executed in FUG-348).
type AssertRule struct {
	Source     string `yaml:"source"`
	Expression string `yaml:"expression,omitempty"`
	Operator   string `yaml:"operator"`
	Expected   string `yaml:"expected,omitempty"`
}

// Variable is a non-secret variable defined on a request or folder.
type Variable struct {
	Name  string `yaml:"name"`
	Value string `yaml:"value"`
}

// Request is one *.request.yaml document (api-client.mdx §4.2).
type Request struct {
	Schema      int           `yaml:"schema"`
	ID          string        `yaml:"id"`
	Name        string        `yaml:"name"`
	Description string        `yaml:"description,omitempty"`
	Protocol    string        `yaml:"protocol"`
	Target      Target        `yaml:"-"`
	Auth        *Auth         `yaml:"auth,omitempty"`
	Extract     []ExtractRule `yaml:"extract,omitempty"`
	Assert      []AssertRule  `yaml:"assert,omitempty"`
	Variables   []Variable    `yaml:"variables,omitempty"`
}

// Folder is one collection.yaml document (api-client.mdx §4.1).
type Folder struct {
	Schema    int        `yaml:"schema"`
	Name      string     `yaml:"name"`
	Variables []Variable `yaml:"variables,omitempty"`
	Auth      *Auth      `yaml:"auth,omitempty"`
	Headers   []KeyValue `yaml:"headers,omitempty"`
}

// Environment is one .fugue/api/environments/<name>.yaml document
// (api-client.mdx §4.3). Origins is data only in FUG-348.
type Environment struct {
	Schema               int           `yaml:"schema"`
	Name                 string        `yaml:"name"`
	EnvLabel             string        `yaml:"env_label"`
	Variables            []EnvVariable `yaml:"variables,omitempty"`
	Origins              []string      `yaml:"origins,omitempty"`
	WarnBeforeProdWrites *bool         `yaml:"warn_before_prod_writes,omitempty"`
	Color                string        `yaml:"color,omitempty"`
}

// EnvVariable is one variable in an Environment. When Secret is true,
// SecretRef is required and Value must be empty.
type EnvVariable struct {
	Name        string `yaml:"name"`
	Value       string `yaml:"value,omitempty"`
	Secret      bool   `yaml:"secret,omitempty"`
	SecretRef   string `yaml:"secret_ref,omitempty"`
	SecretScope string `yaml:"secret_scope,omitempty"`
}
