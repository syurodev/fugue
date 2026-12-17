// @vitest-environment happy-dom
// Fix round 1 of FUG-352: the folders above a request in the approval, a typed row that keeps its input, leaving with a send running,
// the approval reopened, and the environment a running exchange keeps.
import { createClient } from "@connectrpc/connect";
import { act } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { ApiClientService } from "../../../../gen/fugue/apiclient/v1/apiclient_pb";
import type { ApiFakeSeed } from "../../../preview/apiFakeHost";
import { buttonNamed, click, inputLabelled, nameOf, pageText } from "../../../testing/apiHarness";
import { type MountedEditor, mountEditor, waitFor } from "../../../testing/apiRequestHarness";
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
    const client = createClient(ApiClientService, mounted.fake.transport);
    await act(async () => {
      await client.setActiveEnvironment({ workspaceId: "ws-fugue", environmentName: "prod" });
      await mounted?.queryClient.invalidateQueries();
    });
    await act(async () => {
      await mounted?.fake.control.send.finishHeld();
    });
    await waitFor(() => pageText().includes("Sent with dev"), "the finished exchange");
    await click(sendButton());
    await waitFor(() => (mounted?.fake.record.send.sends.length ?? 0) === 2, "the second send");
    expect(mounted.fake.record.send.sends.map((s) => s.environment)).toEqual(["dev", "prod"]);
  });
});
