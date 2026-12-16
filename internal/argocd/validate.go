package argocd

import (
	"net"
	"net/url"
	"slices"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/environments"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

// agentWriteAllowed reports whether a label may carry agent_access write: only
// dev, uat and stg do. prod and any unknown label are refused (ARGO-04, ARGO-18).
func agentWriteAllowed(label string) bool {
	switch label {
	case environments.TagDev, environments.TagUat, environments.TagStg:
		return true
	}
	return false
}

func printable(s string) bool {
	return !strings.ContainsFunc(s, func(r rune) bool { return !unicode.IsPrint(r) })
}

func checkText(field, v string, maxRunes int, required bool) error {
	if required && v == "" {
		return invalid(field + " is required")
	}
	if utf8.RuneCountInString(v) > maxRunes {
		return invalid(field + " is too long")
	}
	if !printable(v) {
		return invalid(field + " must contain printable characters only")
	}
	return nil
}

// The schemes of a base URL: https for any server, http for loopback only.
const (
	schemeHTTPS = "https"
	schemeHTTP  = "http"
)

// normalizeBaseURL returns the canonical origin of raw: https, or http only for
// a literal loopback host, with no userinfo, path, query or fragment.
func normalizeBaseURL(raw string) (string, error) {
	u, err := url.Parse(strings.TrimSpace(raw))
	if err != nil || u.Host == "" || u.Opaque != "" {
		return "", invalid("base_url must be an absolute http(s) origin")
	}
	if !originOnly(u) {
		return "", invalid("base_url must be an origin without userinfo, path, query or fragment")
	}
	host, scheme := strings.ToLower(u.Hostname()), strings.ToLower(u.Scheme)
	if err := checkScheme(scheme, host); err != nil {
		return "", err
	}
	return canonicalOrigin(scheme, host, u.Port()), nil
}

// canonicalOrigin builds scheme://host[:port] with the default port of the
// scheme left out, so two spellings of one origin compare equal.
func canonicalOrigin(scheme, host, port string) string {
	if (scheme == schemeHTTPS && port == "443") || (scheme == schemeHTTP && port == "80") {
		port = ""
	}
	out := scheme + "://"
	if strings.Contains(host, ":") {
		out += "[" + host + "]"
	} else {
		out += host
	}
	if port != "" {
		out += ":" + port
	}
	return out
}

func originOnly(u *url.URL) bool {
	return u.User == nil && (u.Path == "" || u.Path == "/") && u.RawQuery == "" && u.Fragment == "" && !u.ForceQuery
}

func checkScheme(scheme, host string) error {
	switch {
	case host == "":
		return invalid("base_url needs a host")
	case scheme == schemeHTTPS:
		return nil
	case scheme == schemeHTTP && literalLoopback(host):
		return nil
	case scheme == schemeHTTP:
		return invalid("base_url must use https; http is allowed only for a loopback host")
	default:
		return invalid("base_url must use https")
	}
}

// literalLoopback accepts localhost and literal loopback addresses only; a name
// that merely resolves to loopback does not count.
func literalLoopback(host string) bool {
	if host == "localhost" {
		return true
	}
	ip := net.ParseIP(host)
	return ip != nil && ip.IsLoopback()
}

// normalize checks and canonicalizes p in place.
func normalize(p *Profile) error {
	p.Name = strings.TrimSpace(p.Name)
	p.Group = strings.TrimSpace(p.Group)
	p.EnvLabel = strings.TrimSpace(p.EnvLabel)
	p.Username = strings.TrimSpace(p.Username)
	if err := checkText("name", p.Name, MaxNameRunes, true); err != nil {
		return err
	}
	if err := checkText("group", p.Group, MaxGroupRunes, false); err != nil {
		return err
	}
	// The label is required and has no default (ARGO-04).
	if err := checkText("env_label", p.EnvLabel, MaxLabelRunes, true); err != nil {
		return err
	}
	base, err := normalizeBaseURL(p.BaseURL)
	if err != nil {
		return err
	}
	p.BaseURL = base
	if err := normalizeAuth(p); err != nil {
		return err
	}
	if err := normalizeAccess(p); err != nil {
		return err
	}
	if err := normalizeProjects(p); err != nil {
		return err
	}
	switch p.Scope.Kind {
	case ScopeGlobal:
		p.Scope.WorkspaceID = ""
	case ScopeWorkspace:
		if p.Scope.WorkspaceID == "" {
			return invalid("a workspace scope needs a workspace id")
		}
	default:
		return invalid("scope must be global or workspace")
	}
	return nil
}

func normalizeAuth(p *Profile) error {
	switch p.AuthMode {
	case AuthLocal:
		if err := checkText("username", p.Username, MaxUsernameRunes, true); err != nil {
			return err
		}
	case AuthAPIToken:
		// A token names no user; a stale username would only mislead.
		p.Username = ""
	case AuthSSOBrowser:
		return errcode.New(errcode.ArgoCDModeUnsupported, "sso_browser is not available yet")
	default:
		return invalid("auth_mode must be local or api_token")
	}
	switch p.SaveMode {
	case SaveForever, SaveUntilRestart, SaveNever:
	default:
		return invalid("save_mode must be FOREVER, UNTIL_RESTART or NEVER")
	}
	return nil
}

func normalizeAccess(p *Profile) error {
	switch p.AgentAccess {
	case "":
		p.AgentAccess = AgentRead
	case AgentNone, AgentRead:
	case AgentWrite:
		if !agentWriteAllowed(p.EnvLabel) {
			return invalid("agent_access write is allowed only for the dev, uat and stg labels")
		}
	default:
		return invalid("agent_access must be none, read or write")
	}
	return nil
}

func normalizeProjects(p *Profile) error {
	if len(p.DefaultProjects) > MaxDefaultProjects {
		return invalid("too many default projects")
	}
	out := make([]string, 0, len(p.DefaultProjects))
	for _, d := range p.DefaultProjects {
		d = strings.TrimSpace(d)
		if err := checkText("default project", d, MaxProjectRunes, true); err != nil {
			return err
		}
		if !slices.Contains(out, d) {
			out = append(out, d)
		}
	}
	p.DefaultProjects = out
	return nil
}
