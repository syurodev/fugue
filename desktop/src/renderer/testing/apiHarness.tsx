// Mounts the API module's views on the in-memory API host (preview/apiFakeHost.ts) for the component tests (FUG-351): the real data
// layer, the real Connect client and the real query cache over a router transport, with the layout numbers happy-dom lacks filled in so
// the virtualized tree draws its rows.

import { act, type ReactElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { createHostData, createQueryClient, HostDataProvider } from "../data";
import { apiViewStore } from "../modules/api/viewStore";
import { type ApiFakeHost, type ApiFakeSeed, createApiFakeHost } from "../preview/apiFakeHost";
import { HostConnectionManager } from "../rpc/hostConnection";
import { SlotChromeProvider } from "../slot";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const VIEWPORT = { width: 320, height: 600 };

/** happy-dom has no layout: every element reports a fixed viewport so the virtualizer has a window to fill. */
export function stubLayout(): () => void {
  const proto = HTMLElement.prototype;
  const boxOf = (height: number) => ({ x: 0, y: 0, top: 0, left: 0, right: VIEWPORT.width, bottom: height, width: VIEWPORT.width, height, toJSON: () => ({}) });
  const saved = {
    rect: proto.getBoundingClientRect,
    height: Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight"),
    width: Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientWidth"),
  };
  // A virtual row (it has a data-index) is one row tall; everything else is the viewport.
  proto.getBoundingClientRect = function (this: HTMLElement) {
    return boxOf(this.hasAttribute("data-index") ? 28 : VIEWPORT.height) as DOMRect;
  };
  // The virtualizer sizes its window from clientHeight, and a row from its bounding box.
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => VIEWPORT.height });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => VIEWPORT.width });
  return () => {
    proto.getBoundingClientRect = saved.rect;
    if (saved.height) Object.defineProperty(HTMLElement.prototype, "clientHeight", saved.height);
    if (saved.width) Object.defineProperty(HTMLElement.prototype, "clientWidth", saved.width);
  };
}

export interface MountedApi {
  readonly fake: ApiFakeHost;
  readonly host: HTMLElement;
  readonly queryClient: ReturnType<typeof createQueryClient>;
  readonly unmount: () => void;
}

const slotChrome = {
  ariaLabel: "API client",
  testId: "api-slot",
  active: true,
  onActivate: () => undefined,
  icon: null,
  title: "API client",
  actions: null,
};

/** Mounts `ui` with a fresh host, query cache and view store. Resolves once the first reads have landed. */
export async function mountApi(
  ui: ReactElement,
  seed: ApiFakeSeed,
  options: { readonly slot?: boolean; readonly prepare?: (fake: ApiFakeHost) => void } = {},
): Promise<MountedApi> {
  const restoreLayout = stubLayout();
  const fake = createApiFakeHost(seed);
  options.prepare?.(fake);
  const manager = new HostConnectionManager({ transport: fake.transport });
  const queryClient = createQueryClient();
  const data = createHostData({ transport: fake.transport, manager, queryClient, agentUiClaim: async () => true });
  apiViewStore.setState(apiViewStore.getInitialState(), true);
  const host = document.createElement("div");
  document.body.append(host);
  const root: Root = createRoot(host);
  manager.start();
  await act(async () => {
    root.render(<HostDataProvider data={data}>{options.slot ? <SlotChromeProvider chrome={slotChrome}>{ui}</SlotChromeProvider> : ui}</HostDataProvider>);
  });
  await settle();
  return {
    fake,
    host,
    queryClient,
    unmount: () => {
      act(() => root.unmount());
      void manager.stop();
      host.remove();
      restoreLayout();
    },
  };
}

/** Lets the pending reads, their cache updates and the renders they cause finish. */
export async function settle(): Promise<void> {
  for (let i = 0; i < 6; i++) {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 5));
    });
  }
}

/** The text a screen reader gets from an element: what is not aria-hidden. */
export function nameOf(el: HTMLElement): string {
  const clone = el.cloneNode(true) as HTMLElement;
  for (const hidden of clone.querySelectorAll('[aria-hidden="true"]')) hidden.remove();
  return (clone.textContent ?? "").trim();
}

/** The tree rows now drawn, by their accessible name. */
export function rowNames(host: HTMLElement): string[] {
  return [...host.querySelectorAll<HTMLElement>('[role="treeitem"]')].map(nameOf);
}

export function row(host: HTMLElement, name: RegExp | string): HTMLElement {
  const found = [...host.querySelectorAll<HTMLElement>('[role="treeitem"]')].find((el) => {
    const text = nameOf(el);
    return typeof name === "string" ? text === name : name.test(text);
  });
  if (!found) throw new Error(`no tree row ${String(name)} in: ${rowNames(host).join(" | ")}`);
  return found;
}

export async function click(el: Element): Promise<void> {
  await act(async () => {
    (el as HTMLElement).click();
  });
  await settle();
}

export async function keydown(el: Element, key: string, init: KeyboardEventInit = {}): Promise<void> {
  await act(async () => {
    el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init }));
  });
  await settle();
}

export async function typeInto(input: HTMLInputElement, value: string): Promise<void> {
  await act(async () => {
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
    setter?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

/** A button anywhere in the document (dialogs render in a portal) by its label or text. */
export function buttonNamed(name: string): HTMLButtonElement {
  const found = [...document.body.querySelectorAll<HTMLButtonElement>("button")].find((b) => (b.getAttribute("aria-label") ?? nameOf(b)) === name);
  if (!found) throw new Error(`no button ${name}`);
  return found;
}

export function inputLabelled(label: string): HTMLInputElement {
  const found = [...document.body.querySelectorAll<HTMLInputElement>("input")].find(
    (i) => i.getAttribute("aria-label") === label || document.querySelector(`label[for="${i.id}"]`)?.textContent?.trim() === label,
  );
  if (!found) throw new Error(`no field ${label}`);
  return found;
}

export const pageText = (): string => document.body.textContent ?? "";

export function menuItem(name: string): HTMLElement {
  const found = [...document.body.querySelectorAll<HTMLElement>('[role="menuitem"]')].find((el) => nameOf(el) === name);
  if (!found) throw new Error(`no menu item ${name}`);
  return found;
}

export function optionNamed(name: string): HTMLElement {
  const found = [...document.body.querySelectorAll<HTMLElement>('[role="option"]')].find((el) => nameOf(el) === name);
  if (!found) throw new Error(`no option ${name}`);
  return found;
}
