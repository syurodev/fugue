package database

import (
	"strconv"
	"strings"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/secrets"
)

// maskText hides the secrets in text that goes to an agent (layer 6): the
// shapes the secret scanner knows (AWS keys, JWTs, tokens, key=value
// assignments) and the values the host knows are secret.
func (s *Service) maskText(text string) string {
	if text == "" {
		return text
	}
	text = secrets.Mask(text, secrets.Find(text))
	if s.agentMask != nil {
		text = s.agentMask(text)
	}
	return text
}

// redactedColumn is what a cell of a sensitive column becomes.
func redactedColumn(name string) string {
	return "«redacted:" + displayName(name) + "»"
}

// sensitiveMask says which result columns hold a column the user marked
// sensitive. A column the server traced to its table (PostgreSQL) is matched by
// schema.table.column. MySQL traces nothing, and a computed value (lower(secret),
// secret || ”, an alias) is not traced on either engine, so such a column is
// masked when its own name matches a pattern's column, or when the statement
// names a sensitive column anywhere: over-masking is the safe side.
func sensitiveMask(c *Connection, cols []ResultColumn, sql string) []bool {
	mask := make([]bool, len(cols))
	targets := sensitiveColumnPatterns(c.SensitiveColumns)
	if len(targets) == 0 {
		return mask
	}
	mentioned := false
	for _, name := range classify.Names(sql, kindDialect(c.Engine)) {
		if matchesAny(targets, name) {
			mentioned = true
			break
		}
	}
	fold := c.Engine == EngineMySQL
	for i := range cols {
		col := &cols[i]
		if col.SourceColumn != "" && columnSensitive(c.SensitiveColumns, fold, col.SourceSchema, col.SourceTable, col.SourceColumn) {
			mask[i] = true
			continue
		}
		if col.SourceColumn == "" && (mentioned || matchesAny(targets, col.Name)) {
			mask[i] = true
		}
	}
	return mask
}

// sensitiveColumnPatterns are the column segments of the three-part patterns.
func sensitiveColumnPatterns(patterns []string) []string {
	var out []string
	for _, p := range patterns {
		if seg := strings.Split(p, "."); len(seg) == 3 {
			out = append(out, seg[2])
		}
	}
	return out
}

func matchesAny(patterns []string, name string) bool {
	for _, p := range patterns {
		if segmentMatch(p, name, true) {
			return true
		}
	}
	return false
}

// agentCell is one cell as the agent sees it: nil for NULL, otherwise text.
func (s *Service) agentCell(v *Value) *string {
	if v.Kind == KindNull {
		return nil
	}
	text := s.maskText(agentCellText(v))
	return &text
}

// agentCellText is the text of a non-null cell.
func agentCellText(v *Value) string {
	if v.Kind == KindBool {
		return strconv.FormatBool(v.Bool)
	}
	if v.Kind == KindInt {
		return strconv.FormatInt(v.Int, 10)
	}
	if v.Kind != KindBinary {
		return v.Text
	}
	text := "0x" + v.Text
	if v.Len > int64(len(v.Text)/2) {
		text += "…(" + strconv.FormatInt(v.Len, 10) + " bytes)"
	}
	return text
}
