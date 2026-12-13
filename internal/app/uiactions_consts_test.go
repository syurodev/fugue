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

	uiSolo    = "s-solo"
	uiLead    = "s-lead"
	uiManager = "s-manager"
	uiMember  = "s-member"
)
