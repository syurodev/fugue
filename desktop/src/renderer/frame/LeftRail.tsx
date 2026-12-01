import { AppWindow, CircleUser, Inbox, KeyRound, ListTodo, MessageSquare, Moon, Settings, Sun } from "lucide-react";
import type { ReactNode } from "react";
import { IconButton, type ThemeMode, Tooltip } from "../../kit";
import type { RailSection } from "./types";

export interface LeftRailProps {
  readonly activeSection: RailSection;
  readonly sidebarCollapsed: boolean;
  readonly pendingInboxCount: number;
  readonly theme: ThemeMode;
  readonly onSelectSection: (section: RailSection) => void;
  readonly onToggleTheme: () => void;
  readonly onNewWindow: () => void;
}

interface RailItemSpec {
  readonly id: RailSection;
  readonly label: string;
  readonly icon: ReactNode;
  readonly badgeDot?: boolean;
}

export function LeftRail({ activeSection, sidebarCollapsed, pendingInboxCount, theme, onSelectSection, onToggleTheme, onNewWindow }: LeftRailProps) {
  const isDark = theme === "dark";

  const topItems: RailItemSpec[] = [
    {
      id: "sessions",
      label: sidebarCollapsed ? "Workspaces & Sessions (show sidebar)" : "Workspaces & Sessions (toggle sidebar)",
      icon: <MessageSquare className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
    },
    {
      id: "inbox",
      label: pendingInboxCount > 0 ? `Inbox & Approvals (${pendingInboxCount} pending)` : "Inbox & Approvals",
      icon: <Inbox className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
      badgeDot: pendingInboxCount > 0,
    },
    {
      id: "tasks",
      label: "Workitems & Tasks",
      icon: <ListTodo className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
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
  ];

  return (
    <nav
      aria-label="Primary rail"
      data-testid="app-left-rail"
      className="flex w-[var(--rail-w)] shrink-0 flex-col items-center justify-between bg-app-bg py-xs select-none"
    >
      <div className="flex flex-col items-center gap-xs">
        {topItems.map((item) => {
          const isToggled = item.id === "sessions" ? activeSection === "sessions" && !sidebarCollapsed : activeSection === item.id;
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

      <div className="flex flex-col items-center gap-xs">
        <Tooltip content="New window" shortcut="⌘⇧N" side="right">
          <IconButton
            size="sm"
            variant="ghost"
            focusWash
            label="New window"
            onClick={onNewWindow}
            icon={<AppWindow className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />}
          />
        </Tooltip>

        <Tooltip content={isDark ? "Switch to light theme" : "Switch to dark theme"} shortcut="⌘D" side="right">
          <IconButton
            size="sm"
            variant="ghost"
            focusWash
            label={isDark ? "Switch to light theme" : "Switch to dark theme"}
            onClick={onToggleTheme}
            icon={
              isDark ? (
                <Sun className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />
              ) : (
                <Moon className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />
              )
            }
          />
        </Tooltip>

        <Tooltip content="Settings" shortcut="⌘," side="right">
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
