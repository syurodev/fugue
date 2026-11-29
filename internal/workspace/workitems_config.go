package workspace

import (
	"net/url"
	"regexp"
	"slices"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// TasksConfig holds non-policy task settings valid in Tiers 1–3 (workspace §5.2).
type TasksConfig struct {
	// KeyPrefix overrides the default workspace initials prefix for local work item keys.
	KeyPrefix string
}

// WorkitemsMCPToolConfig maps a configured Jira MCP read tool to its key input field.
type WorkitemsMCPToolConfig struct {
	Match    string `toml:"match"`
	KeyInput string `toml:"key_input"`
}

// WorkitemsJiraConfig holds Jira integration settings from Tier 2 (task-hub §7).
type WorkitemsJiraConfig struct {
	Sites    []string
	Projects []string
	MineJQL  string
	Fields   []string
	MCPTools []WorkitemsMCPToolConfig
}

// WorkitemsConfig holds workitems settings valid in Tier 2 (<FugueHome>/config.toml).
type WorkitemsConfig struct {
	Jira WorkitemsJiraConfig
}

type rawTasks struct {
	KeyPrefix *string `toml:"key_prefix,omitempty"`
}

type rawWorkitems struct {
	Jira *rawWorkitemsJira `toml:"jira,omitempty"`
}

type rawWorkitemsJira struct {
	Sites    *[]string                 `toml:"sites,omitempty"`
	Projects *[]string                 `toml:"projects,omitempty"`
	MineJQL  *string                   `toml:"mine_jql,omitempty"`
	Fields   *[]string                 `toml:"fields,omitempty"`
	MCPTools *[]WorkitemsMCPToolConfig `toml:"mcp_tools,omitempty"`
}

var (
	keyPrefixRegexp      = regexp.MustCompile(`^[A-Z][A-Z0-9]{0,5}$`)
	jiraProjectKeyRegexp = regexp.MustCompile(`^[A-Z][A-Z0-9_]{1,9}$`)
)

func validateTasks(file string, tasksCfg *rawTasks) error {
	if tasksCfg == nil || tasksCfg.KeyPrefix == nil {
		return nil
	}
	if !keyPrefixRegexp.MatchString(*tasksCfg.KeyPrefix) {
		return cfgErr(file, "tasks.key_prefix", "tasks.key_prefix must match [A-Z][A-Z0-9]{0,5}")
	}
	return nil
}

func validateWorkitems(file string, wi *rawWorkitems) error {
	if wi == nil || wi.Jira == nil {
		return nil
	}
	j := wi.Jira
	for _, site := range derefSlice(j.Sites) {
		if !isBareHost(site) {
			return workitemsCfgErr(file, "workitems.jira.sites", "workitems.jira.sites entry must be a bare host")
		}
	}
	for _, proj := range derefSlice(j.Projects) {
		if !jiraProjectKeyRegexp.MatchString(proj) {
			return workitemsCfgErr(file, "workitems.jira.projects", "workitems.jira.projects entry must match [A-Z][A-Z0-9_]{1,9}")
		}
	}
	if j.MineJQL != nil && strings.TrimSpace(*j.MineJQL) == "" {
		return workitemsCfgErr(file, "workitems.jira.mine_jql", "workitems.jira.mine_jql must not be empty after trim")
	}
	for _, tool := range derefSlice(j.MCPTools) {
		if strings.TrimSpace(tool.Match) == "" {
			return workitemsCfgErr(file, "workitems.jira.mcp_tools.match", "workitems.jira.mcp_tools.match must not be empty")
		}
		if strings.TrimSpace(tool.KeyInput) == "" {
			return workitemsCfgErr(file, "workitems.jira.mcp_tools.key_input", "workitems.jira.mcp_tools.key_input must not be empty")
		}
	}
	return nil
}

func workitemsCfgErr(file, key, msg string) error {
	return &Error{
		Code:    Code(errcode.WorkitemsConfigInvalid),
		File:    file,
		Key:     key,
		Message: msg,
		Cause:   errcode.New(errcode.WorkitemsConfigInvalid, msg),
	}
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

func applyTasksTier(dst *EffectiveConfig, tier Tier, tasksCfg *rawTasks) {
	if tasksCfg == nil {
		return
	}
	setScalar(&dst.Tasks.KeyPrefix, dst.Provenance, "tasks.key_prefix", tier, tasksCfg.KeyPrefix)
}

func applyWorkitemsTier(dst *EffectiveConfig, wi *rawWorkitems) {
	if wi == nil || wi.Jira == nil {
		return
	}
	j := wi.Jira
	if j.Sites != nil {
		dst.Workitems.Jira.Sites = slices.Clone(*j.Sites)
		dst.Provenance["workitems.jira.sites"] = TierGlobal
	}
	if j.Projects != nil {
		dst.Workitems.Jira.Projects = slices.Clone(*j.Projects)
		dst.Provenance["workitems.jira.projects"] = TierGlobal
	}
	if j.MineJQL != nil {
		dst.Workitems.Jira.MineJQL = strings.TrimSpace(*j.MineJQL)
		dst.Provenance["workitems.jira.mine_jql"] = TierGlobal
	}
	if j.Fields != nil {
		dst.Workitems.Jira.Fields = slices.Clone(*j.Fields)
		dst.Provenance["workitems.jira.fields"] = TierGlobal
	}
	if j.MCPTools != nil {
		dst.Workitems.Jira.MCPTools = slices.Clone(*j.MCPTools)
		dst.Provenance["workitems.jira.mcp_tools"] = TierGlobal
	}
}
