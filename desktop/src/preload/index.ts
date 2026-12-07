// Sandboxed preload script. The renderer never sees ipcRenderer, Node, or the
// socket. The hostlink port is forwarded to the page as a window message, and
// windowControls exposes strictly allowlisted window chrome actions.
import { contextBridge, type IpcRendererEvent, ipcRenderer } from "electron";
import { FOLDER_PICKER_CHANNEL, type FolderPickerBridge } from "../shared/folderPicker";
import { MEMORY_OPEN_FILE_CHANNEL, MEMORY_SAVE_FILE_CHANNEL, type MemoryFilesBridge } from "../shared/memoryFiles";
import { MENU_COMMAND_CHANNEL, type MenuCommandsBridge, parseMenuCommand } from "../shared/menuCommands";
import { normalizeWindowPlatform, WINDOW_CONTROL_CHANNELS, type WindowControlsBridge } from "../shared/windowControls";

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

contextBridge.exposeInMainWorld("fugue", {
  requestPort: (): void => ipcRenderer.send("fugue:request-port"),
  windowControls,
  menuCommands,
  ...folderPicker,
  ...memoryFiles,
});

contextBridge.exposeInMainWorld("windowControls", windowControls);
