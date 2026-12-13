package database

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// AgentConnection is what an agent may know of a connection: how to name it and
// what it is. Never a host, a port, a user, a database or SSH data.
type AgentConnection struct {
	ID     string
	Name   string
	Engine Engine
	Label  string
	Global bool
}

// AgentConnections lists the connections visible from a workspace: the global
// ones and that workspace's, as an agent may see them.
func (s *Service) AgentConnections(ctx context.Context, workspaceID string) ([]AgentConnection, error) {
	if workspaceID == "" {
		return nil, refuse("the session is not bound to a workspace")
	}
	if _, err := s.requireUnlocked(); err != nil {
		return nil, err
	}
	listing, err := s.List(ctx, workspaceID)
	if err != nil {
		return nil, err
	}
	if listing.DetailsWithheld {
		return nil, errcode.New(errcode.FailedPrecondition, "vault is locked")
	}
	out := make([]AgentConnection, 0, len(listing.Connections))
	for i := range listing.Connections {
		c := &listing.Connections[i]
		out = append(out, AgentConnection{ID: c.ID, Name: c.Name, Engine: c.Engine, Label: c.EnvLabel, Global: c.Scope.Kind == ScopeGlobal})
	}
	return out, nil
}

// AgentRef is how an agent names a connection: its id, or its name when that is
// unique among the connections it may see.
func (s *Service) agentConnection(ctx context.Context, workspaceID, ref string) (*Connection, error) {
	list, err := s.AgentConnections(ctx, workspaceID)
	if err != nil {
		return nil, err
	}
	id, found := "", 0
	for i := range list {
		if list[i].ID == ref {
			id, found = ref, 1
			break
		}
		if list[i].Name == ref {
			id, found = list[i].ID, found+1
		}
	}
	if found != 1 {
		return nil, refuse("no connection of that name or id is visible to this session, or the name is ambiguous; use an id from fugue_db_connections")
	}
	c, err := s.Get(ctx, id, workspaceID)
	if err != nil {
		return nil, refuse("no connection of that name or id is visible to this session")
	}
	return &c, nil
}

// AgentInput is a call of fugue_db_query or fugue_db_explain.
type AgentInput struct {
	// Connection is an id or a name from AgentConnections.
	Connection  string
	WorkspaceID string
	SessionID   string
	SQL         string
}

// AgentQuery runs one read statement for an agent: the seven layers of
// database.mdx §9. A refusal is an error; a statement the server failed is in
// the result.
func (s *Service) AgentQuery(ctx context.Context, in *AgentInput) (AgentResult, error) {
	return s.agentRead(ctx, in, false)
}

// AgentExplain runs EXPLAIN without ANALYZE on one read statement. The host
// writes the EXPLAIN prefix and takes no option from the agent.
func (s *Service) AgentExplain(ctx context.Context, in *AgentInput) (AgentResult, error) {
	return s.agentRead(ctx, in, true)
}

func (s *Service) agentRead(ctx context.Context, in *AgentInput, explain bool) (AgentResult, error) {
	conn, err := s.agentConnection(ctx, in.WorkspaceID, in.Connection)
	if err != nil {
		return AgentResult{}, err
	}
	check := checkRead
	if explain {
		check = checkExplain
	}
	st, err := check(in.SQL, conn.Engine)
	if err != nil {
		return AgentResult{}, err
	}
	text := st.Text
	if explain {
		text = "EXPLAIN " + text
	}
	c, release, err := s.openAgentConn(ctx, conn, in.WorkspaceID)
	if err != nil {
		return AgentResult{}, err
	}
	defer release()
	return s.runAgentStatement(ctx, conn, c, text, true, s.agentLimits())
}
