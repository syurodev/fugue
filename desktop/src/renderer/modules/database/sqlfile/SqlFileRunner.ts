// The run state of one `.sql` file (FUG-293): its database session, the results it shows, its transaction, the prod warning it is waiting on
// and the Run All prompt. A class with a store contract (`subscribe`, `getSnapshot`) and every host call injected, so the state machine is
// tested without a host or React. The host decides what a statement is and what it needs; this holds only what the user sees.
//
// One run at a time per file: Run is off while a statement runs. The host may be busy for another reason (a page being read, an export), and
// then `busy` is set and Run is off until the host says it is free. That is a state, never an error.

import { DbFailure, type ResultVM, type RunOutcomeVM, type RunRequest, type RunResultVM, type SessionRef, type TxStateVM } from "../../../data";
import { errorOffset } from "./errorJump";
import { appendRun, applyRun, closeTab, NO_TABS, selectTab, type TabsState, tabsOfRun, togglePin, withPage } from "./resultTabs";
import { isWarningResult, reasonsOf, reasonsOfResult, type WarningAsk } from "./runAsk";
import { NO_TX, type TxEvent, type TxView, txReduce } from "./txMachine";

/** The host calls a runner makes; `hostPorts` builds them from the data layer. */
export interface RunnerPorts {
  openSession(connectionId: string, workspaceId: string): Promise<string>;
  closeSession(ref: SessionRef): Promise<void>;
  /** RunQuery. Every send carries the `acknowledged` the runner decides on, and nothing else sets it. */
  run(request: RunRequest): Promise<RunOutcomeVM>;
  cancel(ref: SessionRef): Promise<boolean>;
  fetchPage(ref: SessionRef & { readonly queryId: string; readonly pageRows: number }): Promise<ResultVM>;
  transactionState(ref: SessionRef): Promise<TxStateVM>;
  commit(ref: SessionRef): Promise<TxStateVM>;
  rollback(ref: SessionRef): Promise<TxStateVM>;
  /** Runs `fn` after `ms` and returns the function that cancels it. */
  schedule(fn: () => void, ms: number): () => void;
  newId(): string;
}

/** What the file's choice and its engine give a run. */
export interface RunnerContext {
  readonly connectionId: string;
  readonly workspaceId: string;
  /** The schema or database the session defaults to; "" is the connection's own. */
  readonly schema: string;
  /** The session-scoped statement that selects a schema, from the engine's spec. */
  readonly schemaStatement: (schema: string) => string;
  /** The buffer as it is now, for the error jump. */
  readonly docText: () => string;
  /** The connection's name and label, for the warning. */
  readonly connection: string;
  readonly label: string;
}

/** One statement to run, and where it is in the file. */
export interface RunItem {
  readonly text: string;
  readonly start: number;
  readonly end: number;
}

export interface StopPrompt {
  /** The server's message about the statement that failed (untrusted text). */
  readonly message: string;
  /** How many statements come after it. */
  readonly remaining: number;
}

export interface RunnerSnapshot {
  readonly phase: "idle" | "opening" | "running";
  /** The host is busy with something else on this session: Run waits. */
  readonly busy: boolean;
  readonly tabs: TabsState;
  readonly tx: TxView;
  readonly ask: WarningAsk | null;
  readonly stop: StopPrompt | null;
  /** A refusal that no tab shows (the vault is locked, the server is unreachable ...). */
  readonly failure: DbFailure | null;
  /** The server's message when selecting the schema failed (untrusted text). */
  readonly schemaNotice: string | null;
  /** Moves with every finished run: the history reads again. */
  readonly runs: number;
  /** Where the editor should jump: an offset in the file, and a counter so the same place can be asked again. */
  readonly jump: { readonly offset: number; readonly nonce: number } | null;
  readonly sessionId: string;
  /** The query id of the latest run: only its cells can still be read whole. */
  readonly liveQueryId: string;
}

const BUSY_POLL_MS = 750;
export const PAGE_ROWS = 500;

const asFailure = (e: unknown): DbFailure | null => (e instanceof DbFailure ? e : null);

/** A batch that stopped for the prod warning, and where it resumes once the user says so. */
interface Parked {
  readonly items: readonly RunItem[];
  readonly at: number;
  readonly askOnError: boolean;
}

export class SqlFileRunner {
  private snap: RunnerSnapshot = {
    phase: "idle",
    busy: false,
    tabs: NO_TABS,
    tx: NO_TX,
    ask: null,
    stop: null,
    failure: null,
    schemaNotice: null,
    runs: 0,
    jump: null,
    sessionId: "",
    liveQueryId: "",
  };
  private readonly listeners = new Set<() => void>();
  private appliedSchema = "";
  private runNumber = 0;
  private jumps = 0;
  /** The current run has replaced the unpinned tabs: its later statements add to them. */
  private replaced = false;
  private parked: Parked | null = null;
  private decide: ((go: boolean) => void) | null = null;
  private cancelPoll: (() => void) | null = null;
  private disposed = false;

  constructor(
    private readonly ports: RunnerPorts,
    private context: RunnerContext,
  ) {}

  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };
  readonly getSnapshot = (): RunnerSnapshot => this.snap;

  private set(patch: Partial<RunnerSnapshot>): void {
    this.snap = { ...this.snap, ...patch };
    for (const l of [...this.listeners]) l();
  }
  private tx(event: TxEvent): void {
    this.set({ tx: txReduce(this.snap.tx, event) });
  }
  private ref(): SessionRef {
    return { sessionId: this.snap.sessionId, workspaceId: this.context.workspaceId };
  }

  /** The file's connection, schema and readers, as they are now. Another connection ends the session; the next run opens a new one. */
  setContext(next: RunnerContext): void {
    const switched = next.connectionId !== this.context.connectionId || next.workspaceId !== this.context.workspaceId;
    const moved = switched || next.schema !== this.context.schema;
    this.context = next;
    // A warning names the connection it was raised for: after a change of connection or schema the acknowledgment must not go anywhere.
    if (moved && (this.parked !== null || this.snap.ask !== null)) {
      this.parked = null;
      this.set({ ask: null });
    }
    if (switched && this.snap.sessionId !== "") void this.endSession();
  }

  get holdsTransaction(): boolean {
    return this.snap.tx.state.open || this.snap.tx.state.failed;
  }

  // The session --------------------------------------------------------------------------------------------------------------------

  private async ensureSession(): Promise<void> {
    if (this.snap.sessionId !== "") return;
    this.set({ phase: "opening" });
    const sessionId = await this.ports.openSession(this.context.connectionId, this.context.workspaceId);
    this.appliedSchema = "";
    this.set({ sessionId });
  }

  /** Makes the chosen schema the session's default, once per session and choice. The statement is the engine's own and session-scoped. */
  private async applySchema(): Promise<void> {
    const { schema, schemaStatement } = this.context;
    if (schema === "" || schema === this.appliedSchema) return;
    const outcome = await this.ports.run({ ...this.ref(), sql: schemaStatement(schema), acknowledged: false });
    const error = outcome.results.find((r) => r.error)?.error;
    this.appliedSchema = error ? "" : schema;
    this.set({ schemaNotice: error ? error.message : null });
  }

  private async endSession(): Promise<void> {
    const ref = this.ref();
    this.cancelBusyWatch();
    this.set({ sessionId: "", busy: false, tabs: this.withoutCursors(this.snap.tabs), liveQueryId: "" });
    this.tx({ type: "session_gone" });
    if (ref.sessionId !== "") await this.ports.closeSession(ref).catch(() => undefined);
  }

  private withoutCursors(tabs: TabsState): TabsState {
    return { ...tabs, tabs: tabs.tabs.map((t) => (t.pageable ? { ...t, pageable: false } : t)) };
  }

  /** Closes the session (the host rolls an open transaction back). Idempotent; after it the runner is finished. */
  async dispose(): Promise<void> {
    if (this.disposed) return;
    this.disposed = true;
    this.decide?.(false);
    this.parked = null;
    await this.endSession();
    this.listeners.clear();
  }

  // Running -----------------------------------------------------------------------------------------------------------------------

  private get idle(): boolean {
    const s = this.snap;
    return !this.disposed && s.phase === "idle" && !s.busy && s.ask === null && s.stop === null;
  }

  /** Runs one piece of SQL (the statement at the caret, or the selection) as typed. The first send never carries the acknowledgment. */
  async run(item: RunItem): Promise<void> {
    if (!this.idle) return;
    this.begin();
    await this.batch({ items: [item], at: 0, askOnError: false }, false);
  }

  /** Runs the statements of the file one by one; a failed one asks Continue or Stop. */
  async runAll(items: readonly RunItem[]): Promise<void> {
    if (!this.idle || items.length === 0) return;
    this.begin();
    await this.batch({ items, at: 0, askOnError: true }, false);
  }

  private begin(): void {
    this.runNumber++;
    this.replaced = false;
    this.set({ failure: null, schemaNotice: null });
  }

  /** The user confirmed the warning of the statement the run stopped at: it is sent again, with the acknowledgment and for that send only. */
  async acknowledge(): Promise<void> {
    const parked = this.parked;
    if (!parked || this.snap.ask === null || this.snap.phase !== "idle") return;
    this.parked = null;
    this.set({ ask: null });
    await this.batch(parked, true);
  }

  /** The user closed the warning without confirming: nothing more runs. */
  dismissAsk(): void {
    if (this.snap.ask === null) return;
    this.parked = null;
    this.set({ ask: null, runs: this.snap.runs + 1 });
  }

  private async batch(from: Parked, acknowledgedFirst: boolean): Promise<void> {
    const { items, askOnError } = from;
    let acknowledged = acknowledgedFirst;
    let at = from.at;
    try {
      await this.ensureSession();
      await this.applySchema();
      for (; at < items.length; at++) {
        const item = items[at] as RunItem;
        this.set({ phase: "running" });
        this.tx({ type: "run_started" });
        let outcome: RunOutcomeVM;
        try {
          outcome = await this.ports.run({ ...this.ref(), sql: item.text, acknowledged });
        } catch (error) {
          // The host refused before running anything: the statement as a whole is what the dialog asks about.
          const failure = asFailure(error);
          if (failure?.kind === "warning_required") {
            this.park({ items, at, askOnError }, item, reasonsOf(failure.reasons));
            return await this.settle();
          }
          throw error;
        }
        // The acknowledgment was for the statement the user confirmed; the next one asks again if it needs to.
        acknowledged = false;
        const step = this.collect(outcome, item, items.length - 1 === at);
        if (step.refused) {
          const rest = { text: item.text.slice(step.refused.start - item.start), start: step.refused.start, end: item.end };
          this.park({ items: items.map((it, i) => (i === at ? rest : it)), at, askOnError }, rest, reasonsOfResult(step.refused));
          return await this.settle();
        }
        if (step.failure !== null && askOnError && at < items.length - 1) {
          if (!(await this.askToContinue(step.failure, items.length - 1 - at))) break;
        } else if (step.failure !== null) break;
      }
    } catch (error) {
      this.fail(error);
    }
    await this.settle(true);
  }

  private park(parked: Parked, item: RunItem, reasons: WarningAsk["reasons"]): void {
    this.parked = parked;
    this.set({ ask: { sql: item.text, offset: item.start, reasons, connection: this.context.connection, label: this.context.label } });
  }

  /** The end of a batch: the transaction is read again from the host, the history is told, and Run is back. */
  private async settle(finished = false): Promise<void> {
    await this.syncTx();
    this.set({ phase: "idle", ...(finished ? { runs: this.snap.runs + 1 } : {}) });
  }

  /** The outcome of one statement: its tabs on screen, the jump to where it failed, and the result the host refused to run (a mid-run warning). */
  private collect(outcome: RunOutcomeVM, item: RunItem, last: boolean): { refused: RunResultVM | null; failure: string | null } {
    const refused = outcome.results.find(isWarningResult) ?? null;
    const absolute = (r: RunResultVM): RunResultVM => ({ ...r, start: item.start + r.start, end: item.start + r.end });
    const shown = outcome.results.filter((r) => r !== refused).map(absolute);
    // Each tab holds the statement that made it, not the whole selection, so Export reads exactly that statement ("" when the host's offsets do not say).
    const statementOf = (r: RunResultVM): string =>
      r.end > r.start && r.end - item.start <= item.text.length ? item.text.slice(r.start - item.start, r.end - item.start) : "";
    const fresh = tabsOfRun(
      this.runNumber,
      outcome.queryId,
      shown,
      statementOf,
      () => this.ports.newId(),
      (r, lastResult) => last && lastResult && r.hasMore && !r.error,
    );
    if (!this.replaced && (refused === null || fresh.length > 0)) {
      this.set({ tabs: applyRun(this.snap.tabs, fresh), liveQueryId: outcome.queryId });
      this.replaced = true;
    } else {
      this.set({ tabs: appendRun(this.snap.tabs, fresh), liveQueryId: outcome.queryId });
    }
    const failed = shown.find((r) => r.error);
    if (failed) this.jumpTo(failed);
    return { refused: refused ? absolute(refused) : null, failure: failed?.error?.message ?? null };
  }

  private jumpTo(failed: RunResultVM): void {
    const offset = errorOffset(this.context.docText(), failed.start, failed.end, failed.error?.position ?? 0);
    if (offset !== null) this.set({ jump: { offset, nonce: ++this.jumps } });
  }

  private askToContinue(message: string, remaining: number): Promise<boolean> {
    this.set({ phase: "idle", stop: { message, remaining } });
    return new Promise((resolve) => {
      this.decide = (go) => {
        this.decide = null;
        this.set({ stop: null, phase: "running" });
        resolve(go);
      };
    });
  }

  /** Run All asked Continue or Stop: the user chose. */
  answerStop(go: boolean): void {
    this.decide?.(go);
  }

  /** Stops the statement that runs now (the host cancels it), or the Run All that waits for an answer. */
  async stop(): Promise<void> {
    if (this.decide) {
      this.decide(false);
      return;
    }
    if (this.snap.phase === "running") await this.ports.cancel(this.ref()).catch(() => false);
  }

  private fail(error: unknown): void {
    const failure = asFailure(error) ?? new DbFailure("failed");
    if (failure.kind === "busy") {
      this.set({ busy: true });
      this.watchBusy();
    } else if (failure.kind === "session_gone") {
      this.set({ sessionId: "", tabs: this.withoutCursors(this.snap.tabs), failure });
      this.tx({ type: "session_gone" });
    } else {
      this.set({ failure });
    }
  }

  // Busy ----------------------------------------------------------------------------------------------------------------------------

  /** The host answers `busy` while a statement, a page or an export holds the session. Polls its state until it is free. */
  private watchBusy(): void {
    if (this.cancelPoll || this.disposed) return;
    const tick = (): void => {
      this.cancelPoll = null;
      void this.ports.transactionState(this.ref()).then(
        (state) => {
          if (this.disposed) return;
          if (state.running) this.cancelPoll = this.ports.schedule(tick, BUSY_POLL_MS);
          else {
            this.set({ busy: false });
            this.tx({ type: "synced", state });
          }
        },
        () => {
          if (!this.disposed) this.set({ busy: false });
        },
      );
    };
    this.cancelPoll = this.ports.schedule(tick, BUSY_POLL_MS);
  }

  private cancelBusyWatch(): void {
    this.cancelPoll?.();
    this.cancelPoll = null;
  }

  // The transaction -------------------------------------------------------------------------------------------------------------

  private async syncTx(): Promise<void> {
    if (this.snap.sessionId === "") return;
    try {
      this.tx({ type: "synced", state: await this.ports.transactionState(this.ref()) });
    } catch (error) {
      this.fail(error);
    }
  }

  async commit(): Promise<void> {
    await this.endTx((ref) => this.ports.commit(ref));
  }

  async rollback(): Promise<void> {
    await this.endTx((ref) => this.ports.rollback(ref));
  }

  private async endTx(call: (ref: SessionRef) => Promise<TxStateVM>): Promise<void> {
    if (this.snap.sessionId === "" || this.snap.phase !== "idle") return;
    this.set({ failure: null });
    try {
      this.tx({ type: "synced", state: await call(this.ref()) });
    } catch (error) {
      this.fail(error);
    }
  }

  /** The user was told the transaction was lost. */
  seenLost(): void {
    this.tx({ type: "lost_seen" });
  }

  // Tabs ------------------------------------------------------------------------------------------------------------------------

  select(id: string): void {
    this.set({ tabs: selectTab(this.snap.tabs, id) });
  }
  pin(id: string): void {
    this.set({ tabs: togglePin(this.snap.tabs, id) });
  }
  closeResult(id: string): void {
    this.set({ tabs: closeTab(this.snap.tabs, id) });
  }

  /** Reads the next page of a tab whose cursor the host still holds. Busy makes the file busy; an expired cursor ends paging for the tab. */
  async loadMore(id: string): Promise<void> {
    const tab = this.snap.tabs.tabs.find((t) => t.id === id);
    if (!tab?.pageable || !tab.grid.hasMore || this.snap.phase !== "idle" || this.snap.sessionId === "") return;
    try {
      const page = await this.ports.fetchPage({ ...this.ref(), queryId: tab.queryId, pageRows: PAGE_ROWS });
      this.set({ tabs: withPage(this.snap.tabs, id, page) });
    } catch (error) {
      const failure = asFailure(error);
      if (failure?.kind === "cursor_expired") {
        this.set({ tabs: { ...this.snap.tabs, tabs: this.snap.tabs.tabs.map((t) => (t.id === id ? { ...t, pageable: false } : t)) } });
      } else this.fail(error);
    }
  }
}
