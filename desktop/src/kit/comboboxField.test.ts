import { describe, expect, it } from "vitest";
import { type ComboboxOption, suggestionsFor } from "./ComboboxField";

const options: ComboboxOption[] = [
  { value: "orders", label: "orders" },
  { value: "orders_test", label: "orders_test" },
  { value: "evil‮db", label: "evil<U+202E>db" },
];

describe("combobox suggestions", () => {
  it("shows every suggestion for an empty field and for one that holds a whole suggestion", () => {
    expect(suggestionsFor(options, "")).toEqual(options);
    expect(suggestionsFor(options, "orders")).toEqual(options);
  });

  it("narrows by what is typed, on the value and on the label, ignoring case", () => {
    expect(suggestionsFor(options, "TEST").map((o) => o.value)).toEqual(["orders_test"]);
    expect(suggestionsFor(options, "<u+202e>").map((o) => o.value)).toEqual(["evil‮db"]);
    expect(suggestionsFor(options, "nothing")).toEqual([]);
  });
});
