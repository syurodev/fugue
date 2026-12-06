import type { MenuItemConstructorOptions } from "electron";
import { describe, expect, it, vi } from "vitest";
import type { MenuCommand } from "../shared/menuCommands";
import { buildMenuTemplate } from "./appMenu";

function setup(platform: NodeJS.Platform) {
  const dispatch = vi.fn<(command: MenuCommand) => void>();
  const newWindow = vi.fn();
  const showAbout = vi.fn();
  const template = buildMenuTemplate({ platform, appName: "Fugue", dispatch, newWindow, showAbout });
  return { template, dispatch, newWindow, showAbout };
}

function submenu(template: MenuItemConstructorOptions[], label: string): MenuItemConstructorOptions[] {
  const menu = template.find((item) => item.label === label);
  return (menu?.submenu ?? []) as MenuItemConstructorOptions[];
}

function item(template: MenuItemConstructorOptions[], menu: string, label: string): MenuItemConstructorOptions {
  const found = submenu(template, menu).find((entry) => entry.label === label);
  if (!found) throw new Error(`no menu item ${menu} > ${label}`);
  return found;
}

const click = (entry: MenuItemConstructorOptions) => (entry.click as () => void)();

describe("buildMenuTemplate on macOS", () => {
  it("has the app menu first, then File, Edit, View and Window", () => {
    expect(setup("darwin").template.map((m) => m.label)).toEqual(["Fugue", "File", "Edit", "View", "Window"]);
  });

  it("lays out the app menu with Settings, services, hide and quit", () => {
    const { template } = setup("darwin");
    const entries = submenu(template, "Fugue");
    expect(entries.map((e) => e.label ?? e.role ?? e.type)).toEqual([
      "About Fugue",
      "separator",
      "Settings…",
      "separator",
      "services",
      "separator",
      "hide",
      "hideOthers",
      "unhide",
      "separator",
      "quit",
    ]);
    expect(item(template, "Fugue", "Settings…").accelerator).toBe("CmdOrCtrl+,");
  });

  it("gives File its accelerators without clashing Close Slot and Close Window", () => {
    const { template } = setup("darwin");
    expect(item(template, "File", "New Session").accelerator).toBe("CmdOrCtrl+N");
    expect(item(template, "File", "New Window").accelerator).toBe("CmdOrCtrl+Shift+N");
    expect(item(template, "File", "Close Slot").accelerator).toBe("CmdOrCtrl+W");
    expect(item(template, "File", "Close Window")).toMatchObject({ accelerator: "CmdOrCtrl+Shift+W", role: "close" });
  });

  it("uses the standard roles for Edit and Window", () => {
    const { template } = setup("darwin");
    expect(submenu(template, "Edit").flatMap((e) => (e.role ? [e.role] : []))).toEqual(["undo", "redo", "cut", "copy", "paste", "selectAll"]);
    expect(submenu(template, "Window").flatMap((e) => (e.role ? [e.role] : []))).toEqual(["minimize", "zoom", "front"]);
  });

  it("offers sidebar, layout presets, zoom and full screen in View", () => {
    const { template } = setup("darwin");
    expect(item(template, "View", "Toggle Sidebar").accelerator).toBe("CmdOrCtrl+B");
    expect(submenu(template, "View").flatMap((e) => (e.role ? [e.role] : []))).toEqual(["resetZoom", "zoomIn", "zoomOut", "togglefullscreen"]);
  });

  it("sends each Fugue command to the focused window", () => {
    const { template, dispatch, newWindow, showAbout } = setup("darwin");
    click(item(template, "Fugue", "Settings…"));
    click(item(template, "File", "New Session"));
    click(item(template, "File", "Close Slot"));
    click(item(template, "View", "Toggle Sidebar"));
    click(item(template, "View", "1-up (Single)"));
    click(item(template, "View", "2-up (Split)"));
    click(item(template, "View", "Grid"));
    expect(dispatch.mock.calls.map(([c]) => c)).toEqual([
      { type: "open-settings" },
      { type: "new-session" },
      { type: "close-slot" },
      { type: "toggle-sidebar" },
      { type: "layout-preset", preset: "1-up" },
      { type: "layout-preset", preset: "2-up" },
      { type: "layout-preset", preset: "2x2" },
    ]);
    click(item(template, "File", "New Window"));
    click(item(template, "Fugue", "About Fugue"));
    expect(newWindow).toHaveBeenCalledTimes(1);
    expect(showAbout).toHaveBeenCalledTimes(1);
  });
});

describe("buildMenuTemplate off macOS", () => {
  it("has no app menu and moves Settings and Quit into File", () => {
    const { template } = setup("linux");
    expect(template.map((m) => m.label)).toEqual(["File", "Edit", "View", "Window"]);
    expect(item(template, "File", "Settings…").accelerator).toBe("CmdOrCtrl+,");
    expect(submenu(template, "File").some((e) => e.role === "quit")).toBe(true);
    expect(submenu(template, "Window").flatMap((e) => (e.role ? [e.role] : []))).toEqual(["minimize", "zoom"]);
  });
});
