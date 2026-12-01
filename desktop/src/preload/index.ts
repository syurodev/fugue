// Sandboxed preload script. It exposes one function and nothing else: the
// renderer never sees ipcRenderer, Node or the socket. The hostlink port the
// main process sends back is forwarded to the page as a window message,
// because a MessagePort cannot cross the context bridge.
import { contextBridge, ipcRenderer } from "electron";

const APP_ORIGIN = "app://app";

ipcRenderer.on("fugue:port", (event) => {
  window.postMessage({ type: "fugue-port" }, APP_ORIGIN, [...event.ports]);
});

contextBridge.exposeInMainWorld("fugue", {
  requestPort: (): void => ipcRenderer.send("fugue:request-port"),
});
