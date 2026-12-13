// Test fakes of the SQL file runner (FUG-293): the host calls, and the results a run answers with.

import { DbFailure, type ResultVM, type RunOutcomeVM, type RunRequest, type RunResultVM, type SessionRef, type TxStateVM } from "../../../data";
import { type RunItem, type RunnerContext, type RunnerPorts, SqlFileRunner } from "./SqlFileRunner";

export const NONE: TxStateVM = { open: false, failed: false, running: false };
export const OPEN: TxStateVM = { open: true, failed: false, running: false };

export const col = { name: "id", typeName: "int4", nullable: undefined, sourceSchema: "", sourceTable: "", sourceColumn: "" };
export const cell = { kind: "int" as const, text: "1", length: 0, truncated: false };

/** A result the way the mapper builds it: offsets are those of the text that was sent. */
export function result(extra: Partial<RunResultVM> = {}): RunResultVM {
  return {
    columns: [col],
    rows: [[cell]],
    hasMore: false,
    durationMs: 2,
    error: null,
    index: 0,
    kind: "read",
    start: 0,
    end: 8,
    warnings: [],
    cut: false,
    rowsAffected: null,
    notices: [],
    ...extra,
  };
}

export const failed = (message: string, position = 0, extra: Partial<RunResultVM> = {}) =>
  result({ columns: [], rows: [], error: { code: "database.query_failed", sqlState: "42601", message, position }, ...extra });

export type Script = (request: RunRequest, ports: Fake) => RunOutcomeVM | Promise<RunOutcomeVM>;

export class Fake implements RunnerPorts {
  runs: RunRequest[] = [];
  opened: string[] = [];
  closed: SessionRef[] = [];
  cancels = 0;
  commits = 0;
  rollbacks = 0;
  tx: TxStateVM = NONE;
  openError: DbFailure | null = null;
  pages: ResultVM[] = [];
  fetches: { queryId: string }[] = [];
  txError: DbFailure | null = null;
  timers: (() => void)[] = [];
  ids = 0;
  constructor(public script: Script) {}
  openSession(connectionId: string): Promise<string> {
    if (this.openError) return Promise.reject(this.openError);
    const id = `s-${this.opened.length + 1}`;
    this.opened.push(`${id}:${connectionId}`);
    return Promise.resolve(id);
  }
  closeSession(ref: SessionRef): Promise<void> {
    this.closed.push(ref);
    this.tx = NONE;
    return Promise.resolve();
  }
  async run(request: RunRequest): Promise<RunOutcomeVM> {
    this.runs.push(request);
    return this.script(request, this);
  }
  cancel(): Promise<boolean> {
    this.cancels++;
    return Promise.resolve(true);
  }
  fetchPage(ref: { queryId: string }): Promise<ResultVM> {
    this.fetches.push({ queryId: ref.queryId });
    const next = this.pages.shift();
    return next ? Promise.resolve(next) : Promise.reject(new DbFailure("cursor_expired"));
  }
  transactionState(): Promise<TxStateVM> {
    return this.txError ? Promise.reject(this.txError) : Promise.resolve(this.tx);
  }
  commit(): Promise<TxStateVM> {
    this.commits++;
    this.tx = NONE;
    return Promise.resolve(this.tx);
  }
  rollback(): Promise<TxStateVM> {
    this.rollbacks++;
    this.tx = NONE;
    return Promise.resolve(this.tx);
  }
  schedule(fn: () => void): () => void {
    this.timers.push(fn);
    return () => {
      this.timers = this.timers.filter((t) => t !== fn);
    };
  }
  newId(): string {
    return `id-${++this.ids}`;
  }
  /** Runs the one timer that waits, as the clock would. */
  async tick(): Promise<void> {
    const next = this.timers.shift();
    next?.();
    await flush();
  }
}

export const flush = async () => {
  for (let i = 0; i < 8; i++) await Promise.resolve();
};

export const ok = (...results: RunResultVM[]): RunOutcomeVM => ({ queryId: "q1", results });

export function context(over: Partial<RunnerContext> = {}): RunnerContext {
  return {
    connectionId: "db-prod",
    workspaceId: "ws",
    schema: "",
    schemaStatement: (s) => `SET search_path TO "${s}"`,
    docText: () => "SELECT 1;\nUPDATE t SET a = 1;\nSELECT 3;",
    connection: "Orders (RDS)",
    label: "prod",
    ...over,
  };
}

export const item = (text: string, start = 0): RunItem => ({ text, start, end: start + text.length });

export function setup(script: Script, ctx: Partial<RunnerContext> = {}) {
  const fake = new Fake(script);
  const runner = new SqlFileRunner(fake, context(ctx));
  return { fake, runner };
}
