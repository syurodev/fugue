// The structure tabs of the table workbench (FUG-292): Columns, Indexes, Foreign keys and the read-only DDL. Every name, type, default and comment came
// from the server: it is shown as text with hidden characters made visible (ServerText). The DDL is the host's reconstruction, not the server's text.

import { ArrowUpRight, Key } from "lucide-react";
import {
  Badge,
  Banner,
  Button,
  CodeEditor,
  ServerText,
  Spinner,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  Tooltip,
} from "../../../../kit";
import type { TableRef } from "../../../data";
import { dbFailureText, type TableDdlVM, type TableDescriptionVM, type TableForeignKeyVM, useTableDdl } from "../../../data";
import { multilineText } from "../grid/CellViewer";
import { catalogWarningText } from "../model/databaseTree";

const HEAD = "sticky top-0 z-sticky bg-surface-base";
const EMPTY = <span className="text-fg-subtle">—</span>;

function Frame({ children, label }: { readonly children: React.ReactNode; readonly label: string }) {
  return (
    // biome-ignore lint/a11y/useSemanticElements lint/a11y/noNoninteractiveTabindex: a scrolling region a keyboard user must reach to scroll it; a section would add no semantics here
    <div className="min-h-0 flex-1 overflow-auto" role="region" aria-label={label} tabIndex={0}>
      {children}
    </div>
  );
}

export function ColumnsTab({ table }: { readonly table: TableDescriptionVM }) {
  const pk = new Set(table.primaryKey?.columns.map((c) => c.name) ?? []);
  return (
    <Frame label="Columns">
      <Table data-part="columns-table">
        <TableHeader>
          <TableRow>
            <TableHead className={`${HEAD} w-12 text-right`}>#</TableHead>
            <TableHead className={HEAD}>Name</TableHead>
            <TableHead className={HEAD}>Type</TableHead>
            <TableHead className={HEAD}>Null</TableHead>
            <TableHead className={HEAD}>Default</TableHead>
            <TableHead className={HEAD}>Comment</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {table.columns.map((c) => (
            <TableRow key={c.ordinal}>
              <TableCell className="px-2 py-1.5 text-right text-caption text-fg-subtle kit-tabular">{c.ordinal}</TableCell>
              <TableCell className="px-2 py-1.5">
                <span className="inline-flex items-center gap-1.5">
                  {pk.has(c.name.name) ? (
                    <Tooltip content="Primary key" side="top">
                      <span role="img" aria-label="Primary key" className="inline-flex text-status-warning">
                        <Key className="size-[var(--icon-xs)]" strokeWidth={1.75} aria-hidden />
                      </span>
                    </Tooltip>
                  ) : null}
                  <ServerText text={c.name.display} mono />
                  {c.sensitive ? (
                    <Badge variant="status" status="warning">
                      sensitive
                    </Badge>
                  ) : null}
                </span>
              </TableCell>
              <TableCell className="px-2 py-1.5">
                <ServerText text={c.type} mono className="text-fg-muted" />
              </TableCell>
              <TableCell className="px-2 py-1.5 text-fg-muted">{c.nullable ? "yes" : "no"}</TableCell>
              <TableCell className="px-2 py-1.5">
                {c.hasDefault ? (
                  <ServerText text={c.defaultExpression} mono />
                ) : c.generated !== "" ? (
                  <span className="text-fg-muted">{c.generated.replace("_", " ")}</span>
                ) : (
                  EMPTY
                )}
              </TableCell>
              <TableCell className="px-2 py-1.5 text-fg-muted">{c.comment === "" ? EMPTY : <ServerText text={c.comment} max={300} />}</TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </Frame>
  );
}

export function IndexesTab({ table }: { readonly table: TableDescriptionVM }) {
  if (table.indexes.length === 0)
    return <p className="m-0 p-lg text-small text-fg-muted">This {table.kind === "table" ? "table" : "object"} has no indexes.</p>;
  return (
    <Frame label="Indexes">
      <Table data-part="indexes-table">
        <TableHeader>
          <TableRow>
            <TableHead className={HEAD}>Name</TableHead>
            <TableHead className={HEAD}>Columns</TableHead>
            <TableHead className={HEAD}>Method</TableHead>
            <TableHead className={HEAD}>Kind</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {table.indexes.map((i) => (
            <TableRow key={i.name}>
              <TableCell className="px-2 py-1.5">
                <ServerText text={i.name} mono />
              </TableCell>
              <TableCell className="px-2 py-1.5">
                <ServerText text={i.columns.join(", ")} mono className="text-fg-muted" />
              </TableCell>
              <TableCell className="px-2 py-1.5 text-fg-muted">
                <ServerText text={i.method} />
              </TableCell>
              <TableCell className="px-2 py-1.5">
                <span className="inline-flex gap-1">
                  {i.primary ? (
                    <Badge variant="status" status="info">
                      primary
                    </Badge>
                  ) : null}
                  {i.unique && !i.primary ? <Badge>unique</Badge> : null}
                  {i.constraint && !i.primary && !i.unique ? <Badge>constraint</Badge> : null}
                  {!i.primary && !i.unique && !i.constraint ? EMPTY : null}
                </span>
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </Frame>
  );
}

const names = (cols: readonly { readonly display: string }[]) => cols.map((c) => c.display).join(", ");

function ForeignKeyRows({
  keys,
  incoming,
  onOpen,
}: {
  readonly keys: readonly TableForeignKeyVM[];
  readonly incoming: boolean;
  readonly onOpen: (schema: string, table: string, display: string) => void;
}) {
  return keys.map((k) => {
    const from = incoming ? k.table : k.refTable;
    const fromSchema = incoming ? k.schema : k.refSchema;
    return (
      <TableRow key={`${incoming ? "in" : "out"}:${k.name}`}>
        <TableCell className="px-2 py-1.5">
          <ServerText text={k.name} mono />
        </TableCell>
        <TableCell className="px-2 py-1.5">
          <ServerText text={incoming ? names(k.refColumns) : names(k.columns)} mono className="text-fg-muted" />
        </TableCell>
        <TableCell className="px-2 py-1.5">
          <Button
            size="xs"
            variant="ghost"
            icon={<ArrowUpRight className="size-[var(--icon-xs)]" strokeWidth={1.75} aria-hidden />}
            onClick={() => onOpen(fromSchema.name, from.name, `${fromSchema.display}.${from.display}`)}
          >
            <ServerText text={`${fromSchema.display}.${from.display}`} mono />
          </Button>
          <span className="ms-1 text-fg-muted">
            (<ServerText text={incoming ? names(k.columns) : names(k.refColumns)} mono />)
          </span>
        </TableCell>
        <TableCell className="px-2 py-1.5 text-caption text-fg-muted">
          {k.onUpdate === "" && k.onDelete === ""
            ? EMPTY
            : `update ${k.onUpdate.toLowerCase() || "no action"} · delete ${k.onDelete.toLowerCase() || "no action"}`}
        </TableCell>
      </TableRow>
    );
  });
}

export function ForeignKeysTab({
  table,
  onOpen,
}: {
  readonly table: TableDescriptionVM;
  readonly onOpen: (schema: string, table: string, display: string) => void;
}) {
  if (table.foreignKeys.length === 0 && table.referencedBy.length === 0)
    return <p className="m-0 p-lg text-small text-fg-muted">No foreign keys point to or from this table.</p>;
  return (
    <Frame label="Foreign keys">
      <Table data-part="fk-table">
        <TableHeader>
          <TableRow>
            <TableHead className={HEAD}>Name</TableHead>
            <TableHead className={HEAD}>Columns</TableHead>
            <TableHead className={HEAD}>Points to / held by</TableHead>
            <TableHead className={HEAD}>Actions</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {table.foreignKeys.length > 0 ? (
            <TableRow>
              <TableCell colSpan={4} className="bg-fill-soft px-2 py-1 text-caption font-medium text-fg-muted">
                References
              </TableCell>
            </TableRow>
          ) : null}
          <ForeignKeyRows keys={table.foreignKeys} incoming={false} onOpen={onOpen} />
          {table.referencedBy.length > 0 ? (
            <TableRow>
              <TableCell colSpan={4} className="bg-fill-soft px-2 py-1 text-caption font-medium text-fg-muted">
                Referenced by
              </TableCell>
            </TableRow>
          ) : null}
          <ForeignKeyRows keys={table.referencedBy} incoming onOpen={onOpen} />
        </TableBody>
      </Table>
    </Frame>
  );
}

/** The DDL is read only when the tab is open (`active`): the host asks the server again each time. */
export function DdlTab({ target, active }: { readonly target: TableRef; readonly active: boolean }) {
  const ddl = useTableDdl(target, active);
  if (ddl.isLoading && !ddl.data) {
    return (
      <div className="flex items-center gap-sm p-lg text-small text-fg-muted" role="status">
        <Spinner size="sm" label="Reading the DDL" /> Reading the DDL…
      </div>
    );
  }
  if (ddl.error) {
    return (
      <div className="flex flex-col items-start gap-sm p-lg">
        <p role="alert" className="m-0 text-small text-status-danger">
          {dbFailureText(ddl.error)}
        </p>
        <Button size="xs" variant="bordered" onClick={ddl.refetch}>
          Retry
        </Button>
      </div>
    );
  }
  if (!ddl.data) return null;
  return <DdlView ddl={ddl.data} />;
}

function DdlView({ ddl }: { readonly ddl: TableDdlVM }) {
  // The text is shown as a reading aid: a hidden character, which an identifier can carry, is a visible marker.
  const text = ddl.hasHiddenCharacters ? multilineText(ddl.ddl) : ddl.ddl;
  return (
    <div className="flex min-h-0 flex-1 flex-col" data-part="ddl-view">
      {ddl.hasHiddenCharacters ? <Banner kind="warning" message="A name in this DDL holds hidden characters. They are shown as <U+XXXX>." /> : null}
      {ddl.warnings.map((w) => (
        <Banner
          key={`${w.code}:${w.schema}:${w.object}`}
          kind="info"
          message={
            w.code === "ddl_unsupported" ? "Fugue cannot write this object's DDL without leaving something out, so none is shown." : catalogWarningText(w)
          }
        />
      ))}
      {ddl.ddl === "" ? null : <CodeEditor text={text} fileName="ddl.sql" readOnly aria-label="Table DDL" className="min-h-0 flex-1" />}
    </div>
  );
}
