import { useVirtualizer } from "@tanstack/react-virtual";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { createRoot } from "react-dom/client";
import { afterPaint, type Collector } from "./metrics";
import type { RowStore } from "./store";

const ROW = 64;

export interface PaneSpec {
  store: RowStore;
  onFirstPaint?: (perfNow: number) => void;
}

function Pane({ store, onFirstPaint, collector }: PaneSpec & { collector: Collector }) {
  useSyncExternalStore(store.subscribe, store.version);
  const ref = useRef<HTMLDivElement>(null);
  const count = store.count();
  const v = useVirtualizer({ count, getScrollElement: () => ref.current, estimateSize: () => ROW, overscan: 4, initialOffset: Math.max(0, count * ROW - 480) });
  const items = v.getVirtualItems();
  const first = items[0]?.index ?? 0;
  const last = (items.at(-1)?.index ?? -1) + 1;
  const nearEnd = useRef(true);
  useEffect(() => store.setWindow(first, last), [first, last, store]);
  useEffect(() => {
    if (nearEnd.current && count > 0) v.scrollToIndex(count - 1, { align: "end" });
  }, [count, v]);
  const fired = useRef(false);
  useEffect(() => {
    const stamps = store.takeStamps();
    const rendered = items.some((i) => store.row(i.index));
    if (!stamps.length && (fired.current || !rendered)) return;
    afterPaint((t) => {
      if (stamps.length) collector.recordPaint(stamps, t);
      if (!fired.current && rendered) {
        fired.current = true;
        onFirstPaint?.(t);
      }
    });
  });
  return (
    <div ref={ref} onScroll={(e) => (nearEnd.current = e.currentTarget.scrollTop + 480 >= e.currentTarget.scrollHeight - 80)} style={{ height: 480, overflow: "auto", border: "1px solid #888", position: "relative" }}>
      <div style={{ height: v.getTotalSize(), position: "relative" }}>
        {items.map((vi) => {
          const row = store.row(vi.index);
          return (
            <div key={vi.key} style={{ position: "absolute", top: 0, left: 0, right: 0, height: ROW, transform: `translateY(${vi.start}px)`, overflow: "hidden", font: "12px monospace" }}>
              <b>{row ? `#${row.seq} k${row.kind}` : "..."}</b> {row?.text}
            </div>
          );
        })}
      </div>
    </div>
  );
}

export interface AppHandle {
  setPanes(p: PaneSpec[]): void;
  input(): HTMLInputElement | null;
}

export function mountApp(el: HTMLElement, collector: Collector, title: string): AppHandle {
  let set: (p: PaneSpec[]) => void = () => {};
  function App() {
    const [panes, setPanes] = useState<PaneSpec[]>([]);
    const [text, setText] = useState("");
    useEffect(() => {
      set = setPanes;
    }, []);
    return (
      <div style={{ font: "13px sans-serif", padding: 8 }}>
        <div>{title}</div>
        <input id="probe" value={text} onChange={(e) => setText(e.target.value)} style={{ width: 300 }} />
        <div style={{ display: "grid", gridTemplateColumns: panes.length > 1 ? "repeat(3, 1fr)" : "1fr", gap: 4 }}>
          {panes.map((p, i) => (
            <Pane key={i} {...p} collector={collector} />
          ))}
        </div>
      </div>
    );
  }
  createRoot(el).render(<App />);
  return { setPanes: (p) => set(p), input: () => document.getElementById("probe") as HTMLInputElement | null };
}
