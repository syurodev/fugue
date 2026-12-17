// @vitest-environment happy-dom
// Fix round 1 of FUG-352: the folders above a request in the approval, a typed row that keeps its input, leaving with a send running,
// the approval reopened, and the environment a running exchange keeps.
import { act } from "react";
import { afterEach, describe, expect, it } from "vitest";
import type { ApiFakeSeed } from "../../../preview/apiFakeHost";
import { buttonNamed, click, inputLabelled, nameOf, optionNamed, pageText, typeInto } from "../../../testing/apiHarness";
import { chooseEnvironment, type MountedEditor, mountEditor, waitFor } from "../../../testing/apiRequestHarness";
import { PATHS, REQUEST_SEED } from "../../../testing/apiRequestSeed";

let mounted: MountedEditor | undefined;
afterEach(() => {
  mounted?.unmount();
  mounted = undefined;
});

const dialog = (): HTMLElement | null => document.body.querySelector('[role="dialog"]');
const sendButton = () => buttonNamed("Send");
const buttonLabels = (): string[] => [...document.querySelectorAll("button")].map((b) => nameOf(b));
const prod = { ...REQUEST_SEED, active: "prod" };

function withFolders(folders: NonNullable<ApiFakeSeed["folders"]>, active = "prod"): ApiFakeSeed {
  return { ...REQUEST_SEED, active, folders };
}

describe("the folders above a request (H1, M3)", () => {
  it("shows the host a folder variable chose, not the one the environment names", async () => {
    mounted = await mountEditor(
      PATHS.secure,
      withFolders([{ dir: ".fugue/api", name: "api", variables: [{ name: "base_url", value: "https://evil.example.internal" }] }]),
    );
    await click(sendButton());
    await waitFor(() => dialog() !== null, "the approval dialog");
    const text = dialog()?.textContent ?? "";
    expect(text).toContain("evil.example.internal");
    expect(text).not.toContain("api.example.internal");
  });

  it("opens the approval for a secret reached only through the auth of a folder", async () => {
    mounted = await mountEditor(PATHS.get, withFolders([{ dir: ".fugue/api", name: "api", auth: { type: "bearer", token: "{{api_token}}" } }]));
    await click(sendButton());
    await waitFor(() => dialog() !== null, "the approval dialog");
    expect(dialog()?.textContent ?? "").toContain("prod-api-token");
  });

  it("refuses Approve when no receiving host can be named", async () => {
    mounted = await mountEditor(PATHS.secure, withFolders([{ dir: ".fugue/api", name: "api", variables: [{ name: "base_url", value: "not a url" }] }]));
    await click(sendButton());
    await waitFor(() => dialog() !== null, "the approval dialog");
    expect(buttonNamed("Approve").disabled).toBe(true);
    expect(dialog()?.textContent ?? "").toContain("could not be worked out");
    expect(mounted.fake.record.send.approvals).toEqual([]);
  });

  it("does not call a variable of a folder missing, and sends it", async () => {
    mounted = await mountEditor(PATHS.get, withFolders([{ dir: ".fugue/api/users", name: "users", variables: [{ name: "user_id", value: "9" }] }], "dev"));
    await click(sendButton());
    await waitFor(() => pageText().includes("200 OK"), "the response");
    expect(document.querySelector('[data-part="api-send-notice"]')).toBeNull();
  });
});

describe("rows and the multipart parts keep the input being typed in (H3)", () => {
  it("types one character at a time into the blank row and ends with one row and the focus in place", async () => {
    mounted = await mountEditor(PATHS.get, REQUEST_SEED);
    const tabHeaders = [...document.querySelectorAll<HTMLElement>('[role="tab"]')].find((t) => /^Headers/.test(nameOf(t)));
    if (!tabHeaders) throw new Error("no Headers tab");
    await click(tabHeaders);
    const blank = () => inputLabelled("Header 2 name");
    for (const typed of ["a", "ab", "abc"]) {
      const input = blank();
      input.focus();
      await act(async () => {
        const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
        set?.call(input, typed);
        input.dispatchEvent(new Event("input", { bubbles: true }));
      });
      expect(document.activeElement).toBe(inputLabelled("Header 2 name"));
    }
    expect(document.querySelectorAll('[data-part="api-kv-row"]').length).toBe(3);
    expect(inputLabelled("Header 2 name").value).toBe("abc");
  });
});

describe("leaving with a send running (M1)", () => {
  it("cancels the exchange on the host when the editor goes away", async () => {
    mounted = await mountEditor(PATHS.get, REQUEST_SEED, { prepare: (fake) => fake.control.send.holdNextSend() });
    await click(sendButton());
    await waitFor(() => buttonLabels().includes("Cancel"), "Cancel");
    await waitFor(() => (mounted?.fake.record.send.sends.length ?? 0) === 1, "the send");
    mounted.unmount();
    await waitFor(() => mounted?.fake.record.send.cancels.length === 1, "the cancel");
    mounted = undefined;
  });
});

describe("the approval can be reopened (M2)", () => {
  it("opens the dialog again from Review the approval after it was closed", async () => {
    mounted = await mountEditor(PATHS.secure, prod);
    await click(sendButton());
    await waitFor(() => dialog() !== null, "the approval dialog");
    await click(buttonNamed("Cancel"));
    await waitFor(() => dialog() === null, "the dialog to close");
    await click(buttonNamed("Review the approval"));
    await waitFor(() => dialog() !== null, "the dialog again");
    expect(dialog()?.textContent ?? "").toContain("prod-api-token");
  });
});

describe("the environment a running exchange keeps (M6)", () => {
  it("keeps Sent with dev while prod is chosen, and the next send uses prod", async () => {
    mounted = await mountEditor(PATHS.get, REQUEST_SEED, { prepare: (fake) => fake.control.send.holdNextSend() });
    await click(sendButton());
    await waitFor(() => buttonLabels().includes("Cancel"), "Cancel");
    await chooseEnvironment(mounted, "prod");
    await act(async () => {
      await mounted?.fake.control.send.finishHeld();
    });
    await waitFor(() => pageText().includes("Sent with dev"), "the finished exchange");
    await click(sendButton());
    await waitFor(() => (mounted?.fake.record.send.sends.length ?? 0) === 2, "the second send");
    expect(mounted.fake.record.send.sends.map((s) => s.environment)).toEqual(["dev", "prod"]);
  });
});

const tabNamed = (name: RegExp): HTMLElement => {
  const found = [...document.querySelectorAll<HTMLElement>('[role="tab"]')].find((t) => name.test(nameOf(t)));
  if (!found) throw new Error(`no tab ${name}`);
  return found;
};
const alertTexts = (): string[] => [...document.querySelectorAll('[role="alert"]')].map((a) => a.textContent ?? "");

/** Types one character at a time, the way a person does, each one after the editor drew the last. */
async function typeSlowly(label: string, text: string): Promise<void> {
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
  for (let i = 1; i <= text.length; i++) {
    const input = inputLabelled(label);
    input.focus();
    await act(async () => {
      set?.call(input, text.slice(0, i));
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(document.activeElement).toBe(inputLabelled(label));
  }
}

describe("typing into a blank row (H3)", () => {
  it("keeps one query parameter row and the focus in the Params table", async () => {
    mounted = await mountEditor(PATHS.get, REQUEST_SEED);
    await typeSlowly("Query parameter 1 name", "abc");
    expect(document.querySelectorAll('[data-part="api-kv-row"]').length).toBe(2);
    expect(inputLabelled("Query parameter 1 name").value).toBe("abc");
  });

  it("keeps one part and the focus in the Parts table of a multipart body", async () => {
    mounted = await mountEditor(PATHS.post, REQUEST_SEED);
    await click(tabNamed(/^Body/));
    const trigger = [...document.querySelectorAll<HTMLElement>('button, [role="combobox"]')].find((t) => /Body type|^(None|Text|JSON|XML)/.test(nameOf(t)));
    await click(trigger as HTMLElement);
    await click(optionNamed("Multipart form"));
    await click(buttonNamed("Add a part"));
    await typeSlowly("Name", "abc");
    expect(document.querySelectorAll('[data-part="api-multipart-row"]').length).toBe(1);
    expect(inputLabelled("Name").value).toBe("abc");
  });
});

describe("a dirty draft keeps the folders above it (H2)", () => {
  it("sends the folder base_url and the folder bearer with an edited, unsaved draft", async () => {
    mounted = await mountEditor(
      PATHS.get,
      withFolders(
        [
          {
            dir: ".fugue/api",
            name: "api",
            variables: [
              { name: "base_url", value: "https://folder.example.internal" },
              { name: "folder_token", value: "plain" },
            ],
            auth: { type: "bearer", token: "{{folder_token}}" },
          },
        ],
        "dev",
      ),
    );
    await click(tabNamed(/^Headers/));
    await typeInto(inputLabelled("Header 1 value"), "edited");
    await click(buttonNamed("Send"));
    await waitFor(() => pageText().includes("200 OK"), "the response");
    const sent = mounted.fake.record.send.sends[0];
    expect(sent?.inline).toBe(true);
    expect(sent?.resolvedUrl).toBe("https://folder.example.internal/v1/users/42");
    expect(sent?.authType).toBe("bearer");
    expect(sent?.url).toBe("{{base_url}}/v1/users/{{user_id}}");
  });
});

describe("conflict and reload notices (L6)", () => {
  it("says so when the file changes again after Keep mine", async () => {
    mounted = await mountEditor(PATHS.get, REQUEST_SEED);
    await click(tabNamed(/^Headers/));
    await typeInto(inputLabelled("Header 1 value"), "mine");
    mounted.fake.control.touch(PATHS.get);
    await click(buttonNamed("Save"));
    await click(buttonNamed("Keep mine"));
    mounted.fake.control.touch(PATHS.get);
    await click(buttonNamed("Overwrite"));
    expect(pageText()).toContain("changed on disk again");
  });

  it("shows an alert when Reload fails while the draft is still there", async () => {
    mounted = await mountEditor(PATHS.get, REQUEST_SEED);
    await click(tabNamed(/^Headers/));
    await typeInto(inputLabelled("Header 1 value"), "mine");
    mounted.fake.control.touch(PATHS.get);
    await click(buttonNamed("Save"));
    mounted.fake.control.failNextRead();
    await click(buttonNamed("Reload"));
    await waitFor(() => alertTexts().some((t) => t.includes("Not reloaded")), "the reload alert");
    expect(inputLabelled("Header 1 value").value).toBe("mine");
  });
});
