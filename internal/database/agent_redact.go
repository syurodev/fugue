package database

import (
	"regexp"
	"strconv"
	"strings"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/secrets"
)

// credentialHashes are the shapes of stored account credentials: MySQL's
// *<40 hex> and IDENTIFIED BY PASSWORD '...', PostgreSQL's md5 and SCRAM verifiers.
var credentialHashes = regexp.MustCompile(`(?i)\*[0-9a-f]{40}\b|\bmd5[0-9a-f]{32}\b|SCRAM-SHA-256\$[^\s'"]+|\$A\$\d{3}\$[^\s'"]+|IDENTIFIED\s+(?:WITH\s+\w+\s+)?(?:BY|AS|VIA|USING)\s+(?:PASSWORD\s+)?'[^']*'`)

// maskText hides the secrets in text that goes to an agent (layer 6): the
// shapes the secret scanner knows (AWS keys, JWTs, tokens, key=value
// assignments), stored credential hashes, and the values the host knows are
// secret. It works on one text at a time: a value cut up or recoded by the SQL
// (substr, reverse, base64) is no longer the shape it looks for.
func (s *Service) maskText(text string) string {
	if text == "" {
		return text
	}
	text = credentialHashes.ReplaceAllString(text, "[secret:credential-hash]")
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

// sensitiveMask says which result columns must not show their values.
//   - A column the server traced to its table (PostgreSQL) is masked when
//     schema.table.column matches a pattern.
//   - An untraced column (MySQL traces none; a computed value, a whole row, a cast
//     or an alias is untraced on both) is masked when its own name matches a
//     pattern's column, or the statement names a sensitive column anywhere.
//   - When the statement names a table that has a sensitive column, every untraced
//     column is masked, whatever its type: a row can be read back as numbers
//     (ascii(substr(t::text, 1, 1)), get_byte). Traced columns keep their values.
//
// Over-masking is the safe side. It hides values; it does not stop inference
// (a WHERE or a row count on a sensitive column still answers yes or no).
func sensitiveMask(c *Connection, cols []ResultColumn, sql string) []bool {
	mask := make([]bool, len(cols))
	targets := sensitiveColumnPatterns(c.SensitiveColumns)
	if len(targets) == 0 {
		return mask
	}
	touches, mentions := sensitiveReach(c.SensitiveColumns, classify.Names(sql, kindDialect(c.Engine)))
	fold := c.Engine == EngineMySQL
	for i := range cols {
		col := &cols[i]
		switch {
		case isOrdinaryTable(col):
			mask[i] = columnSensitive(c.SensitiveColumns, fold, col.SourceSchema, col.SourceTable, col.SourceColumn)
		case col.SourceColumn != "":
			// Traced to a view, a materialized view, a foreign table or a system
			// relation: its values may be another relation's sensitive ones (a view
			// over the table, pg_stats), so it cannot count as clean.
			mask[i] = true
		case mentions || matchesAny(targets, col.Name):
			mask[i] = true
		case touches:
			mask[i] = true
		}
	}
	return mask
}

// sensitiveReach says whether the names of a statement include a table that has a
// sensitive column (touches) or a sensitive column itself (mentions). A pattern
// that names every table counts as touched by every statement.
func sensitiveReach(patterns, names []string) (touches, mentions bool) {
	for _, p := range patterns {
		seg := strings.Split(p, ".")
		if len(seg) != 3 {
			continue
		}
		for _, name := range names {
			touches = touches || segmentMatch(seg[1], name, true)
			mentions = mentions || segmentMatch(seg[2], name, true)
		}
	}
	return touches, mentions
}

// isOrdinaryTable says the server traced the column to a column of an ordinary
// table in a user schema, the only source the schema.table.column patterns can
// judge.
func isOrdinaryTable(col *ResultColumn) bool {
	if col.SourceColumn == "" || (col.SourceRelKind != "r" && col.SourceRelKind != "p") {
		return false
	}
	return col.SourceSchema != "pg_catalog" && col.SourceSchema != "information_schema" && !strings.HasPrefix(col.SourceSchema, "pg_")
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
