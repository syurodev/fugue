// @vitest-environment happy-dom
import { afterEach, describe, expect, it } from "vitest";
import { buttonNamed, click, type MountedApi, mountApi, pageText } from "../../testing/apiHarness";
import { TEST_SEED } from "../../testing/apiTestSeed";
import { ApiSlot } from "./ApiSlot";
import { apiViewStore } from "./viewStore";

let mounted: MountedApi | undefined;
afterEach(() => {
  mounted?.unmount();
  mounted = undefined;
});

const pane = { id: "p1", kind: "api", title: "API client", workspaceId: "ws-fugue" } as const;
const slot = (seed = TEST_SEED, prepare?: Parameters<typeof mountApi>[2] extends infer O ? (O extends { prepare?: infer P } ? P : never) : never) =>
  mountApi(<ApiSlot pane={pane} />, seed, { slot: true, prepare });

describe("api slot states", () => {
  it("says there are no requests yet and offers New request and Import", async () => {
    mounted = await slot({ ...TEST_SEED, requests: [] });
    expect(pageText()).toContain("No requests yet");
    expect(buttonNamed("New request")).toBeDefined();
    expect(buttonNamed("Import")).toBeDefined();
  });

  it("says the host is unreachable and reads again on Retry", async () => {
    mounted = await slot(TEST_SEED, (fake) => fake.control.failNextList());
    expect(pageText()).toContain("The host is unreachable.");
    await click(buttonNamed("Retry"));
    expect(pageText()).not.toContain("The host is unreachable.");
    expect(mounted.fake.record.lists.collections).toBeGreaterThan(1);
  });

  it("shows the workbench of the request the sidebar selected, as the request editor", async () => {
    mounted = await slot();
    apiViewStore.getState().select({ kind: "request", path: ".fugue/api/users/get-user.request.yaml" });
    await click(document.body);
    expect(document.querySelector('[data-testid="api-workbench"]')).not.toBeNull();
    expect(document.querySelector('[data-part="api-request"]')).not.toBeNull();
    expect(buttonNamed("Send")).toBeDefined();
  });
});
