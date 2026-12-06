import {
  AlertTriangle,
  CheckCircle2,
  Cpu,
  FileText,
  FolderGit2,
  Moon,
  Plus,
  Send,
  Settings,
  SlidersHorizontal,
  Sparkles,
  Sun,
  Terminal,
  Trash2,
} from "lucide-react";
import { useEffect, useState } from "react";
import {
  ApprovalCard,
  applyThemeMode,
  Badge,
  Banner,
  Button,
  Checkbox,
  Chip,
  CodeBlock,
  Dialog,
  DiffBlock,
  IconButton,
  InputGroup,
  InputGroupAddon,
  InputGroupText,
  InputGroupTextarea,
  Kbd,
  Menu,
  MenuCheckboxItem,
  MenuGroup,
  MenuGroupLabel,
  MenuItem,
  MenuRadioGroup,
  MenuRadioItem,
  MenuSeparator,
  MenuSubmenu,
  PALETTE_HUES,
  Popover,
  PopoverClose,
  PromptComposer,
  ScrollArea,
  Select,
  Separator,
  ShadcnTabs,
  ShadcnTabsContent,
  ShadcnTabsList,
  ShadcnTabsTrigger,
  STATUS_KINDS,
  Switch,
  TextField,
  type ThemeMode,
  Tooltip,
  TooltipProvider,
  Trace,
  TraceCollapsible,
  TraceCollapsibleContent,
  TraceCollapsibleTrigger,
  TraceDescription,
  TraceIcon,
  TraceLine,
  TraceTitle,
} from "../kit";

function initialThemeMode(): ThemeMode {
  const param = new URLSearchParams(window.location.search).get("theme");
  if (param === "dark" || param === "light") return param;
  return window.matchMedia?.("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

const MODEL_OPTIONS = [
  { value: "claude-sonnet", label: "Claude Sonnet 4", icon: <Sparkles className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden /> },
  { value: "gpt-5", label: "GPT-5", icon: <Cpu className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden /> },
  { value: "gemini-pro", label: "Gemini 2.5 Pro", icon: <Terminal className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden /> },
  { value: "legacy", label: "Legacy (Unavailable)", disabled: true },
];

const SCROLL_LINES = [
  "19:45:07.112 [host] listening on unix:/tmp/fugue.sock (protocol v1)",
  "19:45:07.204 [ui]   loaded bundled Inter + JetBrains Mono faces",
  "19:45:07.418 [kit]  tokens initialized (light/dark, contrast >= 4.5:1)",
  "19:45:08.009 [rpc]  hostStatus -> healthy (v0.14.0-dev)",
  "19:45:08.315 [work] subscribed to workspace event stream",
  "19:45:09.104 [diff] staged 18 files in desktop/src/kit/",
  "19:45:09.512 [gate] typecheck ok, biome ok, boundary ok",
  "19:45:10.001 [shot] ready for light and dark golden capture",
];

const SAMPLE_CODE = `export async function connectHost(socketPath: string): Promise<HostClient> {
  const transport = await openUnixTransport(socketPath);
  return createClient(HostService, transport);
}`;

const SAMPLE_DIFF = [
  { type: "hunk" as const, content: "@@ -14,5 +14,6 @@ export function hardenSession(session: HardenableSession) {" },
  { type: "context" as const, oldLine: 14, newLine: 14, content: "  session.setPermissionRequestHandler((_c, _p, cb) => cb(false));" },
  { type: "remove" as const, oldLine: 15, content: "  // allow local fonts only via app://app/" },
  { type: "add" as const, newLine: 15, content: "  // allow local bundled fonts via app://app/ with font/ttf MIME" },
  { type: "add" as const, newLine: 16, content: "  session.webRequest.onBeforeRequest(enforceAppSchemeOnly);" },
  { type: "context" as const, oldLine: 16, newLine: 17, content: "}" },
];

function Section({ title, subtitle, children }: { title: string; subtitle?: string; children: React.ReactNode }) {
  return (
    <section className="rounded-xl border border-border-subtle bg-surface-base p-xl">
      <div className="mb-lg flex flex-col gap-xxs">
        <h2 className="text-title text-fg">{title}</h2>
        {subtitle ? <p className="text-small text-fg-muted">{subtitle}</p> : null}
      </div>
      {children}
    </section>
  );
}

export function KitShowcase() {
  const [theme, setTheme] = useState<ThemeMode>(initialThemeMode);
  const [searchValue, setSearchValue] = useState("fugue-harness");
  const [secretValue, setSecretValue] = useState("sk-fugue-demo-token");
  const [timeoutMs, setTimeoutMs] = useState("4000");
  const [notesValue, setNotesValue] = useState("Enter submits when enterSubmits is enabled;\nShift+Enter inserts a newline.");
  const [selectedModel, setSelectedModel] = useState<string | null>("claude-sonnet");
  const [switchOn, setSwitchOn] = useState(true);
  const [switchOff, setSwitchOff] = useState(false);
  const [checkedOn, setCheckedOn] = useState(true);
  const [checkedOff, setCheckedOff] = useState(false);
  const [showSidebar, setShowSidebar] = useState(true);
  const [density, setDensity] = useState("comfortable");
  const [bannerVisible, setBannerVisible] = useState(true);
  const [docTab, setDocTab] = useState("overview");
  const [modeTab, setModeTab] = useState("chat");
  const [formDialogOpen, setFormDialogOpen] = useState(false);
  const [confirmDialogOpen, setConfirmDialogOpen] = useState(false);
  const [promptValue, setPromptValue] = useState("Inspect the strict CSP rules in appProtocol.ts and run targeted Vitest checks.");
  const [attachments, setAttachments] = useState([
    { id: "1", label: "appProtocol.ts" },
    { id: "2", label: "tokens.css" },
  ]);

  useEffect(() => {
    applyThemeMode(theme);
  }, [theme]);

  return (
    <TooltipProvider>
      <div className="min-h-screen bg-app-bg p-xxl text-fg">
        <main className="mx-auto flex max-w-[1120px] flex-col gap-xl">
          {/* Header */}
          <header className="flex flex-wrap items-center justify-between gap-lg rounded-xl border border-border-subtle bg-canvas-bg p-xl">
            <div className="flex flex-col gap-xs">
              <div className="flex items-center gap-md">
                <h1 className="text-display text-fg">Fugue UI Kit</h1>
                <Badge variant="status" status="info">
                  Layer 1 · E0
                </Badge>
                <Badge code>Base UI + Tailwind v4</Badge>
              </div>
              <p className="text-body text-fg-muted">
                Faithful CSS &amp; React port of <code className="font-mono text-code-small text-fg">ui/internal/theme</code> &amp;{" "}
                <code className="font-mono text-code-small text-fg">ui/internal/kit</code> with strict Electron CSP compliance.
              </p>
            </div>

            <div className="flex items-center gap-md">
              <ShadcnTabs className="gap-0" value={theme} onValueChange={(next) => setTheme(next as ThemeMode)}>
                <ShadcnTabsList>
                  <ShadcnTabsTrigger value="light">
                    <Sun className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
                    Light
                  </ShadcnTabsTrigger>
                  <ShadcnTabsTrigger value="dark">
                    <Moon className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
                    Dark
                  </ShadcnTabsTrigger>
                </ShadcnTabsList>
              </ShadcnTabs>
            </div>
          </header>

          {/* Design Tokens */}
          <Section title="Design Tokens" subtitle="Chrome surface hierarchy, typography scale (Inter & JetBrains Mono), and 8-hue WCAG >=4.5:1 palette.">
            <div className="grid grid-cols-1 gap-xl lg:grid-cols-2">
              <div className="flex min-w-0 flex-col gap-md">
                <div className="text-label text-fg">Chrome Surfaces &amp; Borders</div>
                <div className="grid grid-cols-5 gap-sm">
                  {[
                    { name: "app-bg", cls: "bg-app-bg" },
                    { name: "canvas-bg", cls: "bg-canvas-bg" },
                    { name: "surface-base", cls: "bg-surface-base" },
                    { name: "surface-raised", cls: "bg-surface-raised" },
                    { name: "surface-tinted", cls: "bg-surface-tinted" },
                  ].map((item) => (
                    <div key={item.name} className="flex flex-col gap-xs">
                      <div className={`h-10 rounded-md border border-border ${item.cls}`} />
                      <span className="truncate font-mono text-code-small text-fg-muted">{item.name}</span>
                    </div>
                  ))}
                </div>

                <Separator subtle className="my-xs" />

                <div className="text-label text-fg">Typography Scale</div>
                <div className="flex flex-col gap-xs rounded-lg border border-border-subtle bg-canvas-bg p-lg">
                  <div className="text-display text-fg">Display 20/28 Medium</div>
                  <div className="text-heading text-fg">Heading 16/24 Medium</div>
                  <div className="text-title text-fg">Title 14/20 Medium</div>
                  <div className="text-prose text-fg">Prose 14/22 Normal — long-form reading measure</div>
                  <div className="flex flex-wrap items-baseline gap-lg">
                    <span className="text-label text-fg">Label 13/18 Medium</span>
                    <span className="text-body text-fg">Body 13/18 Normal</span>
                    <span className="text-small text-fg-muted">Small 12/16</span>
                    <span className="text-caption text-fg-subtle">Caption 11/16</span>
                  </div>
                  <div className="flex flex-wrap items-baseline gap-lg rounded-sm bg-surface-tinted px-md py-xs">
                    <span className="font-mono text-code text-fg">Code 13/20 JetBrains Mono</span>
                    <span className="font-mono text-code-small text-fg-muted">CodeSmall 12/16</span>
                  </div>
                </div>
              </div>

              <div className="flex flex-col gap-md">
                <div className="text-label text-fg">8-Hue Palette &amp; Soft Tones</div>
                <div className="flex flex-wrap gap-sm">
                  {PALETTE_HUES.map((hue) => (
                    <Badge key={hue} variant="hue" hue={hue}>
                      {hue}
                    </Badge>
                  ))}
                </div>

                <div className="text-label text-fg">Semantic Status &amp; Env Badges</div>
                <div className="flex flex-wrap items-center gap-sm">
                  {STATUS_KINDS.map((status) => (
                    <Badge key={status} variant="status" status={status}>
                      {status}
                    </Badge>
                  ))}
                  <Badge variant="neutral">neutral</Badge>
                  <Badge variant="env" env="prod">
                    prod
                  </Badge>
                  <Badge variant="env" env="stg">
                    stg
                  </Badge>
                  <Badge variant="env" env="dev">
                    dev
                  </Badge>
                  <Badge code busy>
                    syncing
                  </Badge>
                </div>

                <div className="text-label text-fg">Interactive Chips &amp; Shortcuts</div>
                <div className="flex flex-wrap items-center gap-sm">
                  <Chip icon={<Sparkles className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />} label="Claude Sonnet 4" suffix="· high" active />
                  <Chip icon={<FolderGit2 className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />} prefix="repo ›" label="fugue-harness" />
                  <Chip icon={<AlertTriangle className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />} label="auto-approve" warning />
                  <Chip label="read-only" readOnly />
                  <Chip label="disabled" disabled />
                  <Kbd>⌘K</Kbd>
                  <Kbd>⇧↵</Kbd>
                </div>
              </div>
            </div>
          </Section>

          {/* Buttons & IconButtons */}
          <Section title="Buttons & IconButtons" subtitle="Six button variants, four control heights (24 / 28 / 32 / 36 px), busy spinners, and tooltips.">
            <div className="flex flex-col gap-lg">
              <div className="flex flex-wrap items-center gap-md">
                <Button variant="primary" icon={<Plus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}>
                  Primary
                </Button>
                <Button variant="secondary">Secondary</Button>
                <Button variant="bordered">Bordered</Button>
                <Button variant="ghost">Ghost</Button>
                <Button variant="danger" icon={<Trash2 className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}>
                  Danger
                </Button>
                <Button variant="link">Link action</Button>
                <Button variant="primary" busy>
                  Saving
                </Button>
                <Button variant="secondary" disabled>
                  Disabled
                </Button>
              </div>

              <div className="flex flex-wrap items-center gap-md">
                <Button size="xs" variant="secondary">
                  Size XS (24px)
                </Button>
                <Button size="sm" variant="secondary">
                  Size SM (28px)
                </Button>
                <Button size="md" variant="secondary">
                  Size MD (32px)
                </Button>
                <Button size="lg" variant="primary">
                  Size LG (36px)
                </Button>

                <Separator orientation="vertical" className="mx-xs h-6" />

                <Tooltip content="Settings" shortcut="⌘,">
                  <IconButton variant="ghost" label="Settings" icon={<Settings className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />} />
                </Tooltip>
                <Tooltip content="Pin panel">
                  <IconButton
                    variant="secondary"
                    toggled
                    label="Pin panel"
                    icon={<SlidersHorizontal className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />}
                  />
                </Tooltip>
                <IconButton variant="bordered" busy label="Syncing" icon={<CheckCircle2 className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />} />
                <IconButton variant="primary-round" label="Send message" icon={<Send className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />} />
              </div>
            </div>
          </Section>

          {/* Banners */}
          <Section title="Banners" subtitle="In-flow status banners with action button and dismiss control.">
            <div className="flex flex-col gap-md">
              <Banner
                kind="info"
                title="Connected to host"
                message="Unix socket stream is active and receiving workspace updates."
                actionLabel="Inspect"
                onAction={() => {}}
              />
              <Banner
                kind="warning"
                title="Continuation budget at 80%"
                message="This run has used 4 of 5 continuation turns."
                visible={bannerVisible}
                dismissible
                onDismiss={() => setBannerVisible(false)}
              />
              <Banner kind="danger" title="Authentication required" message="Sign in to reconnect your provider token before starting a session." />
            </div>
          </Section>

          {/* Form Controls & Selection */}
          <Section title="Inputs, Selection & Toggles" subtitle="Base UI Field, Input, Select, Switch, Checkbox, and the input group.">
            <div className="grid grid-cols-1 gap-xl md:grid-cols-2">
              <div className="flex flex-col gap-lg">
                <TextField label="Workspace name" placeholder="e.g. fugue-harness" defaultValue="fugue-harness" helper="Shown in the workspace switcher." />
                <TextField label="Search sessions" variant="search" value={searchValue} onValueChange={setSearchValue} placeholder="Filter by title or ID..." />
                <TextField
                  label="API token"
                  variant="secret"
                  value={secretValue}
                  onValueChange={setSecretValue}
                  helper="Masked by default; click eye icon to inspect."
                />
                <div className="grid grid-cols-2 gap-md">
                  <TextField label="Timeout" variant="number" unit="ms" value={timeoutMs} onValueChange={setTimeoutMs} min={100} max={30000} />
                  <TextField label="Invalid field" defaultValue="bad-host" error="Must be a valid socket path." />
                </div>
              </div>

              <div className="flex flex-col gap-lg">
                <Select
                  label="Default model"
                  options={MODEL_OPTIONS}
                  value={selectedModel}
                  onValueChange={setSelectedModel}
                  helper="Applied to newly created sessions."
                  block
                />

                <InputGroup className="rounded-lg">
                  <InputGroupTextarea
                    aria-label="Composer prompt"
                    value={notesValue}
                    onChange={(e) => setNotesValue(e.target.value)}
                    rows={3}
                    placeholder="Composer prompt"
                  />
                  <InputGroupAddon align="block-end">
                    <InputGroupText>Input group with a textarea and a block-end addon.</InputGroupText>
                  </InputGroupAddon>
                </InputGroup>

                <div className="flex flex-wrap items-center gap-xl rounded-lg border border-border-subtle bg-canvas-bg p-lg">
                  <div className="flex flex-col gap-sm">
                    <Switch label="Stream output" checked={switchOn} onCheckedChange={setSwitchOn} />
                    <Switch label="Auto-approve" checked={switchOff} onCheckedChange={setSwitchOff} status="pending" />
                    <Switch label="Sync failed" checked={false} status="error" />
                    <Switch label="Disabled switch" checked disabled />
                  </div>

                  <Separator orientation="vertical" className="h-20" />

                  <div className="flex flex-col gap-sm">
                    <Checkbox label="Include diff" checked={checkedOn} onCheckedChange={setCheckedOn} />
                    <Checkbox label="Select all" indeterminate checked={false} onCheckedChange={() => {}} />
                    <Checkbox label="Read-only preview" checked={checkedOff} onCheckedChange={setCheckedOff} />
                    <Checkbox label="Disabled box" checked disabled />
                  </div>
                </div>
              </div>
            </div>
          </Section>

          {/* Tabs, Overlays & ScrollArea */}
          <Section title="Tabs, Overlays & ScrollArea" subtitle="Document & mode tabs, anchored Menu/Popover, Modal Dialog, and fading ScrollArea.">
            <div className="grid grid-cols-1 gap-xl lg:grid-cols-2">
              <div className="flex flex-col gap-lg">
                <ShadcnTabs value={docTab} onValueChange={(next) => typeof next === "string" && setDocTab(next)} className="gap-0">
                  <ShadcnTabsList variant="line">
                    <ShadcnTabsTrigger value="overview">Overview</ShadcnTabsTrigger>
                    <ShadcnTabsTrigger value="tokens">
                      Tokens
                      <span aria-hidden="true" title="Unsaved changes" className="size-[var(--space-sm)] rounded-full bg-status-info" />
                      <span className="sr-only">(unsaved)</span>
                    </ShadcnTabsTrigger>
                    <ShadcnTabsTrigger value="history" disabled>
                      History
                    </ShadcnTabsTrigger>
                  </ShadcnTabsList>
                  <ShadcnTabsContent value="overview" className="pt-lg">
                    <p className="text-body text-fg-muted">Document tabs support icons, dirty indicators, disabled tabs, and keyboard arrow navigation.</p>
                  </ShadcnTabsContent>
                  <ShadcnTabsContent value="tokens" className="pt-lg">
                    <p className="text-body text-fg-muted">All color and dimension tokens resolve from CSS custom properties.</p>
                  </ShadcnTabsContent>
                  <ShadcnTabsContent value="history" className="pt-lg">
                    <p className="text-body text-fg-muted">Disabled panel.</p>
                  </ShadcnTabsContent>
                </ShadcnTabs>

                <div className="flex flex-wrap items-center gap-md">
                  <ShadcnTabs value={modeTab} onValueChange={(next) => typeof next === "string" && setModeTab(next)} className="gap-0">
                    <ShadcnTabsList>
                      <ShadcnTabsTrigger value="chat">Chat</ShadcnTabsTrigger>
                      <ShadcnTabsTrigger value="diff">Diff</ShadcnTabsTrigger>
                      <ShadcnTabsTrigger value="logs">Logs</ShadcnTabsTrigger>
                    </ShadcnTabsList>
                  </ShadcnTabs>
                </div>

                <div className="flex flex-wrap items-center gap-md pt-xs">
                  <Menu trigger={<Button variant="bordered">Open Menu</Button>}>
                    <MenuGroup>
                      <MenuGroupLabel>Session Actions</MenuGroupLabel>
                      <MenuItem shortcut="⌘N" icon={<Plus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}>
                        New session
                      </MenuItem>
                      <MenuCheckboxItem checked={showSidebar} onCheckedChange={setShowSidebar} shortcut="⌘B">
                        Show sidebar
                      </MenuCheckboxItem>
                    </MenuGroup>
                    <MenuSeparator />
                    <MenuGroup>
                      <MenuGroupLabel>Density</MenuGroupLabel>
                      <MenuRadioGroup value={density} onValueChange={(v) => setDensity(String(v))}>
                        <MenuRadioItem value="compact">Compact</MenuRadioItem>
                        <MenuRadioItem value="comfortable">Comfortable</MenuRadioItem>
                      </MenuRadioGroup>
                    </MenuGroup>
                    <MenuSeparator />
                    <MenuSubmenu label="Export">
                      <MenuItem>Markdown (.md)</MenuItem>
                      <MenuItem>JSON transcript</MenuItem>
                    </MenuSubmenu>
                    <MenuSeparator />
                    <MenuItem danger icon={<Trash2 className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}>
                      Delete session
                    </MenuItem>
                  </Menu>

                  <Popover
                    trigger={<Button variant="secondary">Open Popover</Button>}
                    title="Continuation Budget"
                    description="Adjust maximum automatic continuation steps."
                  >
                    <div className="flex flex-col gap-md">
                      <TextField label="Max steps" variant="number" defaultValue="5" unit="turns" />
                      <div className="flex justify-end gap-sm">
                        <PopoverClose
                          render={
                            <Button size="sm" variant="primary">
                              Apply
                            </Button>
                          }
                        />
                      </div>
                    </div>
                  </Popover>

                  <Dialog
                    open={formDialogOpen}
                    onOpenChange={setFormDialogOpen}
                    variant="form"
                    title="Edit Workspace"
                    description="Configure the root repository path and default branch."
                    trigger={<Button variant="primary">Form Dialog</Button>}
                    primaryLabel="Save changes"
                    onPrimary={() => setFormDialogOpen(false)}
                  >
                    <div className="flex flex-col gap-md">
                      <TextField label="Display name" defaultValue="fugue-harness" />
                      <TextField label="Root path" defaultValue="/Users/dev/fugue-harness" />
                    </div>
                  </Dialog>

                  <Dialog
                    open={confirmDialogOpen}
                    onOpenChange={setConfirmDialogOpen}
                    variant="confirm"
                    title="Delete Session?"
                    description="This permanently removes the session transcript and cannot be undone."
                    trigger={<Button variant="danger">Confirm Dialog</Button>}
                    primaryLabel="Delete"
                    onPrimary={() => setConfirmDialogOpen(false)}
                  />
                </div>
              </div>

              <div className="flex flex-col gap-xs">
                <div className="text-label text-fg">ScrollArea (JetBrains Mono log stream)</div>
                <ScrollArea className="h-[180px] rounded-lg border border-border-subtle bg-surface-tinted p-md">
                  <div className="flex flex-col gap-xs font-mono text-code-small text-fg">
                    {SCROLL_LINES.map((line) => (
                      <div key={line} className="whitespace-nowrap">
                        {line}
                      </div>
                    ))}
                  </div>
                </ScrollArea>
              </div>
            </div>
          </Section>

          {/* AI & Transcript Primitives */}
          <Section
            title="AI & Transcript Primitives"
            subtitle="Thinking traces, tool invocations, code & unified diff blocks, approval requests, and unified prompt composer."
          >
            <div className="grid grid-cols-1 gap-xl lg:grid-cols-2">
              <div className="flex min-w-0 flex-col gap-md">
                <TraceCollapsible defaultOpen>
                  <TraceCollapsibleTrigger>
                    <TraceLine status="running">
                      <TraceTitle>Thinking…</TraceTitle>
                      <TraceDescription>1.8s</TraceDescription>
                    </TraceLine>
                  </TraceCollapsibleTrigger>
                  <TraceCollapsibleContent>
                    Inspecting appProtocol.ts MIME table and Base UI CSPProvider configuration to ensure zero inline style violations under strict style-src
                    'self'.
                  </TraceCollapsibleContent>
                </TraceCollapsible>

                <Trace>
                  <TraceCollapsible>
                    <TraceCollapsibleTrigger>
                      <TraceLine>
                        <TraceIcon>
                          <FileText />
                        </TraceIcon>
                        <TraceTitle>Read desktop/src/main/appProtocol.ts</TraceTitle>
                        <TraceDescription>14ms</TraceDescription>
                      </TraceLine>
                    </TraceCollapsibleTrigger>
                    <TraceCollapsibleContent>
                      <CodeBlock
                        filename="output"
                        language="text"
                        code={'".ttf": "font/ttf",\n"CONTENT_SECURITY_POLICY": "default-src \'none\'"'}
                        showLineNumbers={false}
                      />
                    </TraceCollapsibleContent>
                  </TraceCollapsible>
                  <TraceLine status="running">
                    <TraceIcon>
                      <Terminal />
                    </TraceIcon>
                    <TraceTitle>Ran bunx vitest run src/kit/</TraceTitle>
                    <TraceDescription>running…</TraceDescription>
                  </TraceLine>
                  <TraceLine status="error">
                    <TraceIcon>
                      <Terminal />
                    </TraceIcon>
                    <TraceTitle>Ran bun run typecheck</TraceTitle>
                    <TraceDescription>exit 2</TraceDescription>
                  </TraceLine>
                  <TraceLine status="pending">
                    <TraceIcon>
                      <Terminal />
                    </TraceIcon>
                    <TraceTitle>Ran bun run lint</TraceTitle>
                  </TraceLine>
                </Trace>

                <ApprovalCard
                  toolName="bash"
                  risk="high"
                  summary="Run database migration script against staging workspace container."
                  commandPreview="fugue-ctl workspace migrate --env stg --dry-run=false"
                  onDeny={() => {}}
                  onAllowSession={() => {}}
                  onAllow={() => {}}
                />
              </div>

              <div className="flex min-w-0 flex-col gap-md">
                <CodeBlock filename="desktop/src/renderer/rpc/connect.ts" language="ts" code={SAMPLE_CODE} />

                <DiffBlock filePath="desktop/src/main/hardening.ts" lines={SAMPLE_DIFF} />

                <PromptComposer
                  value={promptValue}
                  onValueChange={setPromptValue}
                  onSubmit={() => {}}
                  onAttach={() => {}}
                  attachments={attachments}
                  onRemoveAttachment={(id) => setAttachments((prev) => prev.filter((item) => item.id !== id))}
                  chipsSlot={
                    <>
                      <Chip
                        icon={<Sparkles className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
                        label="Claude Sonnet 4"
                        suffix="· high"
                        active
                      />
                      <Chip icon={<FolderGit2 className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />} prefix="root ›" label="fugue-harness" />
                      <Chip label="work" prefix="acct ›" />
                    </>
                  }
                />
              </div>
            </div>
          </Section>
        </main>
      </div>
    </TooltipProvider>
  );
}
