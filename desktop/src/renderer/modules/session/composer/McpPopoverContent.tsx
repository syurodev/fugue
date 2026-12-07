import { ChevronRight, RotateCw } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Button, Collapsible, CollapsibleContent, CollapsibleTrigger, cn, Spinner, TextField } from "../../../../kit";
import {
  groupMcpServers,
  MCP_SECTION_ORDER,
  MCP_SECTION_TITLE,
  type McpGroups,
  type McpSection,
  type McpServerEntry,
  type McpServerStatusVM,
  summarizeMcp,
} from "../../../data";
import { McpServerRow } from "./McpServerRow";

/** Above this many servers the popover offers a name filter. */
export const FILTER_FROM = 9;

export interface McpPopoverContentProps {
  readonly sessionId: string;
  readonly servers: readonly McpServerStatusVM[];
  readonly isLoading: boolean;
  readonly disabled: boolean;
  readonly error: Error | null;
  readonly authError: string | null;
  readonly busyServer?: string;
  readonly onRefresh: () => void;
  readonly onToggle: (name: string, enabled: boolean) => void;
  readonly onReconnect: (name: string) => void;
  readonly onSignIn: (name: string) => void;
}

function SectionTitle({ section, count }: { readonly section: McpSection; readonly count: number }) {
  return (
    <h3 className="m-0 px-lg pt-md pb-xs text-caption font-medium text-fg-muted">
      {MCP_SECTION_TITLE[section]} · {count}
    </h3>
  );
}

function navElements(root: HTMLElement | null): HTMLElement[] {
  return root ? Array.from(root.querySelectorAll<HTMLElement>("[data-mcp-nav]")) : [];
}

/** Header, filter and the grouped list: Connected, then Needs attention, then Disabled (collapsed). */
export function McpPopoverContent({
  sessionId,
  servers,
  isLoading,
  disabled,
  error,
  authError,
  busyServer,
  onRefresh,
  onToggle,
  onReconnect,
  onSignIn,
}: McpPopoverContentProps) {
  const [filter, setFilter] = useState("");
  const [disabledOpen, setDisabledOpen] = useState(false);
  const [activeKey, setActiveKey] = useState<string | null>(null);
  const [jumpPending, setJumpPending] = useState(false);
  const listRef = useRef<HTMLDivElement>(null);

  const summary = useMemo(() => summarizeMcp(servers), [servers]);
  const groups: McpGroups = useMemo(() => groupMcpServers(servers, filter), [servers, filter]);
  const filtering = filter.trim() !== "";
  const showFilter = servers.length >= FILTER_FROM;
  const disabledExpanded = disabledOpen || filtering;

  const focusFirstAttention = useCallback(() => {
    const el = listRef.current?.querySelector<HTMLElement>("[data-mcp-attention-first]");
    if (!el) return;
    el.scrollIntoView?.({ block: "center" });
    el.focus({ preventScroll: true });
  }, []);

  useEffect(() => {
    if (!jumpPending) return;
    setJumpPending(false);
    focusFirstAttention();
  }, [jumpPending, focusFirstAttention]);

  const jumpToAttention = () => {
    if (filtering) {
      setFilter("");
      setJumpPending(true);
      return;
    }
    focusFirstAttention();
  };

  const keyOf = (el: HTMLElement | null): string | null => el?.closest<HTMLElement>("[data-mcp-nav]")?.dataset.navKey ?? null;

  const onKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    const root = listRef.current;
    if (!root || !(event.target instanceof Node) || !root.contains(event.target)) return;
    const nav = navElements(root);
    const current = event.target instanceof HTMLElement ? event.target.closest<HTMLElement>("[data-mcp-nav]") : null;
    const index = current ? nav.indexOf(current) : -1;
    let next = -1;
    if (event.key === "ArrowDown") next = Math.min(nav.length - 1, index + 1);
    else if (event.key === "ArrowUp") next = Math.max(0, index - 1);
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = nav.length - 1;
    if (next < 0 || index < 0) return;
    event.preventDefault();
    nav[next]?.focus();
  };

  const tabKey = activeKey ?? defaultKey(groups);

  const rows = (list: readonly McpServerEntry[]) =>
    list.map((server) => (
      <McpServerRow
        key={server.name}
        sessionId={sessionId}
        server={server}
        disabled={disabled}
        busy={busyServer === server.name}
        active={tabKey === `row:${server.name}`}
        firstAttention={server === groups.attention[0]}
        onToggle={onToggle}
        onReconnect={onReconnect}
        onSignIn={onSignIn}
      />
    ));

  const empty = servers.length === 0;
  const noMatches = !empty && groups.connected.length + groups.attention.length + groups.disabled.length === 0;

  return (
    <div data-part="mcp-status-popover" className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-col gap-sm px-lg pt-lg pb-md">
        <div className="flex items-center justify-between gap-sm">
          <h2 className="m-0 text-label font-medium text-fg">MCP servers</h2>
          <Button size="xs" variant="ghost" aria-label="Refresh MCP servers" title="Refresh" onClick={onRefresh} disabled={isLoading}>
            {isLoading ? <Spinner size="xs" label="Loading MCP servers" /> : <RotateCw className="size-[var(--icon-xs)]" aria-hidden />}
          </Button>
        </div>
        {empty ? null : (
          <p data-part="mcp-summary" className="m-0 text-small text-fg-muted">
            {summary.connected} of {summary.total} connected
            {summary.connecting > 0 ? ` · ${summary.connecting} connecting` : null}
            {summary.attention > 0 ? (
              <>
                {" · "}
                <button
                  type="button"
                  data-part="mcp-jump-attention"
                  onClick={jumpToAttention}
                  className="kit-focus-ring cursor-pointer rounded-xs border-0 bg-transparent p-0 text-small text-tone-warning-fg underline underline-offset-2"
                >
                  {summary.attention} need attention
                </button>
              </>
            ) : null}
          </p>
        )}
        {showFilter ? (
          <TextField
            variant="search"
            placeholder="Filter servers"
            ariaLabel="Filter MCP servers"
            className="[&_input::-webkit-search-cancel-button]:hidden"
            value={filter}
            onValueChange={setFilter}
          />
        ) : null}
        {error ? <p className="m-0 text-small text-tone-danger-fg">{error.message}</p> : null}
        {authError ? <p className="m-0 text-small text-tone-danger-fg">{authError}</p> : null}
      </div>

      {empty ? (
        <p className="m-0 px-lg pb-lg text-small text-fg-muted">{isLoading ? "Checking MCP servers…" : "No MCP servers configured."}</p>
      ) : noMatches ? (
        <p className="m-0 px-lg pb-lg text-small text-fg-muted">No servers match “{filter.trim()}”.</p>
      ) : (
        // biome-ignore lint/a11y/noStaticElementInteractions: roving arrow-key focus for the rows inside; the container itself takes no focus.
        <div
          ref={listRef}
          data-part="mcp-server-list"
          onKeyDown={onKeyDown}
          onFocusCapture={(e) => {
            const key = keyOf(e.target instanceof HTMLElement ? e.target : null);
            if (key) setActiveKey(key);
          }}
          className="min-h-0 flex-1 overflow-y-auto px-xs pb-md"
        >
          {MCP_SECTION_ORDER.map((section) => {
            const list = groups[section];
            if (list.length === 0) return null;
            if (section === "disabled") {
              return (
                <Collapsible key={section} open={disabledExpanded} onOpenChange={setDisabledOpen}>
                  <CollapsibleTrigger
                    data-mcp-nav=""
                    data-nav-key="section:disabled"
                    tabIndex={tabKey === "section:disabled" ? 0 : -1}
                    className="kit-focus-ring group flex w-full cursor-pointer items-center gap-xs rounded-md border-0 bg-transparent px-lg pt-md pb-xs text-left text-caption font-medium text-fg-muted hover:bg-hover-wash"
                  >
                    <ChevronRight className={cn("size-[var(--icon-xs)] transition-transform group-data-[panel-open]:rotate-90")} aria-hidden />
                    {MCP_SECTION_TITLE[section]} · {list.length}
                  </CollapsibleTrigger>
                  <CollapsibleContent>
                    <ul aria-label="Disabled servers" className="m-0 list-none p-0">
                      {rows(list)}
                    </ul>
                  </CollapsibleContent>
                </Collapsible>
              );
            }
            return (
              <section key={section} aria-label={MCP_SECTION_TITLE[section]}>
                <SectionTitle section={section} count={list.length} />
                <ul aria-label={`${MCP_SECTION_TITLE[section]} servers`} className="m-0 list-none p-0">
                  {rows(list)}
                </ul>
              </section>
            );
          })}
        </div>
      )}
    </div>
  );
}

/** The first row in display order is the tab stop until focus moves. */
function defaultKey(groups: McpGroups): string | null {
  const first = groups.connected[0] ?? groups.attention[0];
  if (first) return `row:${first.name}`;
  return groups.disabled.length > 0 ? "section:disabled" : null;
}
