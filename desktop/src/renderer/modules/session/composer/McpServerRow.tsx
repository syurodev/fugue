import { Check, CircleHelp, MoreHorizontal, RotateCw, TriangleAlert, X } from "lucide-react";
import { type ReactElement, useLayoutEffect, useRef, useState } from "react";
import { Button, cn, IconButton, Menu, MenuItem, Spinner, Switch } from "../../../../kit";
import { MCP_STATE_META, type McpGlyph, type McpServerEntry, type McpState, useMcpAuthFlow } from "../../../data";

const GLYPHS: Record<McpGlyph, ReactElement> = {
  check: <Check className="size-[var(--icon-sm)]" strokeWidth={2} aria-hidden />,
  warning: <TriangleAlert className="size-[var(--icon-sm)]" strokeWidth={2} aria-hidden />,
  cross: <X className="size-[var(--icon-sm)]" strokeWidth={2} aria-hidden />,
  dash: <span className="block h-[2px] w-[10px] rounded-full bg-current" aria-hidden />,
  ring: <span className="block size-[10px] rounded-full border-2 border-current" aria-hidden />,
  unknown: <CircleHelp className="size-[var(--icon-sm)]" strokeWidth={2} aria-hidden />,
};

/** Text and glyph colors per state: the soft-tone foregrounds, which hold 4.5:1 on the popover surface in both themes. */
export const MCP_STATE_TONE: Record<McpState, string> = {
  connected: "text-tone-success-fg",
  connecting: "text-fg-muted",
  "needs-auth": "text-tone-warning-fg",
  failed: "text-tone-danger-fg",
  unknown: "text-fg-muted",
  disabled: "text-fg-muted",
};

const TAIL_CHARS = 8;
const SPLIT_FROM = 18;

/**
 * The name in full. Only when it does not fit does it shorten in the middle: the head is clipped and an
 * ellipsis of our own sits flush against the tail (CSS text-overflow would leave a gap before it).
 */
function ServerName({ name, muted }: { readonly name: string; readonly muted: boolean }) {
  const box = useRef<HTMLSpanElement>(null);
  const probe = useRef<HTMLSpanElement>(null);
  const [cut, setCut] = useState(false);
  const splittable = name.length >= SPLIT_FROM;

  useLayoutEffect(() => {
    const el = box.current;
    const full = probe.current;
    if (!el || !full || !splittable) return;
    const measure = () => setCut(full.offsetWidth > el.clientWidth);
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [splittable]);

  const head = name.slice(0, -TAIL_CHARS);
  const tail = name.slice(-TAIL_CHARS);
  return (
    <span ref={box} title={name} className={cn("relative flex min-w-0 text-body font-medium", muted ? "text-fg-muted" : "text-fg")}>
      <span className="sr-only">{name}</span>
      {splittable ? (
        <span ref={probe} aria-hidden className="invisible absolute whitespace-pre">
          {name}
        </span>
      ) : null}
      {cut ? (
        <>
          <span aria-hidden className="min-w-0 overflow-hidden whitespace-pre">
            {head}
          </span>
          <span aria-hidden className="shrink-0 whitespace-pre">
            …{tail}
          </span>
        </>
      ) : (
        <span aria-hidden className="whitespace-pre">
          {name}
        </span>
      )}
    </span>
  );
}

export interface McpServerRowProps {
  readonly sessionId: string;
  readonly server: McpServerEntry;
  readonly disabled: boolean;
  readonly busy: boolean;
  /** Roving focus: only the active row (and its actions) is a tab stop. */
  readonly active: boolean;
  readonly firstAttention: boolean;
  readonly onToggle: (name: string, enabled: boolean) => void;
  readonly onReconnect: (name: string) => void;
  readonly onSignIn: (name: string) => void;
}

/** One server: status glyph, full name, and only the actions that state needs. Plain row, no card. */
export function McpServerRow({ sessionId, server, disabled, busy, active, firstAttention, onToggle, onReconnect, onSignIn }: McpServerRowProps) {
  const { name, state } = server;
  const meta = MCP_STATE_META[state];
  const tone = MCP_STATE_TONE[state];
  const attention = meta.section === "attention";
  const twoLine = attention || state === "connecting";
  const enabled = state !== "disabled";
  const flow = useMcpAuthFlow(sessionId, state === "needs-auth" ? name : null);
  const tab = active ? 0 : -1;
  const inert = disabled || busy;

  return (
    <li
      data-part="mcp-server-row"
      data-state={state}
      data-mcp-nav=""
      data-nav-key={`row:${name}`}
      data-mcp-attention-first={firstAttention ? "" : undefined}
      tabIndex={tab}
      className={cn(
        "kit-focus-ring flex items-center gap-md rounded-md px-lg hover:bg-hover-wash focus-visible:bg-hover-wash",
        twoLine ? "min-h-[44px] py-xs" : "min-h-[34px]",
      )}
    >
      <span className={cn("inline-flex size-[var(--icon-md)] shrink-0 items-center justify-center", tone)} data-part="mcp-glyph" data-glyph={meta.glyph}>
        {GLYPHS[meta.glyph]}
      </span>

      <span className="flex min-w-0 flex-1 flex-col">
        <ServerName name={name} muted={!enabled} />
        <span className={cn(twoLine ? cn("text-caption", tone) : "sr-only")}>{meta.label}</span>
      </span>

      <span className="flex shrink-0 items-center gap-md">
        {busy ? <Spinner size="xs" label={`Updating ${name}`} className="text-fg-muted" /> : null}
        {state === "needs-auth" ? (
          <Button
            size="xs"
            variant="secondary"
            tabIndex={tab}
            disabled={inert}
            aria-label={flow ? `Continue signing in to ${name}` : `Sign in to ${name}`}
            onClick={() => onSignIn(name)}
          >
            {flow ? "Continue" : "Sign in"}
          </Button>
        ) : null}
        {state === "failed" || state === "unknown" ? (
          <Button size="xs" variant="secondary" tabIndex={tab} disabled={inert} aria-label={`Retry ${name}`} onClick={() => onReconnect(name)}>
            Retry
          </Button>
        ) : null}
        <Switch size="sm" aria-label={`Enable ${name}`} tabIndex={tab} checked={enabled} disabled={inert} onCheckedChange={(next) => onToggle(name, next)} />
        <span className="inline-flex size-[var(--control-xs)] items-center justify-center">
          {state === "connected" ? (
            <Menu
              align="end"
              trigger={
                <IconButton
                  size="xs"
                  label={`More actions for ${name}`}
                  tabIndex={tab}
                  disabled={inert}
                  icon={<MoreHorizontal className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
                />
              }
            >
              <MenuItem icon={<RotateCw className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />} onClick={() => onReconnect(name)}>
                Reconnect
              </MenuItem>
            </Menu>
          ) : null}
        </span>
      </span>
    </li>
  );
}
