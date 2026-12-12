-- Database state of a host before migration 34 (FUG-298). The ssh_configs row
-- cfg-1 is the only configuration; the secrets are what beta builds and FUG-285
-- left behind. The seed lives here because the table-ownership gate keeps
-- ssh_configs out of Go string literals outside internal/sshconn.
INSERT INTO ssh_configs (config_id, scope_kind, scope_id, name, key_id, sealed_body, created_at, updated_at)
VALUES ('cfg-1', 'global', '', 'bastion', 'v1', x'00', 0, 0);

INSERT INTO secret_records (secret_id, scope_kind, scope_id, name, key_id, sealed_value, created_at, updated_at) VALUES
  ('a', 'global', '', 'ssh.cfg-1', 'v1', x'00', 0, 0),
  ('b', 'global', '', 'ssh.deploy', 'v1', x'00', 0, 0),
  ('c', 'global', '', 'SSH.x', 'v1', x'00', 0, 0),
  ('d', 'workspace', 'ws-1', 'ssh.cfg-1', 'v1', x'00', 0, 0),
  ('e', 'global', '', 'OPENAI_KEY', 'v1', x'00', 0, 0);

INSERT INTO secret_events (kind, secret_id, scope_kind, scope_id, name, recorded_at)
SELECT 'secret_put', secret_id, scope_kind, scope_id, name, 0 FROM secret_records;
