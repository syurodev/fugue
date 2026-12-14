/** Three dots that pulse one after the other while a run works; still under reduced motion. Never announced. */
export function LiveDots() {
  return (
    <span data-part="live-dots" role="img" aria-label="Working" className="flex items-center gap-xs py-xs text-fg-subtle">
      {["", "[animation-delay:150ms]", "[animation-delay:300ms]"].map((delay) => (
        <span key={delay} aria-hidden className={`size-1.5 animate-pulse rounded-full bg-current motion-reduce:animate-none ${delay}`} />
      ))}
    </span>
  );
}
