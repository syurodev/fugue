package database

import (
	"regexp"
	"strconv"
	"strings"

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

// sensitiveMask says which result columns must not show their values. A
// connection with no sensitive pattern masks nothing. On one that has any:
//   - A column the server traced to a column of an ordinary table (PostgreSQL) is
//     masked when schema.table.column matches a pattern, on the table itself or on
//     any partition or inheritance ancestor of it (a leaf or a child is queried
//     under its own name, but its columns are its parent's).
//   - Every other column is masked, whatever the statement names or its type: one
//     traced to a view, a materialized view or a system relation, and every
//     untraced one (computed values, aggregates, whole rows, casts, anything on
//     MySQL, which traces nothing). A row can be read back as numbers, a view can
//     hide the table, and a computed column can wrap anything.
//
// The user chose to mark columns sensitive, so usability on that connection is the
// price. Masking hides values; it does not stop inference (a WHERE or a row count
// on a sensitive column still answers yes or no).
func sensitiveMask(c *Connection, cols []ResultColumn) []bool {
	mask := make([]bool, len(cols))
	if len(c.SensitiveColumns) == 0 {
		return mask
	}
	fold := c.Engine == EngineMySQL
	for i := range cols {
		col := &cols[i]
		if !isOrdinaryTable(col) {
			mask[i] = true
			continue
		}
		mask[i] = columnSensitive(c.SensitiveColumns, fold, col.SourceSchema, col.SourceTable, col.SourceColumn)
		for _, anc := range col.SourceAncestors {
			mask[i] = mask[i] || columnSensitive(c.SensitiveColumns, fold, anc.Schema, anc.Table, col.SourceColumn)
		}
	}
	return mask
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
