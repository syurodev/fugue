// Renderer-side measurements: long tasks, frame cadence, host->paint latency
// and a synthetic typing probe.
export const wall = () => performance.timeOrigin + performance.now();
export const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

export function pct(a: number[], p: number): number {
  if (!a.length) return NaN;
  const s = [...a].sort((x, y) => x - y);
  return s[Math.min(s.length - 1, Math.floor((p / 100) * s.length))]!;
}
const r1 = (n: number) => Math.round(n * 10) / 10;

/** Runs cb after the next frame has been presented (rAF + a macrotask). */
export function afterPaint(cb: (t: number) => void): void {
  requestAnimationFrame(() => {
    const mc = new MessageChannel();
    mc.port1.onmessage = () => cb(performance.now());
    mc.port2.postMessage(0);
  });
}

export class Collector {
  private longtasks: number[] = [];
  private frames: number[] = [];
  private paint: number[] = [];
  private input: number[] = [];
  private po: PerformanceObserver | null = null;
  private running = false;
  private t0 = 0;
  private inputTimer: ReturnType<typeof setTimeout> | null = null;

  start(inputEl?: HTMLInputElement | null): void {
    this.longtasks = [];
    this.frames = [];
    this.paint = [];
    this.input = [];
    this.running = true;
    this.t0 = performance.now();
    this.po = new PerformanceObserver((l) => l.getEntries().forEach((e) => this.longtasks.push(e.duration)));
    this.po.observe({ type: "longtask" });
    let last = performance.now();
    const loop = (t: number) => {
      if (!this.running) return;
      this.frames.push(t - last);
      last = t;
      requestAnimationFrame(loop);
    };
    requestAnimationFrame(loop);
    if (inputEl) this.probe(inputEl);
  }

  /** Dispatches a synthetic input event every 33 ms and records how late the
   * resulting frame is against the intended time (so a blocked main thread
   * shows up as latency). */
  private probe(el: HTMLInputElement): void {
    const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
    const t0 = performance.now();
    let k = 0;
    const tick = () => {
      if (!this.running) return;
      k++;
      const intended = t0 + k * 33;
      set.call(el, "x".repeat(k % 24));
      el.dispatchEvent(new Event("input", { bubbles: true }));
      requestAnimationFrame(() => this.input.push(performance.now() - intended));
      this.inputTimer = setTimeout(tick, Math.max(0, t0 + (k + 1) * 33 - performance.now()));
    };
    this.inputTimer = setTimeout(tick, 33);
  }

  recordPaint(stampsWall: number[], paintedAtPerf: number): void {
    const w = performance.timeOrigin + paintedAtPerf;
    for (const s of stampsWall) this.paint.push(w - s);
  }

  stop() {
    this.running = false;
    this.po?.disconnect();
    if (this.inputTimer) clearTimeout(this.inputTimer);
    const secs = (performance.now() - this.t0) / 1000;
    return {
      seconds: r1(secs),
      longTasks: { count: this.longtasks.length, over50: this.longtasks.filter((d) => d > 50).length, over100: this.longtasks.filter((d) => d > 100).length, maxMs: r1(Math.max(0, ...this.longtasks)) },
      fps: r1(this.frames.length / secs),
      frameIntervalP95Ms: r1(pct(this.frames, 95)),
      framesOver33ms: this.frames.filter((d) => d > 33.4).length,
      hostToPaintMs: this.paint.length ? { n: this.paint.length, p50: r1(pct(this.paint, 50)), p95: r1(pct(this.paint, 95)), max: r1(Math.max(...this.paint)) } : null,
      inputLatencyMs: this.input.length ? { n: this.input.length, p50: r1(pct(this.input, 50)), p95: r1(pct(this.input, 95)), max: r1(Math.max(...this.input)) } : null,
    };
  }
}

export function lat(a: number[]) {
  return a.length ? { n: a.length, p50: r1(pct(a, 50)), p95: r1(pct(a, 95)), max: r1(Math.max(...a)) } : null;
}
