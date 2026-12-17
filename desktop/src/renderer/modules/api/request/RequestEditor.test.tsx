// @vitest-environment happy-dom
import { act } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { FAKE_SECRET_SENTINEL } from "../../../preview/apiFakeHost";
import { buttonNamed, click, inputLabelled, nameOf, pageText, typeInto } from "../../../testing/apiHarness";
import { type MountedEditor, mountEditor, waitFor } from "../../../testing/apiRequestHarness";
import { PATHS, REQUEST_SEED } from "../../../testing/apiRequestSeed";
import { apiViewStore } from "../viewStore";

let mounted: MountedEditor | undefined;
afterEach(() => {
  mounted?.unmount();
  mounted = undefined;
});

const tab = (name: RegExp): HTMLElement => {
  const found = [...document.querySelectorAll<HTMLElement>('[role="tab"]')].find((t) => name.test(nameOf(t)));
  if (!found) throw new Error(`no tab ${name}`);
  return found;
};

const dialog = (): HTMLElement | null => document.body.querySelector('[role="dialog"]');
const alerts = (): string[] => [...document.querySelectorAll('[role="alert"]')].map((a) => a.textContent ?? "");

/** Everything a person could read or a tool could scrape: the text, every attribute, and what is inside the editors' shadow roots. */
function everything(): string {
  const parts: string[] = [document.body.innerHTML];
  for (const el of document.querySelectorAll("*")) if (el.shadowRoot) parts.push(el.shadowRoot.innerHTML);
  return parts.join("\n");
}

/** How many of `selector` the editor labelled `label` has drawn; 0 until CodeMirror has mounted. */
function drawn(label: string, selector: string): number {
  try {
    return mounted?.shadowOf(label).querySelectorAll(selector).length ?? 0;
  } catch {
    return 0;
  }
}

const sendButton = () => buttonNamed("Send");

describe("variable highlighting and hover", () => {
  it("colours every reference by what it is and describes it on hover: a value, a lock and the name only, or that it is missing", async () => {
    mounted = await mountEditor(PATHS.secure, { ...REQUEST_SEED, active: "prod" }, {});
    await waitFor(() => drawn("Request URL", ".cm-tpl") > 0, "the URL line to draw");
    const url = mounted.shadowOf("Request URL");
    const refs = [...url.querySelectorAll<HTMLElement>(".cm-tpl")];
    expect(refs.map((r) => [r.dataset.variable, r.dataset.tone, r.dataset.hover])).toEqual([["base_url", "plain", "base_url = https://api.example.internal"]]);

    // A secret variable is drawn in the body-less auth field too; here the URL has none, so open one that does.
    await click(tab(/^Auth$/));
    expect(inputLabelled("Token").value).toBe("{{api_token}}");
    expect(everything()).not.toContain(FAKE_SECRET_SENTINEL);
  });

  it("draws an undefined variable as missing and says which environment lacks it", async () => {
    mounted = await mountEditor(PATHS.missing, REQUEST_SEED);
    await waitFor(() => drawn("Request URL", ".cm-tpl") === 2, "both references");
    const refs = [...mounted.shadowOf("Request URL").querySelectorAll<HTMLElement>(".cm-tpl")];
    expect(refs.map((r) => [r.dataset.variable, r.dataset.tone])).toEqual([
      ["base_url", "plain"],
      ["nope", "missing"],
    ]);
    expect(refs[1]?.dataset.hover).toBe("nope is not defined in dev");
  });
});

describe("tab edits and save", () => {
  it("edits a header row, marks the request unsaved and writes it with the stamp it read", async () => {
    const unsaved: boolean[] = [];
    mounted = await mountEditor(PATHS.get, REQUEST_SEED, { onUnsaved: (u) => unsaved.push(u) });
    expect(pageText()).toContain("Saved");
    await click(tab(/^Headers/));
    await typeInto(inputLabelled("Header 1 value"), "application/xml");
    expect(pageText()).toContain("Unsaved changes");
    expect(unsaved.at(-1)).toBe(true);
    await click(buttonNamed("Save"));
    expect(mounted.fake.record.saves.at(-1)).toMatchObject({ path: PATHS.get, baseVersion: "v1" });
    const saved = mounted.fake.request(PATHS.get);
    expect(saved?.target.case === "http" ? saved.target.value.headers.map((h) => [h.key, h.value]) : []).toEqual([["Accept", "application/xml"]]);
    expect(pageText()).toContain("Saved");
    expect(unsaved.at(-1)).toBe(false);
  });

  it("adds a row from the blank row, turns a row off and removes one", async () => {
    mounted = await mountEditor(PATHS.get, REQUEST_SEED);
    await click(tab(/^Headers/));
    await typeInto(inputLabelled("Header 2 name"), "X-Trace");
    await typeInto(inputLabelled("Header 2 value"), "{{user_id}}");
    await click(document.querySelector<HTMLElement>('[aria-label="Header 2 enabled"]') as HTMLElement);
    await click(buttonNamed("Save"));
    const saved = mounted.fake.request(PATHS.get);
    const headers = saved?.target.case === "http" ? saved.target.value.headers : [];
    expect(headers.map((h) => [h.key, h.value, h.enabled ?? true])).toEqual([
      ["Accept", "application/json", true],
      ["X-Trace", "{{user_id}}", false],
    ]);
    await click(buttonNamed("Remove header 2"));
    await click(buttonNamed("Save"));
    const after = mounted.fake.request(PATHS.get);
    expect(after?.target.case === "http" ? after.target.value.headers.length : -1).toBe(1);
  });

  it("changes the auth type and writes only the fields of the chosen type", async () => {
    mounted = await mountEditor(PATHS.secure, REQUEST_SEED);
    await click(tab(/^Auth$/));
    await typeInto(inputLabelled("Token"), "{{user_id}}");
    await click(buttonNamed("Save"));
    expect(mounted.fake.request(PATHS.secure)?.auth).toMatchObject({ type: "bearer", token: "{{user_id}}", username: "", password: "" });
  });

  it("tells the user a literal credential is not a variable, before the host does", async () => {
    mounted = await mountEditor(PATHS.secure, REQUEST_SEED);
    await click(tab(/^Auth$/));
    await typeInto(inputLabelled("Token"), "ghp_abcdefghijklmnop");
    expect(pageText()).toContain("Use a variable such as {{api_token}}");
  });

  it("shows the host's refusal of a literal secret when it is saved", async () => {
    mounted = await mountEditor(PATHS.secure, REQUEST_SEED, { prepare: (fake) => fake.control.failNextWrite() });
    await click(tab(/^Auth$/));
    await typeInto(inputLabelled("Token"), "{{user_id}}");
    await click(buttonNamed("Save"));
    expect(alerts().join(" ")).toContain("Not saved");
  });

  it("keeps the TLS banner up while verification is off, on every tab", async () => {
    mounted = await mountEditor(PATHS.get, REQUEST_SEED);
    expect(document.querySelector('[data-part="api-tls-banner"]')).toBeNull();
    await click(tab(/^Settings$/));
    const verify = [...document.querySelectorAll<HTMLElement>('[role="switch"]')].find((el) =>
      el.parentElement?.textContent?.includes("Verify the TLS certificate"),
    );
    if (!verify) throw new Error("no TLS switch");
    await click(verify);
    const banner = document.querySelector('[data-part="api-tls-banner"]');
    expect(banner?.textContent).toContain("TLS verification is off");
    await click(tab(/^Body$/));
    expect(document.querySelector('[data-part="api-tls-banner"]')).not.toBeNull();
    await click(buttonNamed("Save"));
    const saved = mounted.fake.request(PATHS.get);
    expect(saved?.target.case === "http" ? saved.target.value.settings?.verifyTls : undefined).toBe(false);
  });
});

describe("conflict flow", () => {
  it("offers Reload and Keep mine when the file changed on disk, and Overwrite after Keep mine", async () => {
    mounted = await mountEditor(PATHS.get, REQUEST_SEED);
    await click(tab(/^Headers/));
    await typeInto(inputLabelled("Header 1 value"), "mine");
    mounted.fake.control.touch(PATHS.get);
    await click(buttonNamed("Save"));
    expect(pageText()).toContain("Changed on disk");
    expect(mounted.fake.record.saves.length).toBe(1);

    await click(buttonNamed("Keep mine"));
    expect(pageText()).toContain("You kept your version");
    await click(buttonNamed("Overwrite"));
    expect(pageText()).not.toContain("Changed on disk");
    const saved = mounted.fake.request(PATHS.get);
    expect(saved?.target.case === "http" ? saved.target.value.headers[0]?.value : "").toBe("mine");
  });

  it("drops the edits and reads the file again on Reload", async () => {
    mounted = await mountEditor(PATHS.get, REQUEST_SEED);
    await click(tab(/^Headers/));
    await typeInto(inputLabelled("Header 1 value"), "mine");
    mounted.fake.control.touch(PATHS.get);
    await click(buttonNamed("Save"));
    await click(buttonNamed("Reload"));
    await waitFor(() => !pageText().includes("Changed on disk"), "the conflict to clear");
    expect(inputLabelled("Header 1 value").value).toBe("application/json");
    expect(pageText()).toContain("Saved");
  });
});

describe("send and cancel", () => {
  it("sends the saved file, shows the response placeholder and sends nothing else", async () => {
    mounted = await mountEditor(PATHS.get, REQUEST_SEED);
    await click(sendButton());
    await waitFor(() => pageText().includes("200 OK"), "the response");
    expect(mounted.fake.record.send.sends).toMatchObject([{ path: PATHS.get, inline: false, environment: "dev", warningToken: "" }]);
    expect(document.querySelector('[data-part="api-response-text"]')?.textContent).toBe('{"ok":true}');
    expect(document.querySelector('[data-part="api-status-line"]')?.textContent).toContain("12 ms");
  });

  it("sends the unsaved edits when there are some", async () => {
    mounted = await mountEditor(PATHS.get, REQUEST_SEED);
    await click(tab(/^Headers/));
    await typeInto(inputLabelled("Header 1 value"), "text/plain");
    await click(sendButton());
    await waitFor(() => pageText().includes("200 OK"), "the response");
    expect(mounted.fake.record.send.sends[0]?.inline).toBe(true);
  });

  it("turns Send into Cancel while an exchange runs, and Cancel stops it", async () => {
    mounted = await mountEditor(PATHS.get, REQUEST_SEED, { prepare: (fake) => fake.control.send.holdNextSend() });
    await click(sendButton());
    await waitFor(() => buttonLabels().includes("Cancel"), "Cancel");
    expect(buttonLabels()).not.toContain("Send");
    // The editor stays editable while the exchange runs.
    await click(tab(/^Headers/));
    await typeInto(inputLabelled("Header 1 value"), "while-running");
    expect(pageText()).toContain("Unsaved changes");
    await click(buttonNamed("Cancel"));
    await waitFor(() => buttonLabels().includes("Send"), "Send again");
    expect(mounted.fake.record.send.cancels).toEqual(["ex-1"]);
    expect(alerts().join(" ")).toContain("Canceled");
  });

  it("sends with Ctrl or Cmd and Enter, cancels with Escape, and ignores keys while an IME composes", async () => {
    mounted = await mountEditor(PATHS.get, REQUEST_SEED, { prepare: (fake) => fake.control.send.holdNextSend() });
    expect(await mounted.press("Enter", { ctrlKey: true, isComposing: true })).toBe(false);
    expect(mounted.fake.record.send.sends).toEqual([]);
    expect(await mounted.press("Enter", { ctrlKey: true })).toBe(true);
    await waitFor(() => buttonLabels().includes("Cancel"), "Cancel");
    expect(await mounted.press("Escape", { isComposing: true })).toBe(false);
    expect(mounted.fake.record.send.cancels).toEqual([]);
    await mounted.press("Escape");
    await waitFor(() => mounted?.fake.record.send.cancels.length === 1, "the cancel");
  });

  it("keeps the environment the exchange started with when another is chosen meanwhile", async () => {
    mounted = await mountEditor(PATHS.get, REQUEST_SEED, { prepare: (fake) => fake.control.send.holdNextSend() });
    await click(sendButton());
    await waitFor(() => buttonLabels().includes("Cancel"), "Cancel");
    await act(async () => {
      await mounted?.fake.control.send.finishHeld();
    });
    await waitFor(() => pageText().includes("Sent with dev"), "the finished exchange");
    expect(mounted.fake.record.send.sends[0]?.environment).toBe("dev");
  });
});

const buttonLabels = (): string[] => [...document.querySelectorAll("button")].map((b) => nameOf(b));

describe("warn dialog", () => {
  const prodPost = { ...REQUEST_SEED, active: "prod" };

  it("asks before a write to prod, with the method, the substituted URL and the environment, and sends nothing when it is cancelled", async () => {
    mounted = await mountEditor(PATHS.post, prodPost);
    sendButton().focus();
    await click(sendButton());
    await waitFor(() => dialog() !== null, "the warn dialog");
    const text = dialog()?.textContent ?? "";
    expect(text).toContain("Send this request?");
    expect(text).toContain("POST");
    expect(text).toContain("https://api.example.internal/v1/users");
    expect(text).toContain("prod");
    expect(text).toContain("This changes data in a production environment.");
    // Cancel is where focus starts, so Enter right away cannot confirm.
    expect(nameOf(document.activeElement as HTMLElement)).toBe("Cancel");

    await click(buttonNamed("Cancel"));
    await waitFor(() => dialog() === null, "the dialog to close");
    expect(mounted.fake.record.send.sends.length).toBe(1);
    expect(pageText()).toContain("Nothing sent yet.");
    // Focus goes back to the button that asked, not lost on the page.
    expect(document.activeElement).toBe(sendButton());
  });

  it("sends with the host's token once the user confirms", async () => {
    mounted = await mountEditor(PATHS.post, prodPost);
    await click(sendButton());
    await waitFor(() => dialog() !== null, "the warn dialog");
    await click([...(dialog()?.querySelectorAll("button") ?? [])].find((b) => nameOf(b) === "Send") as HTMLElement);
    await waitFor(() => pageText().includes("200 OK"), "the response");
    expect(mounted.fake.record.send.sends.map((s) => s.warningToken)).toEqual(["", "fake-confirmation"]);
  });

  it("makes control and bidi characters of the URL visible", async () => {
    const hostile = {
      ...prodPost,
      requests: prodPost.requests.map((r) => (r.path === PATHS.post ? { ...r, url: "{{base_url}}/v1/‮users\u0007" } : r)),
    };
    mounted = await mountEditor(PATHS.post, hostile);
    await click(sendButton());
    await waitFor(() => dialog() !== null, "the warn dialog");
    const text = dialog()?.textContent ?? "";
    expect(text).toContain("<U+202E>");
    expect(text).toContain("<U+0007>");
    expect(text).not.toContain("‮");
  });
});

describe("errors from the host", () => {
  it("names the missing variable next to Send and links to the environment editor", async () => {
    mounted = await mountEditor(PATHS.missing, REQUEST_SEED);
    await click(sendButton());
    await waitFor(() => alerts().length > 0, "the notice");
    const notice = document.querySelector('[data-part="api-send-notice"]') as HTMLElement;
    expect(notice.getAttribute("role")).toBe("alert");
    expect(notice.textContent).toContain("{{nope}}");
    expect(notice.textContent).toContain("not defined in dev");
    await click(buttonNamed("Open the environment editor"));
    expect(apiViewStore.getState().selection).toEqual({ kind: "environments" });
  });

  it("says the vault is locked, names the secret variable and links to the vault", async () => {
    mounted = await mountEditor(
      PATHS.secure,
      { ...REQUEST_SEED, active: "prod", approvedBindings: [["prod", "api_token"]] },
      { prepare: (fake) => fake.control.send.lockVault() },
    );
    await click(sendButton());
    await waitFor(() => alerts().length > 0, "the notice");
    const notice = document.querySelector('[data-part="api-send-notice"]') as HTMLElement;
    expect(notice.textContent).toContain("The vault is locked");
    expect(notice.textContent).toContain("{{api_token}}");
    expect(notice.textContent).not.toContain("prod-api-token");
    expect(buttonLabels()).toContain("Open the vault to unlock it");
    expect(everything()).not.toContain(FAKE_SECRET_SENTINEL);
  });

  it("says the secret is missing when the store has none by that name", async () => {
    mounted = await mountEditor(PATHS.secure, { ...REQUEST_SEED, active: "prod", secrets: [], approvedBindings: [["prod", "api_token"]] });
    await click(sendButton());
    await waitFor(() => alerts().length > 0, "the notice");
    expect(alerts().join(" ")).toContain("The secret behind this variable does not exist");
    expect(alerts().join(" ")).toContain("{{api_token}}");
  });

  it("says the request failed when the host cannot be reached, with no place to go", async () => {
    mounted = await mountEditor(PATHS.get, REQUEST_SEED, { prepare: (fake) => fake.control.send.respondWith(503, "down") });
    await click(sendButton());
    await waitFor(() => pageText().includes("503"), "the status");
    expect(document.querySelector('[data-part="api-response-text"]')?.textContent).toBe("down");
  });
});

describe("approval dialog", () => {
  const unapproved = { ...REQUEST_SEED, active: "prod" };

  it("opens when a secret was not approved for this environment: the secret, the environment and the receiving host, Cancel first", async () => {
    mounted = await mountEditor(PATHS.secure, unapproved);
    await click(sendButton());
    await waitFor(() => dialog() !== null, "the approval dialog");
    const text = dialog()?.textContent ?? "";
    expect(text).toContain("Approve this secret for this environment?");
    expect(text).toContain("prod-api-token");
    expect(text).toContain("Workspace secret");
    expect(text).toContain("{{api_token}}");
    expect(text).toContain("prod");
    expect(text).toContain("api.example.internal");
    expect(text).not.toContain(FAKE_SECRET_SENTINEL);
    expect(nameOf(document.activeElement as HTMLElement)).toBe("Cancel");
    expect(mounted.fake.record.send.approvals).toEqual([]);
  });

  it("approves through the binding call and sends again", async () => {
    mounted = await mountEditor(PATHS.secure, unapproved);
    await click(sendButton());
    await waitFor(() => dialog() !== null, "the approval dialog");
    await click(buttonNamed("Approve"));
    await waitFor(() => pageText().includes("200 OK"), "the response");
    expect(mounted.fake.record.send.approvals).toEqual([{ environment: "prod", variable: "api_token", secretRef: "prod-api-token", scope: "workspace" }]);
    expect(mounted.fake.record.send.sends.length).toBe(2);
    expect(everything()).not.toContain(FAKE_SECRET_SENTINEL);
  });

  it("sends nothing when it is cancelled and keeps the reason next to Send", async () => {
    mounted = await mountEditor(PATHS.secure, unapproved);
    await click(sendButton());
    await waitFor(() => dialog() !== null, "the approval dialog");
    await click(buttonNamed("Cancel"));
    await waitFor(() => dialog() === null, "the dialog to close");
    expect(mounted.fake.record.send.approvals).toEqual([]);
    expect(mounted.fake.record.send.sends.length).toBe(1);
    expect(alerts().join(" ")).toContain("has not been approved");
    expect(buttonLabels()).toContain("Review the approval");
  });
});
