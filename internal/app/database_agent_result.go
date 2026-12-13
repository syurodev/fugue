package app

import (
	"encoding/json"

	"github.com/syurodev/fugue/internal/database"
)

type dbColumnData struct {
	Name string `json:"name"`
	Type string `json:"type"`
}

type dbErrorData struct {
	Code     string `json:"code"`
	SQLState string `json:"sqlstate,omitempty"`
	// Message is the server's text, redacted. It is data like the rows.
	Message string `json:"server_message,omitempty"`
}

// dbResultData is the data block of fugue_db_query, fugue_db_explain and
// fugue_db_execute.
type dbResultData struct {
	Columns      []dbColumnData `json:"columns"`
	Rows         [][]*string    `json:"rows"`
	RowCount     int            `json:"row_count"`
	TotalRows    *int64         `json:"total_rows,omitempty"`
	Truncated    bool           `json:"truncated"`
	RowsAffected *int64         `json:"rows_affected,omitempty"`
	Notices      []string       `json:"notices,omitempty"`
	RoleNote     string         `json:"role_note,omitempty"`
	Error        *dbErrorData   `json:"error,omitempty"`
}

// resultData shapes a result for the agent and keeps the whole answer inside the
// byte cap: the database service counted the rows, and this holds the envelope
// to the same bound.
func resultData(res *database.AgentResult) *dbResultData {
	out := &dbResultData{Columns: []dbColumnData{}, Rows: res.Rows, Truncated: res.Truncated, Notices: res.Notices, RoleNote: res.RoleNote}
	for i := range res.Columns {
		out.Columns = append(out.Columns, dbColumnData{Name: res.Columns[i].Name, Type: res.Columns[i].Type})
	}
	if out.Rows == nil {
		out.Rows = [][]*string{}
	}
	if res.TotalRows >= 0 {
		out.TotalRows = &res.TotalRows
	}
	if res.HasRowsAffected {
		out.RowsAffected = &res.RowsAffected
	}
	if res.Err != nil {
		out.Error = &dbErrorData{Code: string(res.Err.Code), SQLState: res.Err.SQLState, Message: res.Err.Message}
	}
	for len(out.Rows) > 0 && encodedLen(out) > database.AgentMaxBytes+dbResultSlack {
		out.Rows = out.Rows[:len(out.Rows)/2]
		out.Truncated, out.TotalRows = true, nil
	}
	out.RowCount = len(out.Rows)
	return out
}

func encodedLen(v any) int {
	raw, err := json.Marshal(v)
	if err != nil {
		return 1 << 30
	}
	return len(raw)
}
