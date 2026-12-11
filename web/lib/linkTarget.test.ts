import { describe, expect, it } from "vitest";
import { linkTarget } from "@/lib/linkTarget";

const current = "https://libra.test/?chat=old";

describe("linkTarget", () => {
  it("keeps a same-page query change in the app", () => {
    expect(linkTarget("/?chat=new", current)).toEqual({ kind: "app", href: "/?chat=new" });
  });

  it("keeps returning to the threadless home query in the app", () => {
    expect(linkTarget("/", current)).toEqual({ kind: "app", href: "/" });
  });

  it("loads a different page as a document", () => {
    expect(linkTarget("/settings/", current)).toEqual({ kind: "document", href: "/settings/" });
  });

  it("ignores the current exact address, external links, and hash links", () => {
    expect(linkTarget("/?chat=old", current)).toBeNull();
    expect(linkTarget("https://example.com/?chat=new", current)).toBeNull();
    expect(linkTarget("#sources", current)).toBeNull();
  });
});
