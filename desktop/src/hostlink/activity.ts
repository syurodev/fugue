// Queries active sessions and teams over an already-helloed HTTP/2 session
// inside the trusted hostlink process so the main-process close guard can ask
// before closing the last window without widening the renderer allowlist.

import type http2 from "node:http2";
import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { ListTeamsRequestSchema, ListTeamsResponseSchema } from "../gen/fugue/tasks/v1/tasks_pb";
import { ListSessionsRequestSchema, ListSessionsResponseSchema } from "../gen/fugue/vendors/v1/vendors_pb";
import { unaryRaw } from "./unary";

const LIST_SESSIONS_PATH = "/fugue.vendors.v1.VendorService/ListSessions";
const LIST_TEAMS_PATH = "/fugue.tasks.v1.TaskService/ListTeams";
const DEFAULT_ACTIVITY_TIMEOUT_MS = 1500;
const MAX_ACTIVITY_RESPONSE_BYTES = 1024 * 1024;

export interface ActiveWorkCount {
  readonly activeSessions: number;
  readonly activeTeams: number;
}

const ACTIVE_SESSION_STATES: ReadonlySet<string> = new Set(["starting", "running", "awaiting_approval"]);
const ACTIVE_TEAM_STATES: ReadonlySet<string> = new Set(["active"]);

export function countActiveSessions(states: readonly string[]): number {
  let count = 0;
  for (const state of states) {
    if (ACTIVE_SESSION_STATES.has(state)) count++;
  }
  return count;
}

export function countActiveTeams(teams: readonly { state: string; runningCount: number; askingCount: number }[]): number {
  let count = 0;
  for (const team of teams) {
    if (ACTIVE_TEAM_STATES.has(team.state) || team.runningCount > 0 || team.askingCount > 0) count++;
  }
  return count;
}

async function unaryProto(session: http2.ClientHttp2Session, path: string, body: Uint8Array, timeoutMs: number): Promise<Uint8Array | null> {
  const answer = await unaryRaw(session, path, body, timeoutMs, MAX_ACTIVITY_RESPONSE_BYTES);
  return answer?.status === 200 ? answer.body : null;
}

export async function queryActiveWork(session: http2.ClientHttp2Session | null, timeoutMs: number = DEFAULT_ACTIVITY_TIMEOUT_MS): Promise<ActiveWorkCount> {
  if (!session || session.closed || session.destroyed) {
    return { activeSessions: 0, activeTeams: 0 };
  }
  const [sessionsBytes, teamsBytes] = await Promise.all([
    unaryProto(session, LIST_SESSIONS_PATH, toBinary(ListSessionsRequestSchema, create(ListSessionsRequestSchema, {})), timeoutMs),
    unaryProto(session, LIST_TEAMS_PATH, toBinary(ListTeamsRequestSchema, create(ListTeamsRequestSchema, {})), timeoutMs),
  ]);
  let activeSessions = 0;
  if (sessionsBytes) {
    try {
      const res = fromBinary(ListSessionsResponseSchema, sessionsBytes);
      activeSessions = countActiveSessions(res.sessions.map((s) => s.state));
    } catch {
      activeSessions = 0;
    }
  }
  let activeTeams = 0;
  if (teamsBytes) {
    try {
      const res = fromBinary(ListTeamsResponseSchema, teamsBytes);
      activeTeams = countActiveTeams(res.teams);
    } catch {
      activeTeams = 0;
    }
  }
  return { activeSessions, activeTeams };
}
