// The renderer's RPC Web Worker: it holds the MessagePort to the hostlink and
// decodes everything that comes back (desktop-shell ES-02, §4).
import type { MainToWorker, PortEnd, WorkerToMain } from "./messages";
import { RpcWorkerCore } from "./workerCore";

interface WorkerScope {
  postMessage(message: WorkerToMain, transfer?: Transferable[]): void;
  onmessage: ((event: { data: MainToWorker; ports: readonly PortEnd[] }) => void) | null;
}

const scope = self as unknown as WorkerScope;
const core = new RpcWorkerCore({ post: (m, transfer) => scope.postMessage(m, transfer) });
scope.onmessage = (event) => core.handle(event.data, event.ports);
