import { describe, expect, it } from "vitest";
import { createInitialSlotGrid, slotGridReducer } from "./slotGridModel";
import { MIN_COLUMN_PX, MIN_ROW_PX, type NeighbourSizes, neighbourRange, resizeNeighbours, rowWeights, sanitizeWeight } from "./slotResizeModel";

const pair = (over: Partial<NeighbourSizes> = {}): NeighbourSizes => ({ sizeA: 500, sizeB: 500, weightA: 1, weightB: 1, minPx: MIN_COLUMN_PX, ...over });

describe("resizeNeighbours (FUG-320)", () => {
  it("moves weight between the two neighbours and keeps their total", () => {
    const [a, b] = resizeNeighbours(pair(), 600);
    expect(a).toBeCloseTo(1.2, 3);
    expect(b).toBeCloseTo(0.8, 3);
    expect(a + b).toBeCloseTo(2, 3);
  });

  it("keeps the total when the weights are not equal", () => {
    const [a, b] = resizeNeighbours(pair({ sizeA: 625, sizeB: 500, weightA: 1.25, weightB: 1 }), 400);
    expect(a + b).toBeCloseTo(2.25, 2);
    // 400 of 1125 px.
    expect(a).toBeCloseTo((400 / 1125) * 2.25, 2);
  });

  it("never takes either neighbour below the minimum", () => {
    const low = resizeNeighbours(pair(), 10);
    expect(low[0] / (low[0] + low[1])).toBeCloseTo(MIN_COLUMN_PX / 1000, 3);
    const high = resizeNeighbours(pair(), 9999);
    expect(high[1] / (high[0] + high[1])).toBeCloseTo(MIN_COLUMN_PX / 1000, 3);
  });

  it("uses the row minimum of 160px for rows", () => {
    expect(neighbourRange({ sizeA: 300, sizeB: 300, minPx: MIN_ROW_PX })).toEqual({ min: 160, max: 440 });
  });

  it("leaves a pair that is too small for two minimums as it is", () => {
    expect(neighbourRange({ sizeA: 300, sizeB: 200, minPx: MIN_COLUMN_PX })).toEqual({ min: 300, max: 300 });
    expect(resizeNeighbours(pair({ sizeA: 300, sizeB: 200, weightA: 1.5, weightB: 1 }), 100)).toEqual([1.5, 1]);
  });

  it("changes nothing without a measured size", () => {
    expect(resizeNeighbours(pair({ sizeA: 0, sizeB: 0 }), 100)).toEqual([1, 1]);
  });
});

describe("sanitizeWeight", () => {
  it("keeps a positive finite number and defaults the rest to 1", () => {
    expect(sanitizeWeight(1.25)).toBe(1.25);
    for (const bad of [0, -1, Number.NaN, Number.POSITIVE_INFINITY, "2", null, undefined]) expect(sanitizeWeight(bad)).toBe(1);
  });
});

describe("resize actions in the grid reducer", () => {
  const three = () => {
    let state = createInitialSlotGrid("2-up");
    state = slotGridReducer(state, { type: "split_slot", slotId: "slot-2", direction: "right" });
    return state;
  };

  it("changes only the two neighbouring columns", () => {
    const state = three();
    expect(state.columns.map((c) => c.widthWeight)).toEqual([1.25, 1, 1]);
    const next = slotGridReducer(state, { type: "resize_columns", index: 1, weights: [1.4, 0.6] });
    expect(next.columns.map((c) => c.widthWeight)).toEqual([1.25, 1.4, 0.6]);
  });

  it("ignores a column that does not exist", () => {
    const state = createInitialSlotGrid("2-up");
    expect(slotGridReducer(state, { type: "resize_columns", index: 1, weights: [1, 1] })).toBe(state);
  });

  it("keeps the remaining columns' weights when a column closes", () => {
    const state = slotGridReducer(three(), { type: "resize_columns", index: 0, weights: [2, 0.5] });
    const next = slotGridReducer(state, { type: "close_slot", slotId: "slot-3" });
    expect(next.columns.map((c) => c.widthWeight)).toEqual([2, 0.5]);
  });

  it("sets the two rows of a column, and rows have equal weights until then", () => {
    const state = createInitialSlotGrid("2x2");
    expect(rowWeights(state.columns[0] ?? { id: "", widthWeight: 1, slots: [] })).toEqual([1, 1]);
    const next = slotGridReducer(state, { type: "resize_rows", colIndex: 1, row: 0, weights: [1.6, 0.4] });
    expect(next.columns[1]?.heightWeights).toEqual([1.6, 0.4]);
    expect(next.columns[0]?.heightWeights).toBeUndefined();
  });

  it("forgets the row weights when a column gains or loses a row, and keeps them when a slot is opened in a row", () => {
    const sized = slotGridReducer(createInitialSlotGrid("2x2"), { type: "resize_rows", colIndex: 0, row: 0, weights: [1.6, 0.4] });
    const opened = slotGridReducer(sized, { type: "open_in_slot", pane: { kind: "inbox", title: "Inbox" }, targetSlotId: "slot-1" });
    expect(opened.columns[0]?.heightWeights).toEqual([1.6, 0.4]);
    const closed = slotGridReducer(sized, { type: "close_slot", slotId: "slot-2" });
    expect(closed.columns[0]?.heightWeights).toBeUndefined();
    const split = slotGridReducer(closed, { type: "split_slot", slotId: "slot-1", direction: "down" });
    expect(split.columns[0]?.heightWeights).toBeUndefined();
  });
});
