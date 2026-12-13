package database

import (
	"context"
	"fmt"
	"strings"

	"github.com/syurodev/fugue/internal/environments"
)

// The role check (layer 4b). Fugue's limits are a second wall; the first is the
// database role. A role that is a superuser, or may read or write server files,
// run programs or signal other backends, can do more than a bug in a limit should
// ever be allowed to reach, so on any label but dev the agent tools refuse it.
// On dev they run and say so.
const (
	pgRolePrivilegeSQL = `SELECT COALESCE((SELECT rolsuper FROM pg_roles WHERE rolname = current_user), false)
		OR pg_has_role(current_user, 'pg_read_server_files', 'MEMBER')
		OR pg_has_role(current_user, 'pg_write_server_files', 'MEMBER')
		OR pg_has_role(current_user, 'pg_execute_server_program', 'MEMBER')
		OR pg_has_role(current_user, 'pg_signal_backend', 'MEMBER')`
	// MySQL and MariaDB list global privileges in USER_PRIVILEGES under 'user'@'host'.
	myRolePrivilegeSQL = `SELECT GROUP_CONCAT(PRIVILEGE_TYPE) FROM information_schema.USER_PRIVILEGES
		WHERE GRANTEE LIKE CONCAT('''', SUBSTRING_INDEX(CURRENT_USER(), '@', 1), '''@%')`

	refuseRole = "the connection's database role is too powerful for an agent on a label other than dev " +
		"(a superuser, or able to read or write server files, run programs or signal sessions); use a read-only role"
	noteRoleUnread = "this connection's role could not be checked; it is allowed on dev only"
	noteRole       = "this connection's database role is more powerful than an agent needs (superuser or file, program or signal rights); " +
		"it is allowed on dev only; use a read-only role"
)

// roleState is what the server says of the connection's role.
type roleState int

const (
	roleModest roleState = iota
	rolePowerful
	roleUnknown
)

// checkAgentRole reads the privileges of the connection's role. It returns a note
// for the agent when the role is powerful (or cannot be read) and the label is dev,
// and a refusal when it is either on any other label.
func (s *Service) checkAgentRole(ctx context.Context, conn *Connection, c Conn) (note string, err error) {
	state := readRole(ctx, conn.Engine, c)
	if state == roleModest {
		return "", nil
	}
	if conn.EnvLabel != environments.TagDev {
		return "", refuse(refuseRole)
	}
	if state == roleUnknown {
		return noteRoleUnread, nil
	}
	return noteRole, nil
}

// readRole asks the server whether the role of the connection is powerful.
func readRole(ctx context.Context, engine Engine, c Conn) roleState {
	if engine == EnginePostgres {
		text, err := scalarText(ctx, c, pgRolePrivilegeSQL)
		switch {
		case err != nil:
			return roleUnknown
		case text == "true":
			return rolePowerful
		}
		return roleModest
	}
	text, err := scalarText(ctx, c, myRolePrivilegeSQL)
	if err != nil {
		return roleUnknown
	}
	for _, priv := range strings.Split(strings.ToUpper(text), ",") {
		switch strings.TrimSpace(priv) {
		case "SUPER", "FILE", "SYSTEM_VARIABLES_ADMIN":
			return rolePowerful
		}
	}
	return roleModest
}

// scalarText runs a statement the host wrote and returns its first cell as text.
func scalarText(ctx context.Context, c Conn, sql string) (string, error) {
	rs, err := c.Query(ctx, sql)
	if err != nil {
		return "", fmt.Errorf("read the role: %w", err)
	}
	text := ""
	for rs.Next() {
		vals, scanErr := rs.Scan(ScanMode{TextLimit: 1024})
		if scanErr == nil && len(vals) > 0 && vals[0].Kind != KindNull {
			text = agentCellText(&vals[0])
		}
	}
	rerr := rs.Err()
	rs.Close(ctx)
	if rerr != nil {
		return "", fmt.Errorf("read the role: %w", rerr)
	}
	return text, nil
}

// preflightRole opens a connection of its own just to check the role, for the
// calls that do not run a statement on one before they answer (the schema, and the
// card of a write on an engine that makes no estimate).
func (s *Service) preflightRole(ctx context.Context, conn *Connection, workspaceID string) (string, error) {
	c, release, err := s.openAgentConn(ctx, conn, workspaceID)
	if err != nil {
		return "", err
	}
	defer release()
	rctx, cancel := context.WithTimeout(ctx, agentGrace)
	defer cancel()
	return s.checkAgentRole(rctx, conn, c)
}
