import "@xyflow/react/dist/style.css";
import {
  Background,
  BackgroundVariant,
  Controls,
  type Edge,
  Handle,
  type Node,
  type NodeProps,
  Position,
  ReactFlow,
  ReactFlowProvider,
  useReactFlow,
} from "@xyflow/react";
import { type ReactNode, useEffect, useMemo, useRef } from "react";
import { cn } from "./cn";

export type GraphEdgeTone = "neutral" | "info" | "warning" | "danger";

export interface GraphNodeSpec {
  readonly id: string;
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
  readonly content: ReactNode;
}

export interface GraphEdgeSpec {
  readonly id: string;
  readonly source: string;
  readonly target: string;
  readonly tone?: GraphEdgeTone;
}

export interface GraphFocus {
  readonly id: string;
  /** A new nonce asks for the same node again. */
  readonly nonce: number;
}

export interface GraphCanvasProps {
  readonly nodes: readonly GraphNodeSpec[];
  readonly edges: readonly GraphEdgeSpec[];
  readonly ariaLabel: string;
  /** Centres the view on this node when the nonce changes. */
  readonly focus?: GraphFocus | null;
  readonly onSelect?: (id: string) => void;
  readonly className?: string;
}

const EDGE_STROKE: Record<GraphEdgeTone, string> = {
  neutral: "var(--color-border)",
  info: "var(--color-status-info)",
  warning: "var(--color-status-warning)",
  danger: "var(--color-status-danger)",
};

/** The canvas is a plain agent tree, so the floating "React Flow" watermark is hidden (FUG-200); the library stays listed in docs/dependencies.md. */
export const GRAPH_PRO_OPTIONS = { hideAttribution: true } as const;

type CardData = { readonly content: ReactNode; readonly width: number };
type CardNode = Node<CardData, "card">;

function Card({ data }: NodeProps<CardNode>) {
  return (
    <div style={{ width: data.width }} data-part="graph-node">
      <Handle type="target" position={Position.Top} isConnectable={false} className="!size-0 !min-h-0 !min-w-0 !border-0 !bg-transparent" />
      {data.content}
      <Handle type="source" position={Position.Bottom} isConnectable={false} className="!size-0 !min-h-0 !min-w-0 !border-0 !bg-transparent" />
    </div>
  );
}

const NODE_TYPES = { card: Card };

function Focuser({ focus, nodes }: { readonly focus: GraphFocus | null | undefined; readonly nodes: readonly GraphNodeSpec[] }) {
  const flow = useReactFlow();
  // The latest nodes are read when a request arrives; a data refresh alone must not pull the view back while the user pans.
  const latest = useRef(nodes);
  latest.current = nodes;
  useEffect(() => {
    if (!focus) return;
    const n = latest.current.find((x) => x.id === focus.id);
    if (n) void flow.setCenter(n.x + n.width / 2, n.y + n.height / 2, { zoom: Math.max(flow.getZoom(), 0.8), duration: 200 });
  }, [flow, focus]);
  return null;
}

/** Fits the view again when the layout itself changes (a node added, removed, moved), never for a data refresh, so a pan is kept. */
function Refit({ nodes }: { readonly nodes: readonly GraphNodeSpec[] }) {
  const flow = useReactFlow();
  const layout = nodes.map((n) => `${n.id}:${n.x}:${n.y}`).join("|");
  useEffect(() => {
    if (layout === "") return;
    const frame = requestAnimationFrame(() => void flow.fitView({ padding: "48px", maxZoom: 1, duration: 150 }));
    return () => cancelAnimationFrame(frame);
  }, [flow, layout]);
  return null;
}

/**
 * A read-only graph: nodes at the positions the caller computed, joined by
 * elbow edges, with pan, zoom and fit from React Flow. The only place the app
 * imports it, so every graph in the app looks and behaves the same.
 */
export function GraphCanvas({ nodes, edges, ariaLabel, focus, onSelect, className }: GraphCanvasProps) {
  const flowNodes = useMemo<CardNode[]>(
    () =>
      nodes.map((n) => ({
        id: n.id,
        type: "card",
        position: { x: n.x, y: n.y },
        width: n.width,
        height: n.height,
        data: { content: n.content, width: n.width },
      })),
    [nodes],
  );
  const flowEdges = useMemo<Edge[]>(
    () =>
      edges.map((e) => ({
        id: e.id,
        source: e.source,
        target: e.target,
        type: "smoothstep",
        style: { stroke: EDGE_STROKE[e.tone ?? "neutral"], strokeWidth: 1.25 },
      })),
    [edges],
  );
  return (
    <section
      aria-label={ariaLabel}
      data-part="graph-canvas"
      className={cn(
        "h-full min-h-0 w-full bg-surface-base",
        "[--xy-background-color:var(--color-surface-base)] [--xy-background-pattern-color:var(--color-border)]",
        "[--xy-controls-button-background-color:var(--color-surface-raised)] [--xy-controls-button-background-color-hover:var(--color-fill-soft-hover)]",
        "[--xy-controls-button-color:var(--color-fg)] [--xy-controls-button-border-color:var(--color-border)]",
        className,
      )}
    >
      <ReactFlowProvider>
        <ReactFlow
          nodes={flowNodes}
          edges={flowEdges}
          nodeTypes={NODE_TYPES}
          nodesDraggable={false}
          nodesConnectable={false}
          elementsSelectable={false}
          fitView
          fitViewOptions={{ padding: "48px", maxZoom: 1 }}
          minZoom={0.25}
          maxZoom={1.5}
          onNodeClick={(_, node) => onSelect?.(node.id)}
          proOptions={GRAPH_PRO_OPTIONS}
        >
          <Background variant={BackgroundVariant.Dots} gap={14} size={1} />
          <Controls showInteractive={false} position="bottom-left" orientation="horizontal" />
          <Focuser focus={focus} nodes={nodes} />
          <Refit nodes={nodes} />
        </ReactFlow>
      </ReactFlowProvider>
    </section>
  );
}
