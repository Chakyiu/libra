import { describe, expect, it } from "vitest";
import { friendlyApiError } from "@/lib/api";

describe("friendlyApiError", () => {
  it("does not surface a Cloudflare HTML gateway page", () => {
    const html = `<!DOCTYPE html><html><head><title>itpuppy.cc | 502: Bad gateway</title></head><body>Bad gateway Error code 502</body></html>`;
    expect(friendlyApiError(502, "Bad Gateway", html)).toBe("502 Bad Gateway");
    expect(friendlyApiError(502, "Bad Gateway", html)).not.toMatch(/doctype|Bad gateway Error/i);
  });

  it("reads a JSON API error message", () => {
    expect(
      friendlyApiError(502, "Bad Gateway", `{"error":{"message":"models error: upstream 401 Unauthorized: Invalid API Key"}}`),
    ).toBe("upstream 401 Unauthorized: Invalid API Key");
  });
});
