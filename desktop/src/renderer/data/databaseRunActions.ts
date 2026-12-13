// Calls that run SQL from a file (FUG-293): RunQuery, the transaction of a session, the history and the completion snapshot. Every call is
// classified into a DbFailure and every answer is mapped to a view model. A statement the server refused is a result with an `error`, not a
// failure; the host's own refusals (the prod warning, a busy session) are failures a view handles by kind.

import type { Client } from "@connectrpc/connect";
import type { DatabaseService } from "../../gen/fugue/database/v1/database_pb";
import { byteOffsetMap } from "../../shared/sqlSplit";
import type { SessionRef } from "./databaseQueryActions";
import { completionFromProto, historyFromProto, runFromProto, txFromProto } from "./databaseRunMappers";
import type { CompletionVM, HistoryEntryVM, RunOutcomeVM, TxStateVM } from "./databaseRunTypes";
import { classifyDbError } from "./databaseTypes";

export interface RunRequest extends SessionRef {
  readonly sql: string;
  /** The user saw the prod warning. Only a dialog the user confirmed may set it; it is never carried over to the next run. */
  readonly acknowledged: boolean;
}

export interface HistoryQuery {
  readonly connectionId: string;
  readonly workspaceId: string;
  /** Entries whose SQL contains this, ignoring case. */
  readonly search: string;
}

export interface DbRunActions {
  /** Runs the SQL as typed. The first page of every result comes back; the host stops the run at the first error. */
  run(request: RunRequest, signal?: AbortSignal): Promise<RunOutcomeVM>;
  transactionState(ref: SessionRef): Promise<TxStateVM>;
  commit(ref: SessionRef): Promise<TxStateVM>;
  rollback(ref: SessionRef): Promise<TxStateVM>;
  history(query: HistoryQuery): Promise<readonly HistoryEntryVM[]>;
  completion(connectionId: string, workspaceId: string, schemas: readonly string[]): Promise<CompletionVM>;
}

async function plain<T>(call: () => Promise<T>): Promise<T> {
  try {
    return await call();
  } catch (error) {
    throw classifyDbError(error);
  }
}

/** The most history entries one search asks for (the host's own cap). */
export const HISTORY_LIMIT = 500;

export function createDatabaseRunActions(client: Client<typeof DatabaseService>): DbRunActions {
  return {
    run: (r, signal) =>
      plain(async () => {
        const res = await client.runQuery(
          { sessionId: r.sessionId, workspaceId: r.workspaceId, sql: r.sql, pageRows: 0, acknowledgedWarning: r.acknowledged },
          signal ? { signal } : undefined,
        );
        return runFromProto(res, byteOffsetMap(r.sql));
      }),
    transactionState: (ref) =>
      plain(async () => txFromProto((await client.transactionState({ sessionId: ref.sessionId, workspaceId: ref.workspaceId })).state)),
    commit: (ref) => plain(async () => txFromProto((await client.commit({ sessionId: ref.sessionId, workspaceId: ref.workspaceId })).state)),
    rollback: (ref) => plain(async () => txFromProto((await client.rollback({ sessionId: ref.sessionId, workspaceId: ref.workspaceId })).state)),
    history: (q) =>
      plain(async () => {
        const res = await client.listHistory({ connectionId: q.connectionId, workspaceId: q.workspaceId, search: q.search, limit: HISTORY_LIMIT });
        return res.entries.map(historyFromProto);
      }),
    completion: (connectionId, workspaceId, schemas) =>
      plain(async () => completionFromProto(await client.completionSnapshot({ id: connectionId, workspaceId, database: "", schemas: [...schemas] }))),
  };
}
