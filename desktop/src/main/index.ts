// Electron main process: windows, the app:// protocol, the host lifecycle
// (DA-07) and the hostlink utility process. It only hands out MessagePorts;
// host data never passes through it.
import { readFile } from "node:fs/promises";
import path from "node:path";
import { app, BrowserWindow, dialog, ipcMain, MessageChannelMain, protocol, session, utilityProcess } from "electron";
import { resolveDataDir } from "../hostlink/socket";
import { APP_SCHEME, CONTENT_SECURITY_POLICY, mimeOf, resolveAppFile } from "./appProtocol";
import { BackgroundController, isBackgroundEnabled, setBackgroundEnabled, tryAcquireBackgroundLock } from "./background";
import { CloseGuard } from "./closeGuard";
import { hardenContents, hardenSession } from "./hardening";
import { HostBridge } from "./hostBridge";
import { resolveHostBinaryPath } from "./hostExecutable";
import { createDefaultHostLifecycle } from "./hostLifecycle";
import { type HostlinkHandle, PortBroker } from "./portBroker";
import { createMainWindow } from "./window";

protocol.registerSchemesAsPrivileged([{ scheme: APP_SCHEME, privileges: { standard: true, secure: true, supportFetchAPI: true } }]);

// out/main/index.js, so the sibling folders are the other build outputs.
const outDir = path.join(__dirname, "..");
const rendererDir = path.join(outDir, "renderer");
const dataDir = resolveDataDir();

const lifecycle = createDefaultHostLifecycle({
  dataDir,
  isPackaged: app.isPackaged,
  resourcesPath: process.resourcesPath,
  appPath: app.getAppPath(),
  resolveBinaryPath: resolveHostBinaryPath,
});

let hostlink: Electron.UtilityProcess | null = null;
let backgroundEnabledPending = false;

const hostBridge = new HostBridge(lifecycle, () => hostlink);
const closeGuard = new CloseGuard();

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
}

function openWindow(): void {
  const win = createMainWindow(outDir);
  const id = win.id;
  win.on("close", (event) => {
    void closeGuard.handleWindowClose({
      windowId: id,
      windowCount: BrowserWindow.getAllWindows().length,
      preventDefault: () => event.preventDefault(),
      closeWindow: () => {
        if (!win.isDestroyed()) win.close();
      },
      queryActiveWork: () => hostBridge.queryActiveWork(),
      confirmDialog: async (prompt) => {
        if (win.isDestroyed()) return true;
        const res = await dialog.showMessageBox(win, {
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
    });
  });
  win.on("closed", () => {
    closeGuard.clearWindow(id);
    broker.release(id);
    if (BrowserWindow.getAllWindows().length === 0) {
      hostBridge.dropAppLease();
    }
  });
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
app.on("web-contents-created", (_event, contents) => hardenContents(contents));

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
  void lifecycle.ensureHost().catch(() => undefined);
  void backgroundController.start();
  openWindow();
  app.on("activate", () => {
    if (BrowserWindow.getAllWindows().length === 0) openWindow();
  });
});

app.on("window-all-closed", () => {
  if (backgroundController.isActive()) return;
  if (process.platform !== "darwin") app.quit();
});

app.on("before-quit", () => {
  void backgroundController.stop();
  hostBridge.clearPending();
});
