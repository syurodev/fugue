// The positions of the team tree on the graph canvas (desktop-app §5.2): a
// tidy tree, parents centred over their children, one slot per leaf. Pure, so
// the layout is the same for a 3-agent and a 64-agent team.

import { STATE_ASKING, STATE_FAILED } from "./teamChannelModel";
import { buildTree, stateBadge, type TreeNode } from "./teamTreeModel";
import type { TaskNodeVM } from "./teamTypes";

export const GRAPH_NODE_WIDTH = 208;
/** The height of an agent card: the name row, the role row and the usage row. */
export const GRAPH_NODE_HEIGHT = 76;
const GAP_X = 28;
const GAP_Y = 40;

export type GraphTone = "neutral" | "info" | "warning" | "danger";

export interface GraphPlacement {
  readonly node: TaskNodeVM;
  readonly x: number;
  readonly y: number;
  readonly childCount: number;
  readonly collapsed: boolean;
}

export interface GraphLink {
  readonly id: string;
  readonly source: string;
  readonly target: string;
  readonly tone: GraphTone;
}

export interface TeamGraph {
  readonly placements: readonly GraphPlacement[];
  readonly links: readonly GraphLink[];
}

function toneOf(state: string): GraphTone {
  if (state === STATE_FAILED) return "danger";
  if (state === STATE_ASKING) return "warning";
  const tone = stateBadge(state).tone;
  return tone === "info" || tone === "warning" || tone === "danger" ? tone : "neutral";
}

/** Lays the tree out; a collapsed node keeps itself and hides its subtree. */
export function layoutTeamGraph(tasks: readonly TaskNodeVM[], collapsed: ReadonlySet<string>): TeamGraph {
  const placements: GraphPlacement[] = [];
  const links: GraphLink[] = [];
  let nextLeaf = 0;
  const place = (n: TreeNode, depth: number): number => {
    const hidden = collapsed.has(n.node.taskId) && n.children.length > 0;
    const shown = hidden ? [] : n.children;
    const centres = shown.map((c) => place(c, depth + 1));
    let x: number;
    if (centres.length === 0) {
      x = nextLeaf * (GRAPH_NODE_WIDTH + GAP_X);
      nextLeaf += 1;
    } else {
      x = ((centres[0] ?? 0) + (centres[centres.length - 1] ?? 0)) / 2;
    }
    placements.push({ node: n.node, x, y: depth * (GRAPH_NODE_HEIGHT + GAP_Y), childCount: n.children.length, collapsed: hidden });
    for (const c of shown) links.push({ id: `${n.node.taskId}>${c.node.taskId}`, source: n.node.taskId, target: c.node.taskId, tone: toneOf(c.node.state) });
    return x;
  };
  for (const root of buildTree(tasks)) place(root, 0);
  return { placements, links };
}
