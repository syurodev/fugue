# Desktop renderer layout contract (summary)

The source of truth is the base-doc page `content/projects/dev-kit/core-harness/desktop-renderer.mdx` (H-60). This file is a short reminder for people writing code; where it differs from that page, the page wins.

## Folders and imports (H-60 §3, §4)

- `kit/` shared components; knows nothing about `renderer/` or `gen/`. Base UI is imported only here.
- `renderer/frame/` the app frame: title bar, rail, sidebar, slot grid, slot chrome, global keymap.
- `renderer/slot/` the contract between frame and modules: `SlotModule`, `SlotProps`, `useSlotChrome()`, `useSlotActions()`, `useSlotShortcut()`.
- `renderer/modules/<kind>/` one folder per slot kind, `index.ts` exports its `SlotModule`; `modules/registry.ts` is the only place the frame sees modules.
- `renderer/data/` the host data layer: hooks, live store, view models. `renderer/rpc/` transport.
- A module imports only `kit/`, `slot/`, `data/` (through its index) and its own files. No other module, no `frame/`, `rpc/`, `gen/`, `shared/`.
- Locked by `renderer/structure.test.ts` and Biome `noRestrictedImports`.

## Slot contract (H-60 §6)

- Each module's root is exactly one `SlotContainer` with `chrome={useSlotChrome()}`. The frame owns the header (icon, `h2` title, subtitle, split, maximize, arrange menu, close; no kind badge: the icon carries the kind name as its accessible name and tooltip, and the subtitle shows when the slot itself is at least about 400 px wide (`@md`, a container query on the header)) and the active state; a module adds header buttons through `headerExtras`.
- `SlotContainer` layout: `layout` (`centered`, `full`, `flush`), `scroll` (`auto`, `virtual`), `banner`, `footer`. Loading, error (`onRetry`) and empty (`emptyProps`) states go through its props, not custom placeholders.
- Unbounded or streaming lists use `VirtualList` with `scroll="virtual"`; a slot has one scroll area. Never nest `VirtualList` in `ScrollArea`.
- Host data comes only from the hooks exported by `data/`. View state lives in the component or in the module's own `viewStore.ts`; it is never written to the live store.
- Streaming (token deltas, tool output, logs) lives in the `data/` live store with per-item selectors, so only the streaming row re-renders.
- Maximizing a slot keeps the others mounted with `hidden` and `inert`; closing a slot unmounts it.
- Slot title is `h2`; headings inside a module start at `h3`. One `main`, one `nav`, one `aside` per window.

## Overlays, focus and keys (H-60 §7, §8)

- Menu, popover, select, tooltip, dialog and toast come from `kit/` only; the renderer never calls `createPortal`.
- Layer tokens in `kit/tokens.css`: `z-sticky` 10, `z-backdrop` 40, `z-popup` 50, `z-toast` 60, `z-tooltip` 70. The renderer may use only `z-sticky`.
- A slot becomes active on pointer down and on `focusin`.
- The frame is the only place that listens to `keydown` on `window`. Module keys use `useSlotShortcut(keys, handler, options)`: they run only in the active slot, with no overlay open, outside text inputs unless `options.inTextInput`, and never while `event.isComposing`.

## Style and CSP (H-60 §10)

- Tailwind classes on kit tokens, joined with `cn`. No raw colours (`#…`, `rgb(…)`, `hsl(…)`), no external URLs, no `dangerouslySetInnerHTML` or `innerHTML`.
- Under `style-src 'self'`, the `style` prop is only for virtualization coordinates (`height`, `transform`) and measured CSS variables.
- No new `.css` files beyond `kit/tokens.css` and `frame/frame.css`.

## Chrome dimensions

- 4px (`gap-1 px-1 pb-1`) gutters between the rail, sidebar and every slot. Title bar `h-9`, rail `w-9`, sidebar 200 to 480 wide (260 by default; the `ResizeHandle` on its edge sets it, and the shell keeps it in `--sidebar-w`), slot and sidebar headers `h-10`.
- `PanelCard` between cards uses `gap-3`; between sections `gap-5`.

## Resizing (FUG-320)

- The sidebar edge, the gutter between two columns and the one between two rows each hold a `ResizeHandle` (`role="separator"`, pointer capture, arrow keys 16px, Shift 64px, Home/End, Escape cancels a drag, double-click resets). Sidebar 200 to 480; a column keeps 280px, a row 160px.
- A slot column's size is its `widthWeight` and a row's is its column's `heightWeights[row]`, rendered as `flex: <weight> 1 0%` through the `--col-weight` and `--row-weight` variables. The saved layout holds `sidebar_width` and a per-slot `height_weight`; both are optional on read.
- A drag writes the variables straight to the DOM and dispatches once at the end; resize actions never run through `slotMotion` (no view transition), and `.kit-sidebar-panel[data-resizing]` turns the width transition off. Modules never read these sizes: they refit through their own size observers.
