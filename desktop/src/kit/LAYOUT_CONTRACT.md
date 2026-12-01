# Fugue Desktop Layout & Virtualization Contract

Every screen, panel, and slot inside `desktop/src/renderer/` MUST compose from these canonical `desktop/src/kit/` layout primitives so spacing, borders, scrollbars, and high-frequency streaming stay consistent across all E1–E3 features.

## 1. Outer Shell & 4px Island Chrome (`AppShell`)

- Outer window background is `bg-app-bg` (`#e5e7eb` light, `#020202` dark).
- **4px (`gap-1 px-1 pb-1`) island gutters** separate the Left Rail, `SidebarShell`, and every `SlotContainer` inside `SlotGrid`.
- Fixed chrome dimensions:
  - Title bar height: `h-9` (`36px`)
  - Left rail width: `w-9` (`36px`, `40px` total with `4px` outer gutter)
  - Sidebar width: `w-[260px]`
  - Slot / Sidebar header height: `h-10` (`40px`)

## 2. Mandatory Layout Primitives

All screens MUST use:

- **`AppShell`**: Outer window shell (`titleBar`, `rail`, `sidebar`, `banner`, `children`).
- **`SidebarShell` + `SidebarSection` + `SidebarItem`**: Collapsible sidebar island (`rounded-xl border border-border-subtle bg-canvas-bg`, `h-10` header, `px-2 py-1 text-caption` section headers, `min-h-8 px-2.5 rounded-md gap-2` rows).
- **`SlotContainer` + `PanelCard` + `EmptyState`**:
  - `SlotContainer`: `rounded-xl border bg-canvas-bg`, `h-10 px-4` header, optional `banner` (`px-4 pt-3`), `body`, and `footer`.
  - `layout="centered"` uses `max-w-[760px] mx-auto w-full px-4 py-4` for body and `max-w-[760px] mx-auto w-full px-4 pt-2 pb-4` for footer so the composer aligns 1:1 with transcript content and `SlotHeader`'s `px-4`.
  - `layout="full"` uses `p-4` for dense panels (Workitems, Diffs, Inspector).
  - `layout="flush"` uses `p-0` for sub-split panes.
  - Use `SlotContainer`'s built-in `loading`, `error` (+ `onRetry`), and `empty` (`EmptyState`) states instead of ad-hoc placeholders.
  - Use `PanelCard` (`rounded-xl border border-border-subtle bg-surface-base p-4`) with `gap-3` between cards and `gap-5` between sections.

## 3. Virtualization & Single Scroll Container (`VirtualList`)

- **All unbounded or streaming lists** (Transcript, Workitems, Logs, Team Channel, Memory, long Sidebars) MUST use `VirtualList` (`@tanstack/react-virtual`) paired with **`SlotContainer scroll="virtual"`** (or `SidebarShell scroll="virtual"`).
- `scroll="virtual"` disables the outer `ScrollArea` so `VirtualList` owns the single scroll container — **never nest a `VirtualList` inside a `ScrollArea`**.
- Enable `followBottom` on streaming/tailing views (Transcript, Logs, Team Channel): it pins to bottom while following, disengages immediately on upward scroll, and renders a floating `Latest` jump-to-bottom button.

## 4. Streaming State Performance Rule

- Keep high-frequency streaming state (token deltas, tool output chunks, live logs) **outside the React tree** in an external store with fine-grained item selectors and `requestAnimationFrame` batching.
- Streaming updates must update only the active item/row — never re-render `AppShell`, `SidebarShell`, or sibling `SlotContainer` panes.

## 5. Strict CSP & Boundary Invariants

- Never import `@base-ui/*` outside `desktop/src/kit/`.
- Never use raw hex colors (`#...`), external URLs, or `dangerouslySetInnerHTML`.
- Under `style-src 'self'`, reserve React `style` props strictly for dynamic virtualization coordinates (`height`, `transform: translateY(...)`).
