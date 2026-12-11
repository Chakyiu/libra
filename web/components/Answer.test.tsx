import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import Answer from "@/components/Answer";
import { cssColorToHex } from "@/lib/color";
import { safeHref } from "@/lib/safeHref";

const noop = () => {};

/** Render one answer body the way the thread does, then return the HTML. */
function render(text: string, writing = false) {
  return renderToStaticMarkup(<Answer text={text} writing={writing} turnKey="t" count={3} memoryCount={2} onCite={noop} onHover={noop} />);
}

describe("safeHref", () => {
  it("keeps http, https, relative and scheme-less hrefs", () => {
    for (const href of ["https://example.com/a?b=1", "http://example.com", "HTTPS://EXAMPLE.COM", "/settings/", "#cite-2", "page"]) {
      expect(safeHref(href), href).toBe(href);
    }
  });

  it("drops dangerous schemes, including the whitespace and case variants a prefix check misses", () => {
    for (const href of [
      "javascript:alert(1)",
      "JAVASCRIPT:alert(1)",
      " JavaScript:alert(1)",
      "java\tscript:alert(1)",
      "java\nscript:alert(1)",
      "\u0000javascript:alert(1)",
      "vbscript:msgbox(1)",
      "data:text/html,<script>alert(1)</script>",
      "file:///etc/passwd",
    ]) {
      expect(safeHref(href), JSON.stringify(href)).toBeNull();
    }
  });

  it("drops empty and unparseable hrefs", () => {
    expect(safeHref(undefined)).toBeNull();
    expect(safeHref("   ")).toBeNull();
    expect(safeHref("https://exa mple.com/%")).toBeNull();
  });
});

describe("Answer links", () => {
  it("renders [x](javascript:alert(1)) without an anchor", () => {
    // markdown-to-jsx reads a leading `[x]` as a task-list checkbox, so this exact form
    // never became a link; keep it inert either way.
    const html = render("[x](javascript:alert(1))");
    expect(html).not.toContain("<a ");
    expect(html).not.toContain("href=");
  });

  it("renders a javascript: link as inert text", () => {
    const html = render("[click](javascript:alert(1))");
    expect(html).toContain(">click<");
    expect(html).not.toContain("<a ");
    expect(html).not.toContain("href=");
  });

  it("renders a data: link as inert text", () => {
    const html = render("[click](data:text/html,<b>hi</b>)");
    expect(html).toContain(">click<");
    expect(html).not.toContain("<a ");
    expect(html).not.toContain("href=");
  });

  it("keeps an ordinary http(s) source link clickable and hardened", () => {
    const html = render("see [example](https://example.com/a)");
    expect(html).toContain('href="https://example.com/a"');
    expect(html).toContain('target="_blank"');
    expect(html).toContain('rel="noreferrer noopener"');
  });

  it("keeps a relative link clickable", () => {
    expect(render("see [settings](/settings/)")).toContain('href="/settings/"');
  });

  it("still turns [2] into a citation chip", () => {
    const html = render("second [2]");
    expect(html).toContain('aria-label="Source 2"');
    expect(html).not.toContain("href=");
  });

  it("leaves a citation past the given sources inert", () => {
    expect(render("ninth [9]")).toContain('data-missing=""');
  });

  it("turns [M1] into a distinct memory citation chip", () => {
    const html = render("remembered [M1]");
    expect(html).toContain('aria-label="Memory 1"');
    expect(html).toContain("cite--memory");
    expect(html).not.toContain("href=");
  });

  it("leaves a memory citation past the recalled memories inert", () => {
    expect(render("remembered [M3]")).toContain('data-missing=""');
  });
});

describe("generated files", () => {
  it("generates index.html and displays it in the answer content view", () => {
    const page = "<!doctype html><html><head><style>body{font-family:sans-serif}</style></head><body><h1>Generated page</h1><script>document.body.dataset.ready='yes'</script></body></html>";
    const html = render(`Here is the page.\n\n\`\`\`file:index.html\n${page}\n\`\`\``);
    expect(html).toContain("index.html");
    expect(html).toContain("<iframe");
    expect(html).toContain('title="index.html preview"');
    expect(html).toContain('sandbox="allow-scripts"');
    expect(html).toMatch(/srcdoc=/i);
    expect(html).toContain("Generated page");
  });

  it("keeps a non-HTML file as source text", () => {
    const html = render("```file:notes.txt\nhello\n```");
    expect(html).not.toContain("<iframe");
    expect(html).toContain("hello");
  });
});

describe("Mermaid diagrams", () => {
  it("renders a complete mermaid fence as an inline figure, not a code block or file", () => {
    const html = render("Before\n\n```mermaid\ngraph TD; A-->B;\n```\n\nAfter");
    expect(html).toContain('<figure class="mermaid"');
    expect(html).toContain('data-state="loading"');
    expect(html).toContain('aria-label="Mermaid flowchart"');
    expect(html).toContain("Drawing diagram…");
    expect(html).toContain("<p>Before</p>");
    expect(html).toContain("<p>After</p>");
    expect(html).not.toContain('class="lang-mermaid"');
    expect(html).not.toContain('class="file"');
  });

  it("accepts mixed case and surrounding whitespace in the mermaid info string", () => {
    expect(render("```  Mermaid   \ngraph TD; A-->B;\n```")).toContain('<figure class="mermaid"');
  });

  it("shows receiving copy without partial source while the fence is streaming", () => {
    const html = render("Before\n\n```mermaid\ngraph TD; A-->B;", true);
    expect(html).toContain("Receiving diagram…");
    expect(html).toContain('role="status"');
    expect(html).not.toContain("graph TD");
  });

  it("turns an unfinished fence into a readable error when streaming stops", () => {
    const html = render("Before\n\n```mermaid\ngraph TD; A-->B;");
    expect(html).toContain('data-state="error"');
    expect(html).toContain('role="alert"');
    expect(html).toContain("This Mermaid block did not finish streaming.");
    expect(html).toContain("Mermaid source");
    expect(html).toContain("graph TD");
  });

  it("uses the empty-block error for an empty mermaid fence", () => {
    const html = render("```mermaid\n\n```");
    expect(html).toContain('data-state="error"');
    expect(html).toContain("The Mermaid block is empty.");
  });

  it("renders multiple mermaid fences as independent figures", () => {
    const html = render("```mermaid\ngraph TD; A-->B;\n```\n\n```mermaid\npie\n  \"A\" : 1\n```");
    expect(html.match(/<figure class="mermaid"/g)).toHaveLength(2);
  });
});

describe("cssColorToHex", () => {
  it("converts the oklch tokens into colors Mermaid can adjust", () => {
    expect(cssColorToHex("oklch(20% 0.018 70)")).toBe("#1b150d");
    expect(cssColorToHex("oklch(93% 0.006 90)")).toBe("#e9e8e3");
    expect(cssColorToHex("oklch(52% 0.10 28)")).toBe("#9a5048");
  });

  it("keeps ordinary hex and rgb colors usable", () => {
    expect(cssColorToHex("#abc")).toBe("#aabbcc");
    expect(cssColorToHex("rgb(42, 36, 31)")).toBe("#2a241f");
    expect(cssColorToHex("color-mix(in oklch, red, blue)")).toBeNull();
  });
});
