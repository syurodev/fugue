package app

// Field names, values and session ids the ui action tests repeat. Naming them
// keeps each literal in one place.
const (
	fName      = "name"
	fHost      = "host"
	fPort      = "port"
	fUser      = "user"
	fAuth      = "auth"
	fKeyPath   = "key_path"
	fSaveMode  = "save_mode"
	fProxyJump = "proxy_jump"
	fScope     = "scope"

	authKeyFile    = "KEY_FILE"
	scopeWorkspace = "Workspace"
	sampleKeyPath  = "~/.ssh/id"
	newlineText    = "a\nb"
	plainText      = "plain"

	codeInvalidValue = "invalid_value"

	// The Database screen's names and values.
	fEngine      = "engine"
	fCAPath      = "ca_path"
	fCertPath    = "cert_path"
	fComment     = "comment"
	fSchema      = "schema_filter"
	fDatabase    = "database"
	fSSLMode     = "ssl_mode"
	fSSHConfig   = "ssh_config"
	fPassword    = "password"
	fKeyPassword = "key_password"
	fEnvironment = "environment"
	fLabel       = "label"
	fColor       = "color"

	hostRemote   = "db.example.com"
	hostLocal    = "localhost"
	hostLoopback = "127.0.0.1"
	sslDisable   = "disable"
	sslRequire   = "require"
	saveNever    = "NEVER"
	saveUntil    = "UNTIL_RESTART"
	saveForever  = "FOREVER"
	nameBastion  = "bastion"
	nameNobody   = "nobody"
	optionHost   = "-oProxyCommand=x"
	bidiOverride = "\u202e"

	uiSolo    = "s-solo"
	uiLead    = "s-lead"
	uiManager = "s-manager"
	uiMember  = "s-member"
)
