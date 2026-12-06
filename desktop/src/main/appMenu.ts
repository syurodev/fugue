// The native application menu. Fugue commands go to the focused window's
// renderer as MenuCommand messages, so a menu item runs the same handler as the
// in-app button; the standard items use Electron roles.
import type { MenuItemConstructorOptions } from "electron";
import type { MenuCommand } from "../shared/menuCommands";

export interface AppMenuDeps {
  readonly platform: NodeJS.Platform;
  readonly appName: string;
  /** Sends a command to the focused window; a no-op when none is focused. */
  readonly dispatch: (command: MenuCommand) => void;
  readonly newWindow: () => void;
  readonly showAbout: () => void;
}

export function buildMenuTemplate(deps: AppMenuDeps): MenuItemConstructorOptions[] {
  const isMac = deps.platform === "darwin";
  const send = (command: MenuCommand) => () => deps.dispatch(command);
  const settings: MenuItemConstructorOptions = { label: "Settings…", accelerator: "CmdOrCtrl+,", click: send({ type: "open-settings" }) };
  const about: MenuItemConstructorOptions = { label: `About ${deps.appName}`, click: deps.showAbout };

  const appMenu: MenuItemConstructorOptions = {
    label: deps.appName,
    submenu: [
      about,
      { type: "separator" },
      settings,
      { type: "separator" },
      { role: "services" },
      { type: "separator" },
      { role: "hide" },
      { role: "hideOthers" },
      { role: "unhide" },
      { type: "separator" },
      { role: "quit" },
    ],
  };

  const file: MenuItemConstructorOptions = {
    label: "File",
    submenu: [
      { label: "New Session", accelerator: "CmdOrCtrl+N", click: send({ type: "new-session" }) },
      { label: "New Window", accelerator: "CmdOrCtrl+Shift+N", click: deps.newWindow },
      { label: "Close Slot", accelerator: "CmdOrCtrl+W", click: send({ type: "close-slot" }) },
      { type: "separator" },
      { label: "Close Window", accelerator: "CmdOrCtrl+Shift+W", role: "close" },
      ...(isMac ? [] : ([{ type: "separator" }, settings, { role: "quit" }] as MenuItemConstructorOptions[])),
    ],
  };

  const edit: MenuItemConstructorOptions = {
    label: "Edit",
    submenu: [{ role: "undo" }, { role: "redo" }, { type: "separator" }, { role: "cut" }, { role: "copy" }, { role: "paste" }, { role: "selectAll" }],
  };

  const view: MenuItemConstructorOptions = {
    label: "View",
    submenu: [
      { label: "Toggle Sidebar", accelerator: "CmdOrCtrl+B", click: send({ type: "toggle-sidebar" }) },
      { type: "separator" },
      { label: "1-up (Single)", click: send({ type: "layout-preset", preset: "1-up" }) },
      { label: "2-up (Split)", click: send({ type: "layout-preset", preset: "2-up" }) },
      { label: "Grid", click: send({ type: "layout-preset", preset: "2x2" }) },
      { type: "separator" },
      { role: "resetZoom", label: "Actual Size" },
      { role: "zoomIn" },
      { role: "zoomOut" },
      { type: "separator" },
      { role: "togglefullscreen", label: "Toggle Full Screen" },
    ],
  };

  const windowMenu: MenuItemConstructorOptions = {
    label: "Window",
    submenu: isMac ? [{ role: "minimize" }, { role: "zoom" }, { type: "separator" }, { role: "front" }] : [{ role: "minimize" }, { role: "zoom" }],
  };

  return [...(isMac ? [appMenu] : []), file, edit, view, windowMenu];
}
