// A vendor swarm worker's label (FUG-184). The host passes the worker's full UUID as display
// metadata; the chip shows only its first 8 hex characters and the tooltip the full id. The id is
// re-checked here because it began as untrusted vendor wire data: anything that is not a UUID gets
// no label. It is not a Fugue team member and never uses team wording.

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export interface WorkerLabel {
  /** The chip text: `agy worker <uuid8>`. */
  readonly label: string;
  /** The tooltip: the full worker id. */
  readonly title: string;
}

export function workerLabel(workerId: string | undefined): WorkerLabel | undefined {
  if (!workerId || !UUID.test(workerId)) return undefined;
  const id = workerId.toLowerCase();
  return { label: `agy worker ${id.slice(0, 8)}`, title: `agy worker ${id}` };
}
