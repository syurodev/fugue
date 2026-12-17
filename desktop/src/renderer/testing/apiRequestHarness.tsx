// Mounts the request editor on the in-memory API host (FUG-352): the real editor, data layer and Connect client, with the slot's shortcut
// scope so Ctrl+Enter and Escape reach it the way the frame delivers them. The shared helpers of apiHarness.tsx do the rest.

import { createClient } from "@connectrpc/connect";
import { act } from "react";
import { ApiClientService } from "../../gen/fugue/apiclient/v1/apiclient_pb";
import { RequestEditor } from "../modules/api/request/RequestEditor";
import type { ApiScope } from "../modules/api/useApiScope";
import type { ApiFakeSeed } from "../preview/apiFakeHost";
import { createSlotShortcutRegistry, SlotShortcutScope } from "../slot/shortcuts";
import { type MountedApi, mountApi, settle } from "./apiHarness";

export const SCOPE: ApiScope = { workspaceId: "ws-fugue", workspaceName: "fugue-harness", rootName: "main", noRoot: false, isLoading: false };
export const SLOT_ID = "api-test-slot";

export interface MountedEditor extends MountedApi {
  /** Delivers a key the way the frame's single listener does: to the slot's shortcuts, unless a composition is running or an overlay is open. */
  press(key: string, init?: KeyboardEventInit): Promise<boolean>;
  /** The open shadow root of the URL line or the body editor, where CodeMirror draws. */
  shadowOf(label: string): ShadowRoot;
}

export async function waitFor(condition: () => boolean, what: string, timeoutMs = 3000): Promise<void> {
  const start = Date.now();
  while (!condition()) {
    if (Date.now() - start > timeoutMs) throw new Error(`timed out waiting for ${what}`);
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 10));
    });
  }
  await settle();
}

export async function mountEditor(
  path: string,
  seed: ApiFakeSeed,
  options: { readonly prepare?: (fake: MountedApi["fake"]) => void; readonly onUnsaved?: (unsaved: boolean) => void } = {},
): Promise<MountedEditor> {
  const registry = createSlotShortcutRegistry();
  const mounted = await mountApi(
    <SlotShortcutScope value={{ registry, slotId: SLOT_ID }}>
      <RequestEditor scope={SCOPE} path={path} paneId={SLOT_ID} onUnsavedChange={options.onUnsaved ?? (() => undefined)} />
    </SlotShortcutScope>,
    seed,
    { slot: true, ...(options.prepare ? { prepare: options.prepare } : {}) },
  );
  await waitFor(() => document.querySelector('[data-part="api-request"]') !== null, "the editor");
  const shadowOf = (label: string): ShadowRoot => {
    const content = document.body.querySelectorAll('[data-part="code-line"], [data-part="code-editor"] > div');
    for (const host of content) {
      const root = (host as HTMLElement).shadowRoot;
      if (root?.querySelector(`[aria-label="${label}"]`)) return root;
    }
    throw new Error(`no editor labelled ${label}`);
  };
  return {
    ...mounted,
    shadowOf,
    press: async (key, init = {}) => {
      let handled = false;
      await act(async () => {
        const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init });
        handled = registry.dispatch(event, { activeSlotId: SLOT_ID, overlayOpen: document.querySelector('[role="dialog"]') !== null });
      });
      await settle();
      return handled;
    },
  };
}

/** Chooses another environment on the host while the editor is open, the way the environment picker does, and lets the queries read it. */
export async function chooseEnvironment(mounted: MountedApi, name: string): Promise<void> {
  const client = createClient(ApiClientService, mounted.fake.transport);
  await act(async () => {
    await client.setActiveEnvironment({ workspaceId: SCOPE.workspaceId, environmentName: name });
    await mounted.queryClient.invalidateQueries();
  });
}
