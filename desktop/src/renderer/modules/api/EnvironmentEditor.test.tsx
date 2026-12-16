// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FAKE_SECRET_SENTINEL } from "../../preview/apiFakeHost";
import { buttonNamed, click, inputLabelled, type MountedApi, mountApi, pageText, typeInto } from "../../testing/apiHarness";
import { TEST_SEED } from "../../testing/apiTestSeed";
import { EnvironmentEditor } from "./EnvironmentEditor";
import { useApiScope } from "./useApiScope";

function Editor() {
  const scope = useApiScope();
  return <EnvironmentEditor scope={scope} onUnsavedChange={() => undefined} />;
}

let mounted: MountedApi | undefined;
const logged: string[] = [];
const spies: Array<ReturnType<typeof vi.spyOn>> = [];

beforeEach(() => {
  for (const level of ["log", "info", "warn", "error", "debug"] as const) {
    spies.push(
      vi.spyOn(console, level).mockImplementation((...args: unknown[]) => {
        logged.push(args.map((a) => (typeof a === "string" ? a : JSON.stringify(a))).join(" "));
      }),
    );
  }
});
afterEach(() => {
  mounted?.unmount();
  mounted = undefined;
  for (const spy of spies.splice(0)) spy.mockRestore();
  logged.length = 0;
});

const prodActive = { ...TEST_SEED, active: "prod" };
const save = () => buttonNamed("Save environment");

describe("secret variables", () => {
  it("shows the lock and the secret's name, and never the value a host might send", async () => {
    mounted = await mountApi(<Editor />, prodActive);
    expect(pageText()).toContain("prod-api-token");
    expect(document.querySelector('[data-part="api-env-variable"][data-secret="true"]')).not.toBeNull();
    expect(document.querySelector('[data-part="api-env-variable"][data-secret="true"] svg.lucide-lock')).not.toBeNull();
    // The fake host answers ListEnvironments with a value in the secret variable; nothing may display or keep it.
    const cache = JSON.stringify(
      mounted.queryClient
        .getQueryCache()
        .getAll()
        .map((q) => q.state.data),
    );
    expect(cache).toContain("prod-api-token");
    expect(pageText()).not.toContain(FAKE_SECRET_SENTINEL);
    expect(document.body.innerHTML).not.toContain(FAKE_SECRET_SENTINEL);
    expect(cache).not.toContain(FAKE_SECRET_SENTINEL);
    expect(logged.join("\n")).not.toContain(FAKE_SECRET_SENTINEL);
    for (const input of document.querySelectorAll("input")) expect(input.value).not.toContain(FAKE_SECRET_SENTINEL);
  });

  it("sends a secret variable with its name and no value when the environment is saved", async () => {
    mounted = await mountApi(<Editor />, prodActive);
    await typeInto(inputLabelled("Origin 1"), "https://api2.example.internal");
    await click(save());
    const saved = mounted.fake.record.environmentSaves.at(-1);
    expect(saved?.secrets).toEqual([{ name: "api_token", secretRef: "prod-api-token", sentValue: false }]);
    expect(JSON.stringify(mounted.fake.record)).not.toContain(FAKE_SECRET_SENTINEL);
  });
});

describe("validation", () => {
  it("asks for a label, with no default, and writes nothing without one", async () => {
    mounted = await mountApi(<Editor />, TEST_SEED);
    await click(buttonNamed("New environment"));
    await typeInto(inputLabelled("Name"), "qa");
    await click(save());
    expect(pageText()).toContain("Choose an environment label.");
    expect(mounted.fake.record.environmentSaves).toEqual([]);
  });

  it("refuses an origin that is not an origin and names the problem next to it", async () => {
    mounted = await mountApi(<Editor />, TEST_SEED);
    await click(buttonNamed("Add origin"));
    await typeInto(inputLabelled("Origin 2"), "https://api.example.internal/v1");
    await click(save());
    expect(pageText()).toContain("An origin is a scheme, a host and a port, with no path.");
    expect(mounted.fake.record.environmentSaves).toEqual([]);
    await typeInto(inputLabelled("Origin 2"), "ftp://files.example.internal");
    await click(save());
    expect(pageText()).toContain("The scheme must be http or https.");
  });
});
