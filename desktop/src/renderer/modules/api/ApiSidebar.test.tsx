// @vitest-environment happy-dom
import { act } from "react";
import { afterEach, describe, expect, it } from "vitest";
import {
  buttonNamed,
  click,
  inputLabelled,
  keydown,
  type MountedApi,
  menuItem,
  mountApi,
  nameOf,
  optionNamed,
  pageText,
  row,
  rowNames,
  settle,
  typeInto,
} from "../../testing/apiHarness";
import { TEST_SEED } from "../../testing/apiTestSeed";
import { ApiSidebar } from "./ApiSidebar";
import { apiViewStore } from "./viewStore";

let mounted: MountedApi | undefined;
afterEach(() => {
  mounted?.unmount();
  mounted = undefined;
});

const active = () => (document.activeElement instanceof HTMLElement ? nameOf(document.activeElement) : "");
const search = () => inputLabelled("Search requests");
const COMPOSING = { isComposing: true, keyCode: 229 } as const;

async function mount(seed = TEST_SEED, options?: Parameters<typeof mountApi>[2]): Promise<MountedApi> {
  mounted = await mountApi(<ApiSidebar />, seed, options);
  return mounted;
}

describe("tree", () => {
  it("draws the folders and the top-level requests, expands a folder and names the full method for a screen reader", async () => {
    const { host } = await mount();
    expect(rowNames(host)).toEqual(["orders", "users", "GET Health check"]);
    await click(row(host, "users"));
    expect(rowNames(host)).toEqual(["orders", "users", "admin", "POST Create user", "GET Get user", "PATCH Update user", "GET Health check"]);
    expect(row(host, /Update user/).textContent).toContain("PTCH");
    expect(nameOf(row(host, /Update user/))).toContain("PATCH");
  });
});

describe("search", () => {
  it("matches names at once and the stored URL once it is read, as written and without resolving a variable", async () => {
    const { host, fake } = await mount();
    await typeInto(search(), "/v1/users/{{user_id}}");
    // Nothing is read before the user searches, and the first answer is not waiting on the reads.
    expect(fake.record.reads.length).toBeGreaterThan(0);
    await settle();
    expect(rowNames(host)).toEqual(["users", "admin", "DELETE Delete user", "GET Get user", "PATCH Update user"]);
    await typeInto(search(), "billing.example");
    await settle();
    expect(rowNames(host)).toEqual(["users", "POST Create user"]);
  });

  it("reads nothing until a search is typed, shows a request when its URL arrives and reads each file once", async () => {
    const { host, fake } = await mount();
    expect(fake.record.reads).toEqual([]);
    await typeInto(search(), "billing.example");
    expect(rowNames(host)).toEqual([]);
    await settle();
    expect(rowNames(host)).toEqual(["users", "POST Create user"]);
    const reads = fake.record.reads.length;
    expect(reads).toBe(6);
    await typeInto(search(), "orders/health");
    await settle();
    expect(rowNames(host)).toEqual(["orders", "GET Health check"]);
    expect(fake.record.reads.length).toBe(reads);
  });

  it("matches a name without waiting for the URL reads", async () => {
    const { host } = await mount();
    await typeInto(search(), "create user");
    expect(rowNames(host)).toEqual(["users", "POST Create user"]);
  });

  it("reads at most six files at once", async () => {
    const many = {
      ...TEST_SEED,
      requests: Array.from({ length: 20 }, (_, i) => ({
        path: `.fugue/api/r${i}.request.yaml`,
        name: `Request ${i}`,
        method: "GET",
        url: `{{base_url}}/item/${i}`,
      })),
    };
    const { fake } = await mount(many);
    await typeInto(search(), "item/19");
    await settle();
    await settle();
    expect(fake.record.reads.length).toBe(20);
    expect(fake.record.maxParallelReads).toBeLessThanOrEqual(6);
    expect(fake.record.maxParallelReads).toBeGreaterThan(1);
  });
});

describe("rename", () => {
  it("renames on Enter, moves the file after the name and puts the focus on the renamed row", async () => {
    const { host, fake } = await mount();
    await click(row(host, "users"));
    const target = row(host, /Get user/);
    target.focus();
    await keydown(target, "F2");
    const field = inputLabelled("Rename Get user");
    await typeInto(field, "Fetch person");
    await keydown(field, "Enter");
    expect(fake.record.moves).toEqual([{ from: ".fugue/api/users/get-user.request.yaml", to: ".fugue/api/users/fetch-person.request.yaml" }]);
    expect(rowNames(host)).toContain("GET Fetch person");
    expect(active()).toBe("GET Fetch person");
  });

  it("gives a name whose file name is taken a numbered one and leaves the other request alone", async () => {
    const { host, fake } = await mount();
    await click(row(host, "users"));
    const target = row(host, /Get user/);
    await keydown(target, "F2");
    const field = inputLabelled("Rename Get user");
    await typeInto(field, "Create user");
    await keydown(field, "Enter");
    expect(fake.record.moves).toEqual([{ from: ".fugue/api/users/get-user.request.yaml", to: ".fugue/api/users/create-user-2.request.yaml" }]);
    expect(fake.paths()).toContain(".fugue/api/users/create-user.request.yaml");
    expect(rowNames(host).filter((n) => n.endsWith("Create user"))).toHaveLength(2);
  });

  it("puts the focus back on the row when the rename is cancelled with Escape", async () => {
    const { host, fake } = await mount();
    await click(row(host, "users"));
    await keydown(row(host, /Get user/), "F2");
    const field = inputLabelled("Rename Get user");
    await typeInto(field, "Something else");
    await keydown(field, "Escape");
    expect(fake.record.saves).toEqual([]);
    expect(active()).toBe("GET Get user");
  });
});

async function openMenu(el: HTMLElement): Promise<void> {
  await act(async () => {
    el.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 10, clientY: 10, button: 2 }));
  });
  await settle();
}

/** After "orders" is open the first "Health check" row is the one inside it (folders list before the top-level requests). */
const healthInOrders = (host: HTMLElement): HTMLElement => {
  const rows = [...host.querySelectorAll<HTMLElement>('[role="treeitem"]')].filter((el) => nameOf(el) === "GET Health check");
  return rows[0] as HTMLElement;
};

describe("move", () => {
  it("moves a request into a folder that already has a file of that name under a free name, and focuses it there", async () => {
    const { host, fake } = await mount();
    await click(row(host, "orders"));
    await openMenu(healthInOrders(host));
    await click(menuItem("Move to…"));
    await click(document.querySelector<HTMLElement>('[role="dialog"] [role="combobox"]') as HTMLElement);
    await click(optionNamed("/"));
    await click(buttonNamed("Move"));
    expect(fake.record.moves).toEqual([{ from: ".fugue/api/orders/health.request.yaml", to: ".fugue/api/health-check.request.yaml" }]);
    expect(rowNames(host)).toContain("GET Health check");
    expect(active()).toBe("GET Health check");
  });
});

describe("delete", () => {
  const openDelete = async (host: HTMLElement, name: RegExp) => {
    const target = row(host, name);
    target.focus();
    await keydown(target, "Delete");
  };

  it("keeps the request and the focus when Cancel is pressed", async () => {
    const { host, fake } = await mount();
    await click(row(host, "users"));
    await openDelete(host, /Get user/);
    expect(pageText()).toContain("Delete this request?");
    await click(buttonNamed("Cancel"));
    expect(fake.record.deletes).toEqual([]);
    expect(rowNames(host)).toContain("GET Get user");
    expect(active()).toBe("GET Get user");
  });

  it("deletes on Confirm and focuses the next row", async () => {
    const { host, fake } = await mount();
    await click(row(host, "users"));
    await openDelete(host, /Get user/);
    await click(buttonNamed("Delete request"));
    expect(fake.record.deletes).toEqual([".fugue/api/users/get-user.request.yaml"]);
    expect(rowNames(host)).not.toContain("GET Get user");
    expect(active()).toBe("PATCH Update user");
    expect(pageText()).not.toContain("Delete this request?");
  });

  it("keeps the dialog and says what went wrong when the file changed under it", async () => {
    const { host, fake } = await mount();
    await click(row(host, "users"));
    await openDelete(host, /Get user/);
    fake.control.touch(".fugue/api/users/get-user.request.yaml");
    await click(buttonNamed("Delete request"));
    expect(pageText()).toContain("Delete this request?");
    expect(pageText()).toMatch(/changed|conflict|newer/i);
    expect(fake.paths()).toContain(".fugue/api/users/get-user.request.yaml");
  });
});

describe("while an input method is composing", () => {
  it("ignores F2, Enter and the arrows on a row", async () => {
    const { host } = await mount();
    await click(row(host, "users"));
    apiViewStore.getState().select(null);
    const target = row(host, "orders");
    target.focus();
    await keydown(target, "ArrowDown", COMPOSING);
    expect(active()).toBe("orders");
    await keydown(target, "Enter", COMPOSING);
    expect(rowNames(host)).toContain("orders");
    const request = row(host, /Get user/);
    await keydown(request, "F2", COMPOSING);
    await keydown(request, "Enter", COMPOSING);
    expect(apiViewStore.getState().renaming).toBeNull();
    expect(apiViewStore.getState().selection).toBeNull();
  });

  it("does not save the rename field on the Enter that ends a composition", async () => {
    const { host, fake } = await mount();
    await click(row(host, "users"));
    await keydown(row(host, /Get user/), "F2");
    const field = inputLabelled("Rename Get user");
    await typeInto(field, "Fetch");
    await keydown(field, "Enter", COMPOSING);
    expect(fake.record.saves).toEqual([]);
    expect(apiViewStore.getState().renaming).not.toBeNull();
  });

  it("does not create the folder on the Enter that ends a composition", async () => {
    await mount();
    await click(buttonNamed("New folder"));
    const field = inputLabelled("Folder name");
    await typeInto(field, "Báo");
    await keydown(field, "Enter", COMPOSING);
    expect(pageText()).toContain("New folder");
    expect(apiViewStore.getState().draftFolders.size).toBe(0);
    await keydown(field, "Enter");
    expect(apiViewStore.getState().draftFolders.has(".fugue/api/Báo")).toBe(true);
  });
});
