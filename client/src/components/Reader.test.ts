import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { initialReader, set } from "../store/store";
import { Reader } from "./Reader";

vi.mock("../store/store", async (original) => {
  const store = await original<typeof import("../store/store")>();
  return { ...store, useStore: <T>(selector: (s: ReturnType<typeof store.getState>) => T) => selector(store.getState()) };
});

const page = (repos: [] | null) => {
  set({ reader: { ...initialReader, repos } });
  return renderToStaticMarkup(createElement(Reader));
};

vi.stubGlobal("window", { matchMedia: () => ({ matches: false }) });

describe("the reader", () => {
  it("says that no repository is configured, and nothing else is awaited", () => {
    const html = page([]);
    expect(html).toContain('<p class="rempty">No repository configured (NIER_READER_REPOS)</p>');
    expect(html.split("No repository configured")).toHaveLength(2);
    expect(html).not.toContain("Loading");
    expect(html).not.toContain("Pick a page");
  });

  it("is loading while the list of repositories is not known", () => {
    expect(page(null)).toContain("Loading");
  });
});
