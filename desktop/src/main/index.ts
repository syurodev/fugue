// Electron main process: windows, the app:// protocol, the host lifecycle
// (DA-07) and the hostlink utility process. It only hands out MessagePorts;
// host data never passes through it.

import { constants as fsConstants } from "node:fs";
import { access, readFile, realpath, stat, writeFile } from "node:fs/promises";
import { homedir } from "node:os";
import path from "node:path";
import { app, BrowserWindow, dialog, ipcMain, Menu, MessageChannelMain, protocol, session, shell, utilityProcess } from "electron";
import { resolveDataDir } from "../hostlink/socket";
import { DB_EXPORT_CHOOSE_CHANNEL } from "../shared/databaseExport";
import { FOLDER_PICKER_CHANNEL } from "../shared/folderPicker";
import { KEY_FILE_PICKER_CHANNEL } from "../shared/keyFilePicker";
import { LOCAL_FILE_OPEN_CHANNEL, LOCAL_FILE_REVEAL_CHANNEL } from "../shared/localFiles";
import { MEMORY_OPEN_FILE_CHANNEL, MEMORY_SAVE_FILE_CHANNEL } from "../shared/memoryFiles";
import { MENU_COMMAND_CHANNEL } from "../shared/menuCommands";
import { buildMenuTemplate } from "./appMenu";
import { APP_SCHEME, CONTENT_SECURITY_POLICY, mimeOf, resolveAppFile } from "./appProtocol";
import { BackgroundController, isBackgroundEnabled, setBackgroundEnabled, tryAcquireBackgroundLock } from "./background";
import { CloseGuard } from "./closeGuard";
import { createDatabaseExportHandler } from "./databaseExport";
import { createFolderPickerHandler } from "./folderPicker";
import { hardenContents, hardenSession } from "./hardening";
import { HostBridge } from "./hostBridge";
import { resolveHostBinaryPath } from "./hostExecutable";
import { createDefaultHostLifecycle } from "./hostLifecycle";
import { createKeyFilePickerHandler } from "./keyFilePicker";
import { createLocalFileActionHandlers } from "./localFileActions";
import { createHostPathResolver } from "./loginShellPath";
import { createMemoryFilesHandlers } from "./memoryFiles";
import { type HostlinkHandle, PortBroker } from "./portBroker";
import { QuitSequence } from "./quitSequence";
import { createMainWindow } from "./window";
import { WindowManager } from "./windowManager";

protocol.registerSchemesAsPrivileged([{ scheme: APP_SCHEME, privileges: { standard: true, secure: true, supportFetchAPI: true } }]);

// out/main/index.js, so the sibling folders are the other build outputs.
const outDir = path.join(__dirname, "..");
const rendererDir = path.join(outDir, "renderer");
const dataDir = resolveDataDir();

// macOS and Linux: the login-shell PATH, resolved once. Started now so it runs while
// the app boots; the host spawn awaits it (at most 3 s), window creation does not.
const resolveHostPath = createHostPathResolver();
void resolveHostPath();

const lifecycle = createDefaultHostLifecycle({
  dataDir,
  isPackaged: app.isPackaged,
  resourcesPath: process.resourcesPath,
  appPath: app.getAppPath(),
  resolveBinaryPath: resolveHostBinaryPath,
  resolvePath: resolveHostPath,
});

let hostlink: Electron.UtilityProcess | null = null;
let backgroundEnabledPending = false;

const hostBridge = new HostBridge(lifecycle, () => hostlink);
const closeGuard = new CloseGuard();
const quitSequence = new QuitSequence();

function ensureHostlink(): HostlinkHandle {
  if (hostlink) return hostlink;
  const child = utilityProcess.fork(path.join(__dirname, "hostlink.js"), [], {
    serviceName: "fugue-hostlink",
    env: { ...process.env, FUGUE_DESKTOP_VERSION: app.getVersion() },
  });
  hostBridge.attach(child);
  child.on("exit", () => {
    // Open windows see their port close and ask for a new one; the next
    // request starts a fresh hostlink.
    if (hostlink === child) {
      hostlink = null;
      hostBridge.clearPending();
    }
  });
  hostlink = child;
  if (backgroundEnabledPending) {
    hostBridge.setBackground(true);
  }
  return child;
}

const broker = new PortBroker({ hostlink: ensureHostlink, runningHostlink: () => hostlink, newChannel: () => new MessageChannelMain() });

const windowManager = new WindowManager({
  createWindow: (options) => createMainWindow(outDir, options),
  fromWebContents: (contents) => BrowserWindow.fromWebContents(contents as Electron.WebContents),
  closeGuard,
  quit: quitSequence,
  broker,
  queryActiveWork: () => hostBridge.queryActiveWork(),
  confirmClose: async (win, prompt) => {
    if (win.isDestroyed()) return true;
    const browserWin = BrowserWindow.fromId(win.id);
    if (!browserWin || browserWin.isDestroyed()) return true;
    const res = await dialog.showMessageBox(browserWin, {
      type: "warning",
      buttons: ["Cancel", "Close anyway"],
      defaultId: 0,
      cancelId: 0,
      title: prompt.title,
      message: prompt.title,
      detail: prompt.detail,
    });
    return res.response === 1;
  },
  onAllWindowsClosed: () => hostBridge.dropAppLease(),
});

const backgroundController = new BackgroundController({
  dataDir,
  isBackgroundEnabled,
  acquireLock: (dir) => tryAcquireBackgroundLock(dir),
  setBackgroundLease: (enabled) => {
    backgroundEnabledPending = enabled;
    if (enabled) ensureHostlink();
    hostBridge.setBackground(enabled);
  },
  onDisabledWithNoWindows: () => {
    if (BrowserWindow.getAllWindows().length === 0 && process.platform !== "darwin") {
      app.quit();
    }
  },
});

function serveApp(): void {
  protocol.handle(APP_SCHEME, async (request) => {
    const file = resolveAppFile(rendererDir, request.url);
    if (!file) return new Response("not found", { status: 404 });
    try {
      const body = await readFile(file);
      return new Response(body, { headers: { "content-type": mimeOf(file), "content-security-policy": CONTENT_SECURITY_POLICY } });
    } catch {
      return new Response("not found", { status: 404 });
    }
  });
}

function wireIpc(): void {
  ipcMain.on("fugue:request-port", (event) => {
    const contents = event.sender;
    const win = BrowserWindow.fromWebContents(contents);
    if (!win) return;
    broker.grant(win.id, event.senderFrame, contents.mainFrame, (port) => contents.postMessage("fugue:port", null, [port]));
  });
  windowManager.wireIpc(ipcMain);
  ipcMain.handle(
    FOLDER_PICKER_CHANNEL,
    createFolderPickerHandler({
      trustedWindow: (event) => windowManager.resolveTrustedWindow(event),
      // Only openDirectory: the renderer cannot ask for files, multiple picks or a title.
      chooseDirectory: async (windowId) => {
        const win = BrowserWindow.fromId(windowId);
        if (!win || win.isDestroyed()) return [];
        const result = await dialog.showOpenDialog(win, { properties: ["openDirectory"] });
        return result.canceled ? [] : result.filePaths;
      },
    }),
  );
  ipcMain.handle(
    KEY_FILE_PICKER_CHANNEL,
    createKeyFilePickerHandler({
      trustedWindow: (event) => windowManager.resolveTrustedWindow(event),
      // One file with hidden files shown, starting in ~/.ssh or in the home directory by a fixed kind; the renderer names no path and gets the path only.
      chooseFile: async (windowId, start) => {
        const win = BrowserWindow.fromId(windowId);
        if (!win || win.isDestroyed()) return [];
        const result = await dialog.showOpenDialog(win, {
          defaultPath: start === "home" ? homedir() : path.join(homedir(), ".ssh"),
          properties: ["openFile", "showHiddenFiles"],
        });
        return result.canceled ? [] : result.filePaths;
      },
    }),
  );
  const memoryFiles = createMemoryFilesHandlers({
    trustedWindow: (event) => windowManager.resolveTrustedWindow(event),
    // Fixed dialogs: a Markdown filter and nothing the renderer can widen.
    chooseSavePath: async (windowId, defaultName) => {
      const win = BrowserWindow.fromId(windowId);
      if (!win || win.isDestroyed()) return null;
      const result = await dialog.showSaveDialog(win, { defaultPath: defaultName, filters: [{ name: "Markdown", extensions: ["md"] }] });
      return result.canceled || !result.filePath ? null : result.filePath;
    },
    chooseOpenPath: async (windowId) => {
      const win = BrowserWindow.fromId(windowId);
      if (!win || win.isDestroyed()) return null;
      const result = await dialog.showOpenDialog(win, { properties: ["openFile"], filters: [{ name: "Markdown", extensions: ["md"] }] });
      return result.canceled ? null : (result.filePaths[0] ?? null);
    },
    writeFile: (filePath, content) => writeFile(filePath, content),
    fileSize: async (filePath) => (await stat(filePath)).size,
    readFile: async (filePath) => new Uint8Array(await readFile(filePath)),
  });
  // The save dialog of the database export (FUG-306): the dialog's path goes to the host's grant through the hostlink, never to the page.
  ipcMain.handle(
    DB_EXPORT_CHOOSE_CHANNEL,
    createDatabaseExportHandler({
      trustedWindow: (event) => windowManager.resolveTrustedWindow(event),
      chooseSavePath: async (windowId, defaultName, filter) => {
        const win = BrowserWindow.fromId(windowId);
        if (!win || win.isDestroyed()) return null;
        // showOverwriteConfirmation makes the dialog itself ask before it returns an existing file, on Linux too.
        const result = await dialog.showSaveDialog(win, {
          defaultPath: defaultName,
          filters: [{ name: filter.name, extensions: [filter.extension] }],
          properties: ["showOverwriteConfirmation"],
        });
        return result.canceled || !result.filePath ? null : result.filePath;
      },
      fileExists: (target) =>
        stat(target).then(
          () => true,
          () => false,
        ),
      registerGrant: (request) => hostBridge.registerExportGrant(request),
    }),
  );
  const localFiles = createLocalFileActionHandlers({
    trustedWindow: (event) => windowManager.resolveTrustedWindow(event),
    realpath: (target) => realpath(target),
    stat: (target) => stat(target),
    canRead: (target) => access(target, fsConstants.R_OK),
    openPath: (target) => shell.openPath(target),
    showItemInFolder: (target) => shell.showItemInFolder(target),
    platform: process.platform,
  });
  ipcMain.handle(LOCAL_FILE_OPEN_CHANNEL, (event, target: unknown) => localFiles.open(event, target));
  ipcMain.handle(LOCAL_FILE_REVEAL_CHANNEL, (event, target: unknown) => localFiles.reveal(event, target));
  ipcMain.handle(MEMORY_SAVE_FILE_CHANNEL, (event, content: unknown, suggestedName: unknown) => memoryFiles.save(event, content, suggestedName));
  ipcMain.handle(MEMORY_OPEN_FILE_CHANNEL, (event) => memoryFiles.open(event));
}

function openWindow(): void {
  windowManager.openWindow(BrowserWindow.getFocusedWindow() ?? undefined);
}

function installAppMenu(): void {
  const template = buildMenuTemplate({
    platform: process.platform,
    appName: "Fugue",
    // Only a managed window with a live renderer receives commands.
    dispatch: (command) => {
      const win = BrowserWindow.getFocusedWindow();
      if (!win || win.isDestroyed() || !windowManager.getWindow(win.id)) return;
      win.webContents.send(MENU_COMMAND_CHANNEL, command);
    },
    newWindow: openWindow,
    showAbout: () => app.showAboutPanel(),
  });
  Menu.setApplicationMenu(Menu.buildFromTemplate(template));
}

async function handleCliArgs(): Promise<"exit" | "continue"> {
  const args = process.argv.slice(1);
  if (args.includes("--background-off")) {
    await setBackgroundEnabled(dataDir, false);
    return "exit";
  }
  if (args.includes("--background-on")) {
    await setBackgroundEnabled(dataDir, true);
  }
  return "continue";
}

// Before any window exists, so no web contents is ever created unguarded.
app.on("web-contents-created", (_event, contents) => hardenContents(contents, (url) => void shell.openExternal(url)));

void app.whenReady().then(async () => {
  try {
    if ((await handleCliArgs()) === "exit") {
      app.quit();
      return;
    }
  } catch (err) {
    process.stderr.write(`fugue: ${err instanceof Error ? err.message : String(err)}\n`);
    app.exit(1);
    return;
  }

  serveApp();
  hardenSession(session.defaultSession);
  wireIpc();
  installAppMenu();
  void lifecycle.ensureHost().catch(() => undefined);
  void backgroundController.start();
  openWindow();
  app.on("activate", () => {
    if (BrowserWindow.getAllWindows().length === 0) openWindow();
  });
});

app.on("window-all-closed", () => {
  if (quitSequence.onAllWindowsClosed(process.platform, backgroundController.isActive()) === "quit") app.quit();
});

// A quit that a window guard (unsaved buffers, running work) prevented is cancelled by Electron even when the guard then closes the window
// itself, and on macOS closing the last window does not quit. `quitSequence` remembers that a quit was asked for, so the closure of the
// last window above finishes it. A second Cmd+Q while a dialog is open only repeats this call.
app.on("before-quit", () => quitSequence.begin());

// Cleanup waits for `will-quit`, which only fires once every window has closed: `before-quit` also fires for a quit that a guard then
// cancels, and stopping the background controller there would end background mode although the app keeps running.
let cleanedUp = false;
app.on("will-quit", (event) => {
  if (cleanedUp) return;
  cleanedUp = true;
  hostBridge.clearPending();
  // Give the lease release a moment, then quit again for real; the second pass skips this block.
  event.preventDefault();
  void Promise.race([backgroundController.stop().catch(() => undefined), new Promise((resolve) => setTimeout(resolve, 2_000))]).finally(() => app.quit());
});
