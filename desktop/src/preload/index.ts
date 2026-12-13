// Sandboxed preload script. The renderer never sees ipcRenderer, Node, or the
// socket. The hostlink port is forwarded to the page as a window message, and
// windowControls exposes strictly allowlisted window chrome actions.
import { contextBridge, type IpcRendererEvent, ipcRenderer } from "electron";
import { AGENT_UI_CLAIM_CHANNEL, type AgentUiBridge } from "../shared/agentUi";
import { type DatabaseExportBridge, DB_EXPORT_CHOOSE_CHANNEL, type ExportChooseRequest, parseExportChooseResult } from "../shared/databaseExport";
import { FOLDER_PICKER_CHANNEL, type FolderPickerBridge } from "../shared/folderPicker";
import { KEY_FILE_PICKER_CHANNEL, type KeyFilePickerBridge } from "../shared/keyFilePicker";
import { LOCAL_FILE_OPEN_CHANNEL, LOCAL_FILE_REVEAL_CHANNEL, type LocalFileActionResult, type LocalFilesBridge } from "../shared/localFiles";
import { MEMORY_OPEN_FILE_CHANNEL, MEMORY_SAVE_FILE_CHANNEL, type MemoryFilesBridge } from "../shared/memoryFiles";
import { MENU_COMMAND_CHANNEL, type MenuCommandsBridge, parseMenuCommand } from "../shared/menuCommands";
import { normalizeWindowPlatform, type UnsavedGateBridge, WINDOW_CONTROL_CHANNELS, type WindowControlsBridge } from "../shared/windowControls";

const APP_ORIGIN = "app://app";

ipcRenderer.on("fugue:port", (event) => {
  window.postMessage({ type: "fugue-port" }, APP_ORIGIN, [...event.ports]);
});

const windowControls: WindowControlsBridge = {
  platform: normalizeWindowPlatform(process.platform),
  minimize: () => ipcRenderer.invoke(WINDOW_CONTROL_CHANNELS.minimize) as Promise<void>,
  toggleMaximize: () => ipcRenderer.invoke(WINDOW_CONTROL_CHANNELS.toggleMaximize) as Promise<boolean>,
  close: () => ipcRenderer.invoke(WINDOW_CONTROL_CHANNELS.close) as Promise<void>,
  isMaximized: () => ipcRenderer.invoke(WINDOW_CONTROL_CHANNELS.isMaximized) as Promise<boolean>,
  onMaximizedChange: (listener: (maximized: boolean) => void) => {
    const handler = (_event: IpcRendererEvent, maximized: unknown) => {
      if (typeof maximized === "boolean") listener(maximized);
    };
    ipcRenderer.on(WINDOW_CONTROL_CHANNELS.maximizedChanged, handler);
    return () => ipcRenderer.removeListener(WINDOW_CONTROL_CHANNELS.maximizedChanged, handler);
  },
  newWindow: () => ipcRenderer.invoke(WINDOW_CONTROL_CHANNELS.newWindow) as Promise<number | null>,
};

const folderPicker: FolderPickerBridge = {
  pickFolder: async () => {
    const picked: unknown = await ipcRenderer.invoke(FOLDER_PICKER_CHANNEL);
    return typeof picked === "string" && picked !== "" ? picked : null;
  },
};

const keyFilePicker: KeyFilePickerBridge = {
  pickKeyFile: async (start) => {
    // Only a kind from the fixed set crosses; main ignores anything else.
    const picked: unknown = await ipcRenderer.invoke(KEY_FILE_PICKER_CHANNEL, start === "home" ? "home" : "ssh");
    return typeof picked === "string" && picked !== "" ? picked : null;
  },
};

const databaseExport: DatabaseExportBridge = {
  // Only the three fields of a request cross; the answer is checked on the way back, and the page never gets a path.
  chooseFile: async (request: ExportChooseRequest) =>
    parseExportChooseResult(
      await ipcRenderer.invoke(DB_EXPORT_CHOOSE_CHANNEL, { sessionId: request.sessionId, workspaceId: request.workspaceId, format: request.format }),
    ),
};

const agentUi: AgentUiBridge = {
  claim: async (requestId) => (await ipcRenderer.invoke(AGENT_UI_CLAIM_CHANNEL, requestId)) === true,
};

const memoryFiles: MemoryFilesBridge = {
  saveMemoryFile: async (content, suggestedName) => {
    const saved: unknown = await ipcRenderer.invoke(MEMORY_SAVE_FILE_CHANNEL, content, suggestedName);
    return typeof saved === "string" && saved !== "" ? saved : null;
  },
  openMemoryFile: async () => {
    const picked: unknown = await ipcRenderer.invoke(MEMORY_OPEN_FILE_CHANNEL);
    if (typeof picked !== "object" || picked === null) return null;
    const { name, content } = picked as { name?: unknown; content?: unknown };
    return typeof name === "string" && content instanceof Uint8Array ? { name, content } : null;
  },
};

const asActionResult = (value: unknown): LocalFileActionResult => (value === "opened" || value === "revealed" ? value : "refused");

const localFiles: LocalFilesBridge = {
  openLocalFile: async (path) => asActionResult(await ipcRenderer.invoke(LOCAL_FILE_OPEN_CHANNEL, path)),
  revealLocalFile: async (path) => asActionResult(await ipcRenderer.invoke(LOCAL_FILE_REVEAL_CHANNEL, path)),
};

const menuCommands: MenuCommandsBridge = {
  onCommand: (listener) => {
    const handler = (_event: IpcRendererEvent, payload: unknown) => {
      const command = parseMenuCommand(payload);
      if (command) listener(command);
    };
    ipcRenderer.on(MENU_COMMAND_CHANNEL, handler);
    return () => ipcRenderer.removeListener(MENU_COMMAND_CHANNEL, handler);
  },
};

const unsavedGate: UnsavedGateBridge = {
  setUnsavedCount: (count) => ipcRenderer.send(WINDOW_CONTROL_CHANNELS.setUnsavedCount, count),
  onCloseRequested: (listener) => {
    const handler = () => listener();
    ipcRenderer.on(WINDOW_CONTROL_CHANNELS.closeRequested, handler);
    return () => ipcRenderer.removeListener(WINDOW_CONTROL_CHANNELS.closeRequested, handler);
  },
  resolveClose: (proceed) => ipcRenderer.send(WINDOW_CONTROL_CHANNELS.resolveClose, proceed === true),
};

contextBridge.exposeInMainWorld("fugue", {
  requestPort: (): void => ipcRenderer.send("fugue:request-port"),
  windowControls,
  menuCommands,
  agentUi,
  databaseExport,
  ...unsavedGate,
  ...folderPicker,
  ...keyFilePicker,
  ...memoryFiles,
  ...localFiles,
});

contextBridge.exposeInMainWorld("windowControls", windowControls);
