// The runners of the open `.sql` files (FUG-293): one per file, made when the file is first shown and ended when its tab closes. The registry
// outlives the editor, so choosing another tab (which unmounts the editor) keeps the session and its open transaction.

import type { HostData } from "../../../data";
import { notifyUnsaved } from "../../../slot";
import { type RunnerContext, type RunnerPorts, SqlFileRunner } from "./SqlFileRunner";

export function hostPorts(data: HostData): RunnerPorts {
  return {
    openSession: (connectionId, workspaceId) => data.databaseQuery.openSession(connectionId, workspaceId),
    closeSession: (ref) => data.databaseQuery.closeSession(ref),
    run: (request) => data.databaseRun.run(request),
    cancel: (ref) => data.databaseQuery.cancel(ref),
    fetchPage: (ref) => data.databaseQuery.fetchPage(ref),
    transactionState: (ref) => data.databaseRun.transactionState(ref),
    commit: (ref) => data.databaseRun.commit(ref),
    rollback: (ref) => data.databaseRun.rollback(ref),
    schedule: (fn, ms) => {
      const timer = setTimeout(fn, ms);
      return () => clearTimeout(timer);
    },
    newId: () => crypto.randomUUID(),
  };
}

const keyOf = (slotId: string, path: string): string => `${slotId}\u0000${path}`;

export class SqlRunners {
  private readonly runners = new Map<string, SqlFileRunner>();

  /** The runner of a file, made on first use. */
  obtain(slotId: string, path: string, make: () => { ports: RunnerPorts; context: RunnerContext }): SqlFileRunner {
    const key = keyOf(slotId, path);
    const known = this.runners.get(key);
    if (known) return known;
    const { ports, context } = make();
    const runner = new SqlFileRunner(ports, context);
    // The window's count of what a close would lose follows the transactions.
    runner.subscribe(() => notifyUnsaved());
    this.runners.set(key, runner);
    return runner;
  }

  /** The tab closed: its session ends, and the host rolls back what it had open. */
  release(slotId: string, path: string): void {
    const key = keyOf(slotId, path);
    const runner = this.runners.get(key);
    if (!runner) return;
    this.runners.delete(key);
    void runner.dispose().then(() => notifyUnsaved());
  }

  holds(slotId: string, path: string): boolean {
    return this.runners.get(keyOf(slotId, path))?.holdsTransaction ?? false;
  }

  /** Rolls the open transaction back (the user chose to close anyway); true when it ended. */
  async endHeld(slotId: string, path: string): Promise<boolean> {
    const runner = this.runners.get(keyOf(slotId, path));
    if (!runner?.holdsTransaction) return true;
    await runner.rollback();
    return !runner.holdsTransaction;
  }
}

export const sqlRunners = new SqlRunners();
