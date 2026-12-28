import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { SubAgent } from "../api/types";
import { AgentEntry } from "./AgentRows";

const shell = (state: string) => ({ id: "1-sh-a", kind: "shell", desc: "sleep 2; exit 7", state, started: 0, ended: 2000 }) as SubAgent;

const row = (state: string) => renderToStaticMarkup(createElement(AgentEntry, { node: { a: shell(state), children: [] }, now: 5000 }));

describe("a background command in the task panel", () => {
  it("shows a failure as one", () => {
    expect(row("failed")).toContain("\u2715");
    expect(row("failed")).toContain("failed, 2s");
  });

  it("keeps the check mark for one that is done", () => {
    expect(row("done")).toContain("\u2713");
    expect(row("done")).toContain("done, 2s");
  });
});
