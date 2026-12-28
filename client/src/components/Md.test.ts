import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { safeHref, splitText, topicPath } from "../logic/markdown";
import { drawMath, drawMermaid } from "./Diagram";
import { Md } from "./Md";

const html = (src: string) => renderToStaticMarkup(createElement(Md, { source: src }));

describe("Md", () => {
  it("renders headings, emphasis, inline code and line breaks", () => {
    const out = html("# Title\n\nsome **bold** and *soft* with `code`\nnext line");
    expect(out).toContain("<h2>Title</h2>");
    expect(out).toContain("<strong>bold</strong>");
    expect(out).toContain("<em>soft</em>");
    expect(out).toContain("<code>code</code>");
    expect(out).toContain("<br/>");
  });
  it("renders unordered, ordered and nested lists", () => {
    const out = html("- a\n  - inner\n- b\n\ntext between\n\n1. one\n2. two");
    expect(out).toContain("<ul><li>");
    expect(out).toContain("<ol");
    expect(out.match(/<ul>/g)?.length).toBe(2);
  });
  it("renders fenced code verbatim and tables", () => {
    expect(html("```\na < b\n```")).toContain("<pre>a &lt; b</pre>");
    const t = html("| a | b |\n|---|---|\n| 1 | 2 |");
    expect(t).toContain("<table>");
    expect(t).toContain("<th");
    expect(t).toContain(">2</td>");
  });
  it("never turns raw html into markup", () => {
    const out = html("<script>alert(1)</script> and <img src=x onerror=y>");
    expect(out).not.toContain("<script");
    expect(out).not.toContain("<img");
  });
  it("only links safe addresses", () => {
    expect(html("[x](javascript:alert(1))")).not.toContain("href");
    expect(html("[x](https://example.com)")).toContain('href="https://example.com"');
    expect(safeHref("data:text/html,x")).toBeNull();
    expect(safeHref("mailto:a@b.c")).toBe("mailto:a@b.c");
  });
});

describe("Md rendering extras", () => {
  it("UC-render-1: rust code gets colors and a copy button", () => {
    const out = html("```rust\nfn main() { let x = \"hi\"; }\n```");
    expect(out).toContain("hljs-keyword");
    expect(out).toContain("hljs-string");
    expect(out).toContain('data-act="copy-code"');
  });
  it("UC-render-1: an unknown code language shows plain text", () => {
    const out = html("```klingon\nqapla <x>\n```");
    expect(out).toContain("<pre>qapla &lt;x&gt;</pre>");
    expect(out).not.toContain("hljs");
  });
  it("UC-render-1: diff lines are marked as added and removed", () => {
    const out = html("```diff\n+new\n-old\n```");
    expect(out).toContain("hljs-addition");
    expect(out).toContain("hljs-deletion");
  });
  it("UC-render-2: a topic path opens the file viewer", () => {
    const out = html("see out/notes.md and `in/brief.txt` now.");
    expect(out).toContain('data-path="out/notes.md"');
    expect(out).toContain('data-path="in/brief.txt"');
    expect(topicPath("out/../x", null)).toBeNull();
    expect(topicPath("etc/passwd", null)).toBeNull();
    const a = { folder: "/home/u/.local/share/nier/topics/12", scratch: "/home/u/.cache/nier/topics/12", home: "/home/u" };
    expect(topicPath("/home/x/out/a.md", { folder: "/home/x" })).toBe("out/a.md");
    expect(topicPath("/other/out/a.md", { folder: "/home/x" })).toBeNull();
    expect(topicPath("/home/u/.local/share/nier/topics/12/out/a.md", a)).toBe("out/a.md");
    expect(topicPath("~/.local/share/nier/topics/12/out/a.md", a)).toBe("out/a.md");
    expect(topicPath("/home/u/.cache/nier/topics/12/out/a.pdf", a)).toBe("scratch-out/a.pdf");
    expect(topicPath("~/.cache/nier/topics/12/work/b/c.html", a)).toBe("work/b/c.html");
    expect(topicPath("~/.cache/nier/topics/12/tmp/t.txt", a)).toBe("tmp/t.txt");
    expect(topicPath("~/.local/share/nier/topics/13/out/a.md", a)).toBeNull();
    expect(topicPath("~/.cache/nier/topics/13/work/a.md", a)).toBeNull();
    expect(topicPath("/etc/passwd", a)).toBeNull();
    expect(topicPath("~/.cache/nier/topics/12/work/../../x.md", a)).toBeNull();
    expect(topicPath("~/x/out/a.md", { folder: "/f" })).toBeNull();
  });
  it("UC-render-2: a link to a topic file opens the file viewer, a link to any other path is plain text", () => {
    const out = html("[the **menu**](out/menu.md) and [`out/plan.md`](out/plan.md)");
    expect(out).toContain('data-path="out/menu.md"');
    expect(out).toContain("the <strong>menu</strong></button>");
    expect(out.match(/<button/g)?.length).toBe(2);
    expect(out).not.toContain("href");
    expect(html("[hosts](/etc/hosts)")).not.toContain("href");
    expect(html("[out/a.md](https://example.com/a)")).not.toContain("<button");
  });
  it("UC-render-2: a link to a topic file with a line number opens the file", () => {
    for (const link of ["out/a.md:12", "out/a.md:12:4", "out/a.md#L12", "out/a.md#L12-L20"]) {
      expect(html(`[the line](${link})`), link).toContain('data-path="out/a.md"');
      expect(html(`see \`${link}\``), link).toContain('data-path="out/a.md"');
    }
    expect(topicPath("/etc/hosts:12", null)).toBeNull();
    expect(html("see out/a.md:12 there")).toContain('data-path="out/a.md"');
  });
  it("UC-render-3: owner/repo#12 links to the issue", () => {
    const out = html("fixed in octo/nier#12, not a/b");
    expect(out).toContain('href="https://github.com/octo/nier/issues/12"');
    expect(out).toContain(">octo/nier#12</a>");
  });
  it("UC-render-4: :heart: is an emoji", () => {
    const out = html("love :heart: and :unknownname:");
    expect(out).toContain(String.fromCodePoint(0x2764, 0xfe0f));
    expect(out).toContain(":unknownname:");
  });
  it("UC-render-1: a mermaid fence becomes a diagram that is drawn lazily", () => {
    const out = html("```mermaid\ngraph TD; A-->B\n```");
    expect(out).toContain('class="diagram pending"');
    expect(out).toContain("graph TD; A--&gt;B");
  });
  it("UC-render-1: mermaid fence renders a diagram (dynamic import mocked)", async () => {
    const calls: string[] = [];
    const load = async () => ({
      initialize: () => calls.push("init"),
      render: async (_id: string, src: string) => ({ svg: `<svg data-src="${src.length}"></svg>` }),
    });
    const r = await drawMermaid("graph TD; A-->B", load);
    expect(r).toEqual({ ok: true, svg: '<svg data-src="15"></svg>' });
    expect(calls).toEqual(["init"]);
  });
  it("UC-render-1: a diagram that fails to parse reports an error so the source stays visible", async () => {
    const load = async () => ({
      initialize: () => undefined,
      render: async () => {
        throw new Error("Parse error");
      },
    });
    expect(await drawMermaid("nonsense", load)).toEqual({ ok: false, error: "Parse error" });
  });
  it("UC-render-1: math spans are lifted out of the text and rendered by katex lazily", async () => {
    const out = html("area $$x^2$$ and \\(y\\) inline, `\\(code\\)` stays");
    expect(out.match(/class="math/g)?.length).toBe(2);
    expect(out).toContain('class="math display raw"');
    expect(out).toContain("<code>\\(code\\)</code>");
    const r = await drawMath("x^2", true, async () => ({ renderToString: (t: string) => `<k>${t}</k>` }));
    expect(r).toEqual({ ok: true, svg: "<k>x^2</k>" });
  });
  it("UC-render-1: svg fence is an image not markup", () => {
    const out = html('```svg\n<svg onload="alert(1)"><script>x</script></svg>\n```');
    expect(out).toContain("<img");
    expect(out).toContain("data:image/svg+xml");
    expect(out).not.toContain("<svg");
    expect(out).not.toContain("<script");
    expect(out).not.toContain("onload=\"");
  });
});

describe("Md item references", () => {
  const buttons = (src: string) => [...html(src).matchAll(/<button[^>]*data-item="(\d+)"/g)].map((m) => Number(m[1]));
  it("turns #N after the word item into a button", () => {
    expect(buttons("I opened item #125 for you")).toEqual([125]);
    expect(html("Item #125")).toContain('class="mditem"');
    expect(html("Item #125")).toContain(">#125</button>");
  });
  it("links inside emphasis and list items", () => {
    expect(buttons("**item #3** and\n\n- question #4")).toEqual([3, 4]);
  });
  it("never links inside code spans or code blocks", () => {
    expect(buttons("`item #125`")).toEqual([]);
    expect(buttons("```\nitem #125\n```")).toEqual([]);
  });
  it("never links inside a link or a URL", () => {
    expect(buttons("[item #125](https://example.com/x)")).toEqual([]);
    expect(buttons("https://example.com/item #125")).toEqual([]);
    expect(buttons("<https://example.com/issues/item #125>")).toEqual([]);
  });
  it("does not link merge requests or GitLab issues", () => {
    expect(buttons("MR !18, issue #12 and #12 on GitLab")).toEqual([]);
  });
});

describe("splitText file paths", () => {
  const a = { folder: "/home/u/.local/share/nier/topics/12", scratch: "/home/u/.cache/nier/topics/12", home: "/home/u" };
  it("links absolute, tilde and scratch forms and keeps trailing punctuation as text", () => {
    const segs = splitText("see ~/.cache/nier/topics/12/work/x.md, and /home/u/.cache/nier/topics/12/out/y.pdf. Also out/a.md.", a);
    expect(segs.filter((g) => g.kind === "file").map((g) => (g as { path: string }).path)).toEqual(["work/x.md", "scratch-out/y.pdf", "out/a.md"]);
    expect(segs.map((g) => ("text" in g ? g.text : "")).join("")).toBe("see ~/.cache/nier/topics/12/work/x.md, and /home/u/.cache/nier/topics/12/out/y.pdf. Also out/a.md.");
  });
});
