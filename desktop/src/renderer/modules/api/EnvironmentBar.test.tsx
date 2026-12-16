// @vitest-environment happy-dom
import { afterEach, describe, expect, it } from "vitest";
import { buttonNamed, click, inputLabelled, keydown, type MountedApi, mountApi, optionNamed, pageText, row, typeInto } from "../../testing/apiHarness";
import { TEST_SEED } from "../../testing/apiTestSeed";
import { ApiSidebar } from "./ApiSidebar";

let mounted: MountedApi | undefined;
afterEach(() => {
  mounted?.unmount();
  mounted = undefined;
});

const envSelect = () => document.querySelector<HTMLElement>('[aria-label="Environment"]') as HTMLElement;

describe("environment bar", () => {
  it("calls SetActiveEnvironment when another environment is chosen and marks a prod label", async () => {
    mounted = await mountApi(<ApiSidebar />, TEST_SEED);
    expect(document.querySelector('[data-part="api-env-label-row"]')?.getAttribute("data-prod")).toBeNull();
    await click(envSelect());
    await click(optionNamed("prodprod"));
    expect(mounted.fake.record.actives).toEqual(["prod"]);
    expect(document.querySelector('[data-part="api-env-label-row"]')?.getAttribute("data-prod")).toBe("true");
  });

  it("says when the environments could not be read and reads them again on Retry", async () => {
    mounted = await mountApi(<ApiSidebar />, TEST_SEED, { prepare: (fake) => fake.control.failNextEnvironments() });
    expect(pageText()).toContain("The host is unreachable.");
    await click(document.querySelector<HTMLElement>('[data-part="api-env-error"] button') as HTMLElement);
    expect(pageText()).not.toContain("The host is unreachable.");
    expect(mounted.fake.record.lists.environments).toBeGreaterThan(1);
  });
});

describe("notice", () => {
  const rename = async (host: HTMLElement, from: RegExp, fromName: string, to: string) => {
    await keydown(row(host, from), "F2");
    const field = inputLabelled(`Rename ${fromName}`);
    await typeInto(field, to);
    await keydown(field, "Enter");
  };
  const alert = () => document.querySelector('[data-part="sidebar-toolbar"] [role="alert"]');

  it("shows a failed write, can be dismissed, and goes away on the next write that works", async () => {
    mounted = await mountApi(<ApiSidebar />, TEST_SEED);
    const { host, fake } = mounted;
    await click(row(host, "users"));
    fake.control.failNextWrite();
    await rename(host, /Get user/, "Get user", "Fetch person");
    expect(alert()?.textContent).toBe("The host is unreachable.");
    await click(buttonNamed("Dismiss"));
    expect(alert()).toBeNull();

    fake.control.failNextWrite();
    await rename(host, /Update user/, "Update user", "Patch person");
    expect(alert()).not.toBeNull();
    await rename(host, /Create user/, "Create user", "Make person");
    expect(alert()).toBeNull();
    expect(fake.paths()).toContain(".fugue/api/users/make-person.request.yaml");
  });
});

describe("files that could not be read", () => {
  it("lists the unreadable request and environment files and the request files that share an id", async () => {
    mounted = await mountApi(<ApiSidebar />, {
      ...TEST_SEED,
      brokenRequests: [".fugue/api/users/bad.request.yaml"],
      brokenEnvironments: [".fugue/api/environments/old.yaml"],
      duplicateIds: [{ id: "dup", paths: [".fugue/api/a.request.yaml", ".fugue/api/b.request.yaml"] }],
    });
    const banner = document.querySelector('[data-part="api-broken-files"]')?.textContent ?? "";
    expect(banner).toContain("2 files could not be read");
    expect(banner).toContain(".fugue/api/users/bad.request.yaml");
    expect(banner).toContain(".fugue/api/environments/old.yaml");
    expect(banner).toContain("share one id");
    expect(banner).toContain(".fugue/api/b.request.yaml");
  });

  it("shows no banner when every file was read", async () => {
    mounted = await mountApi(<ApiSidebar />, TEST_SEED);
    expect(document.querySelector('[data-part="api-broken-files"]')).toBeNull();
  });
});
