// View models of running SQL from a file (FUG-293, fugue.database.v1 RunQuery, the transaction calls, history and the completion snapshot).
// The proto messages stop at databaseRunMappers.ts. Everything here that a server or another tool wrote (a message, a notice, a statement in
// the history) is untrusted text: a view shows it through ServerText or visibleSql and never as markup or a link.

import type { ResultVM } from "./databaseQueryTypes";

/** What the host's classifier made of a statement (DB-21). `unknown` is treated as a write. */
export type StatementKindVM = "read" | "write" | "ddl" | "unknown";

/** One statement's outcome, or one result set of it. Offsets are UTF-16 offsets in the SQL that was sent. */
export interface RunResultVM extends ResultVM {
  /** The position of the result in its run. */
  readonly index: number;
  readonly kind: StatementKindVM;
  /** Where the statement starts and ends in the text that was sent (UTF-16 units). */
  readonly start: number;
  readonly end: number;
  /** The host's remarks: `no_where` for an UPDATE or DELETE without WHERE. */
  readonly warnings: readonly string[];
  /** More rows exist that nothing serves: the statement was not the last of its run. */
  readonly cut: boolean;
  /** Null when the statement reported none. */
  readonly rowsAffected: number | null;
  readonly notices: readonly string[];
}

export interface RunOutcomeVM {
  readonly queryId: string;
  readonly results: readonly RunResultVM[];
}

/** The transaction of a session. `failed`: it accepts only a rollback. `running`: a statement runs, and the state is the one before it. */
export interface TxStateVM {
  readonly open: boolean;
  readonly failed: boolean;
  readonly running: boolean;
}

export const NO_TRANSACTION: TxStateVM = { open: false, failed: false, running: false };

export type HistorySourceVM = "user" | "agent";

export interface HistoryEntryVM {
  readonly id: string;
  readonly connectionId: string;
  /** The statement; secrets in it were replaced by the host before it was stored. */
  readonly sql: string;
  readonly sqlTruncated: boolean;
  readonly startedAtMs: number;
  readonly durationMs: number;
  readonly rows: number;
  /** The code of the failure, "" when it ran. */
  readonly errorCode: string;
  readonly source: HistorySourceVM;
  readonly redacted: boolean;
}

export interface CompletionColumnVM {
  /** Exact; the text to insert (quote it when it is not a plain name). */
  readonly name: string;
  readonly type: string;
}

export interface CompletionTableVM {
  readonly name: string;
  readonly kind: string;
  readonly columns: readonly CompletionColumnVM[];
}

export interface CompletionSchemaVM {
  readonly name: string;
  readonly tables: readonly CompletionTableVM[];
}

export interface CompletionVM {
  readonly schemas: readonly CompletionSchemaVM[];
  /** The 20,000 column or 2 MiB cap stopped the snapshot. */
  readonly truncated: boolean;
}

export const NO_COMPLETION: CompletionVM = { schemas: [], truncated: false };
