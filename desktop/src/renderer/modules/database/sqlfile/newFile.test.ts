import { describe, expect, it } from "vitest";
import { createQueryFile, fileStem, locateFolder, newFileFailureText, queryPath, STEM_MAX } from "./newFile";

describe("the name of a new query file", () => {
  it("keeps a plain connection name", () => {
    expect(fileStem("orders")).toBe("orders");
    expect(fileStem("Orders (RDS)")).toBe("Orders-RDS");
    expect(fileStem("prod_db.eu-1")).toBe("prod_db.eu-1");
  });

  it("removes separators, control and bidi characters so the name is never a path", () => {
    expect(fileStem("../../etc/passwd")).toBe("etc-passwd");
    expect(fileStem("a/b\\c")).toBe("a-b-c");
    expect(fileStem("x\u202ey\u0000z\n")).toBe("x-y-z");
    expect(fileStem("..")).toBe("query");
    expect(fileStem("   ")).toBe("query");
    expect(fileStem("")).toBe("query");
    expect(fileStem(".hidden")).toBe("hidden");
  });

  it("keeps letters of any script and cuts a long name", () => {
    expect(fileStem("Cơ sở dữ liệu")).toBe("Cơ-sở-dữ-liệu");
    expect(fileStem("日本語")).toBe("日本語");
    expect(fileStem("a".repeat(200))).toHaveLength(STEM_MAX);
  });

  it("does not make a name Windows reserves", () => {
    expect(fileStem("CON")).toBe("db-CON");
    expect(fileStem("lpt1")).toBe("db-lpt1");
    expect(fileStem("console")).toBe("console");
  });

  it("builds the path in the folder, with no doubled slash", () => {
    expect(queryPath("queries", "orders", 3)).toBe("queries/orders-3.sql");
    expect(queryPath("/queries/", "orders", 1)).toBe("queries/orders-1.sql");
    expect(queryPath("", "orders", 2)).toBe("orders-2.sql");
    expect(queryPath("a/b", "x", 1)).toBe("a/b/x-1.sql");
  });
});

describe("making the file", () => {
  const taken = (e: unknown) => e === "exists";
  const reason = () => "failed" as const;

  it("takes the smallest free number: the host refuses a name that exists, and the next is tried", async () => {
    const tried: string[] = [];
    const out = await createQueryFile(
      async (path) => {
        tried.push(path);
        if (tried.length < 3) throw "exists";
      },
      { folder: "queries", stem: "orders" },
      taken,
      reason,
    );
    expect(out).toEqual({ kind: "created", path: "queries/orders-3.sql" });
    expect(tried).toEqual(["queries/orders-1.sql", "queries/orders-2.sql", "queries/orders-3.sql"]);
  });

  it("stops at the first refusal that is not a taken name", async () => {
    let calls = 0;
    const out = await createQueryFile(
      async () => {
        calls++;
        throw "read-only";
      },
      { folder: "q", stem: "x" },
      taken,
      () => "read_only",
    );
    expect(out).toEqual({ kind: "failed", reason: "read_only" });
    expect(calls).toBe(1);
  });

  it("tells the user a folder the host refuses (hidden or node_modules) cannot hold a query file", async () => {
    const out = await createQueryFile(
      async () => {
        throw "invalid";
      },
      { folder: ".github", stem: "x" },
      taken,
      () => "invalid",
    );
    expect(out).toEqual({ kind: "failed", reason: "invalid" });
    expect(newFileFailureText("invalid")).toMatch(/Hidden folders and node_modules/);
  });

  it("gives up on a folder where every number is taken", async () => {
    const out = await createQueryFile(
      async () => {
        throw "exists";
      },
      { folder: "q", stem: "x" },
      taken,
      reason,
    );
    expect(out).toEqual({ kind: "failed", reason: "too_many" });
    expect(newFileFailureText("too_many")).toMatch(/Choose another folder/);
  });
});

describe("a folder the user picked", () => {
  const roots = [
    { name: "main", path: "/work/app", writable: true },
    { name: "docs", path: "/work/docs", writable: false },
  ];

  it("is found by the writable root that holds it, at a path boundary", () => {
    expect(locateFolder(roots, "/work/app")).toEqual({ rootName: "main", folder: "" });
    expect(locateFolder(roots, "/work/app/sql/reports/")).toEqual({ rootName: "main", folder: "sql/reports" });
    expect(locateFolder(roots, "/work/app-old/sql")).toBeNull();
  });

  it("is refused outside every root, in a read-only root, or with a .. in it", () => {
    expect(locateFolder(roots, "/etc")).toBeNull();
    expect(locateFolder(roots, "/work/docs/sql")).toBeNull();
    expect(locateFolder(roots, "/work/app/../secret")).toBeNull();
    expect(locateFolder(roots, "")).toBeNull();
  });

  it("reads a Windows path", () => {
    expect(locateFolder([{ name: "w", path: "C:\\work\\app", writable: true }], "C:\\work\\app\\sql")).toEqual({ rootName: "w", folder: "sql" });
  });
});
