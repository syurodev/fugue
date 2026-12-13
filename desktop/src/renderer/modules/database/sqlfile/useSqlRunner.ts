import { useEffect, useMemo, useSyncExternalStore } from "react";
import { useHostData } from "../../../data";
import type { RunnerContext, RunnerSnapshot, SqlFileRunner } from "./SqlFileRunner";
import { hostPorts, sqlRunners } from "./sqlRunners";

/** The runner of a file and what it shows. The context is read again on every render, so the runner follows the bar's choice. */
export function useSqlRunner(slotId: string, path: string, context: RunnerContext): { readonly runner: SqlFileRunner; readonly snapshot: RunnerSnapshot } {
  const data = useHostData();
  const ports = useMemo(() => hostPorts(data), [data]);
  const runner = sqlRunners.obtain(slotId, path, () => ({ ports, context }));
  useEffect(() => runner.setContext(context));
  const snapshot = useSyncExternalStore(runner.subscribe, runner.getSnapshot);
  return { runner, snapshot };
}
