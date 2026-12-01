// Sandboxed preload. Exposes a narrow, fixed API; the renderer never gets
// ipcRenderer, Node, or the socket. Ports are forwarded once to the page.
import { contextBridge, ipcRenderer } from "electron";

const config = ipcRenderer.sendSync("bench:config") as { variant: string; scenario: string; params: Record<string, string> };

type StreamEv = { msg?: unknown; end?: boolean; error?: { code: number; message: string } };
let streamCb: (id: number, ev: StreamEv) => void = () => {};
ipcRenderer.on("rpc:ev", (_e, id: number, ev: StreamEv) => streamCb(id, ev));
let chunkCb: () => void = () => {};
ipcRenderer.on("s0:chunk", () => chunkCb());

ipcRenderer.on("rpc-port", (e, purpose: string) => {
  window.postMessage({ t: "fugue-port", purpose }, "app://app", [...e.ports]);
});

contextBridge.exposeInMainWorld("fugue", {
  config,
  rpc: {
    unary: (path: string, body: Uint8Array) => ipcRenderer.invoke("rpc:unary", path, body),
    stream: (id: number, path: string, body: Uint8Array) => ipcRenderer.send("rpc:stream", id, path, body),
    cancel: (id: number) => ipcRenderer.send("rpc:cancel", id),
    onStream: (cb: typeof streamCb) => void (streamCb = cb),
  },
  requestPort: (purpose: string) => ipcRenderer.send("rpc-port:request", purpose),
  start: () => ipcRenderer.invoke("bench:start"),
  report: (json: string) => ipcRenderer.invoke("bench:report", json),
  s0: {
    echo: (b: Uint8Array) => ipcRenderer.invoke("s0:echo", b),
    push: (size: number, count: number) => ipcRenderer.invoke("s0:push", size, count),
    onChunk: (cb: () => void) => void (chunkCb = cb),
  },
});
