import { CircleUser, Database, FolderTree, Globe, Inbox, KeyRound, ListTodo, MessageSquare, Server, Settings, Users } from "lucide-react";
import type { ReactNode } from "react";
import { IconButton, Tooltip } from "../../kit";
import { useShortcutLabel } from "./platformShortcut";
import type { RailSection } from "./types";

export interface LeftRailProps {
  readonly activeSection: RailSection;
  readonly sidebarCollapsed: boolean;
  readonly pendingInboxCount: number;
  readonly onSelectSection: (section: RailSection) => void;
}

interface RailItemSpec {
  readonly id: RailSection;
  readonly label: string;
  readonly icon: ReactNode;
  readonly badgeDot?: boolean;
}

export function LeftRail({ activeSection, sidebarCollapsed, pendingInboxCount, onSelectSection }: LeftRailProps) {
  const shortcut = useShortcutLabel();

  const topItems: RailItemSpec[] = [
    {
      id: "sessions",
      label: sidebarCollapsed ? "Workspaces & Sessions (show sidebar)" : "Workspaces & Sessions (toggle sidebar)",
      icon: <MessageSquare className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
    },
    {
      id: "files",
      label: sidebarCollapsed ? "Files (show sidebar)" : "Files (toggle sidebar)",
      icon: <FolderTree className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
    },
    {
      id: "workitems",
      label: "Tasks",
      icon: <ListTodo className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
    },
    {
      id: "inbox",
      label: pendingInboxCount > 0 ? `Inbox & Approvals (${pendingInboxCount} pending)` : "Inbox & Approvals",
      icon: <Inbox className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
      badgeDot: pendingInboxCount > 0,
    },
    {
      id: "tasks",
      label: "Teams",
      icon: <Users className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
    },
    {
      id: "accounts",
      label: "Accounts & Quota",
      icon: <CircleUser className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
    },
    {
      id: "vault",
      label: "Vault & Secrets",
      icon: <KeyRound className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
    },
    {
      id: "ssh",
      label: "SSH configurations",
      icon: <Server className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
    },
    {
      id: "database",
      label: "Database",
      icon: <Database className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
    },
    {
      id: "api",
      label: "API client",
      icon: <Globe className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
    },
  ];

  return (
    <nav
      aria-label="Primary rail"
      data-testid="app-left-rail"
      className="flex h-full w-9 shrink-0 flex-col items-center justify-between bg-app-bg py-1 select-none"
    >
      <div className="flex flex-col items-center gap-xs">
        {topItems.map((item) => {
          const isToggled = item.id === "sessions" || item.id === "files" ? activeSection === item.id && !sidebarCollapsed : activeSection === item.id;
          return (
            <div key={item.id} className="relative">
              <Tooltip content={item.label} side="right">
                <IconButton
                  size="sm"
                  variant="ghost"
                  focusWash
                  toggled={isToggled}
                  label={item.label}
                  onClick={() => onSelectSection(item.id)}
                  icon={item.icon}
                />
              </Tooltip>
              {item.badgeDot ? (
                <span
                  aria-hidden
                  className="pointer-events-none absolute top-0 right-0 size-[var(--space-sm)] rounded-full bg-status-warning ring-2 ring-app-bg"
                />
              ) : null}
            </div>
          );
        })}
      </div>

      <div className="flex flex-col items-center">
        <Tooltip content="Settings" shortcut={shortcut({ mod: true, key: "," })} side="right">
          <IconButton
            size="sm"
            variant="ghost"
            focusWash
            toggled={activeSection === "settings"}
            label="Settings"
            onClick={() => onSelectSection("settings")}
            icon={<Settings className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />}
          />
        </Tooltip>
      </div>
    </nav>
  );
}
