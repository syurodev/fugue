package workitems

import (
	"net/url"
	"regexp"
	"strings"
)

var jiraProjectRegexp = regexp.MustCompile(`^[A-Z][A-Z0-9_]{1,9}$`)

// ValidateJiraConfig validates [workitems.jira] semantic rules as a whole (§7).
// Note: an omitted MineJQL (empty string before explicit TOML presence) means
// "Mine" is activity-only (TH-E06). Pass hasMineJQL=true when mine_jql was
// explicitly present in TOML so whitespace-only values are rejected.
func ValidateJiraConfig(cfg *JiraConfig, hasMineJQL bool) error {
	if cfg == nil {
		return nil
	}
	for _, site := range cfg.Sites {
		if !isBareHost(site) {
			return errConfigInvalid("workitems.jira.sites entry must be a bare host")
		}
	}
	for _, proj := range cfg.Projects {
		if !jiraProjectRegexp.MatchString(proj) {
			return errConfigInvalid("workitems.jira.projects entry must match [A-Z][A-Z0-9_]{1,9}")
		}
	}
	if hasMineJQL && strings.TrimSpace(cfg.MineJQL) == "" {
		return errConfigInvalid("workitems.jira.mine_jql must not be empty after trim")
	}
	for _, tool := range cfg.MCPTools {
		if strings.TrimSpace(tool.Match) == "" {
			return errConfigInvalid("workitems.jira.mcp_tools.match must not be empty")
		}
		if strings.TrimSpace(tool.KeyInput) == "" {
			return errConfigInvalid("workitems.jira.mcp_tools.key_input must not be empty")
		}
	}
	return nil
}

// IsActivityOnlyMine reports whether the "Mine" view falls back to user
// activity only because no mine_jql is configured (TH-07, TH-E06).
func IsActivityOnlyMine(cfg *JiraConfig) bool {
	return cfg == nil || strings.TrimSpace(cfg.MineJQL) == ""
}

func isBareHost(s string) bool {
	if s == "" || strings.ContainsAny(s, " \t\r\n/?#@:") {
		return false
	}
	if strings.HasPrefix(s, ".") || strings.HasSuffix(s, ".") {
		return false
	}
	u, err := url.Parse("https://" + s)
	return err == nil && u.Host == s && u.Hostname() == s
}
