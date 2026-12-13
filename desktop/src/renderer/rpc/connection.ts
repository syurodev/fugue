// Sets up the renderer's side of the host connection: the RPC worker, the
// request for a hostlink port through the preload bridge, and the Transport
// UI code builds its clients on.
import type { Transport } from "@connectrpc/connect";
import type { AgentUiBridge } from "../../shared/agentUi";
import type { DatabaseExportBridge } from "../../shared/databaseExport";
import type { FolderPickerBridge } from "../../shared/folderPicker";
import type { KeyFilePickerBridge } from "../../shared/keyFilePicker";
import type { LocalFilesBridge } from "../../shared/localFiles";
import type { MemoryFilesBridge } from "../../shared/memoryFiles";
import type { MenuCommandsBridge } from "../../shared/menuCommands";
import type { UnsavedGateBridge, WindowControlsBridge } from "../../shared/windowControls";
import { WorkerLink } from "./link";
import { createWorkerTransport } from "./transport";
import RpcWorker from "./worker?worker";

/** What the preload script exposes on `window`. */
export interface FugueBridge
  extends Partial<FolderPickerBridge>,
    Partial<KeyFilePickerBridge>,
    Partial<MemoryFilesBridge>,
    Partial<LocalFilesBridge>,
    Partial<UnsavedGateBridge> {
  /** Asks the main process for a new hostlink port; it arrives as a window message. */
  requestPort(): void;
  readonly windowControls?: WindowControlsBridge;
  readonly menuCommands?: MenuCommandsBridge;
  /** Which window handles an agent request (FUG-303). Absent in a browser preview. */
  readonly agentUi?: AgentUiBridge;
  /** The save dialog of the database export and its one-time grant (FUG-306). Absent in a browser preview. */
  readonly databaseExport?: DatabaseExportBridge;
}

declare global {
  interface Window {
    readonly fugue: FugueBridge;
    readonly windowControls?: WindowControlsBridge;
  }
}

/** The page the app is served from; ports are only trusted from it. */
const APP_ORIGIN = "app://app";

export interface HostConnection {
  transport: Transport;
  link: WorkerLink;
}

export function connectToHost(bridge: FugueBridge = window.fugue): HostConnection {
  const link = new WorkerLink(new RpcWorker(), () => bridge.requestPort());
  window.addEventListener("message", (event: MessageEvent) => {
    const data = event.data as { type?: unknown } | null;
    if (event.source !== window || event.origin !== APP_ORIGIN || data?.type !== "fugue-port" || event.ports.length !== 1) return;
    const port = event.ports[0];
    if (port) link.attachPort(port);
  });
  bridge.requestPort();
  return { transport: createWorkerTransport(link), link };
}
