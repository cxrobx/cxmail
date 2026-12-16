import { describe, expect, it } from "vitest";
import { isMessageLinkUrl, parseMessageLink } from "@/lib/messageLink";
import { parseDraftLink } from "@/lib/draftLink";

// Exactly what the MCP emits (pinned on the Rust side by
// `the_message_that_prompted_this_gets_both_links` and
// `reserved_characters_are_encoded` in mcp/message_links.rs).
const REAL =
  "cxmail://message/SA0PR18MB36474429ABF474E0BDBB91DDAE732%40SA0PR18MB3647.namprd18.prod.outlook.com?account=chris%40cxventures.io&folder=INBOX&uid=1108";
const RESERVED =
  "cxmail://message/a%2Bb%3Dc%2Fd%26e%3Ff%23g%25h%40x.example?account=me%2Btag%40example.com&folder=%5BGmail%5D%2FAll%20Mail&uid=5";

describe("parseMessageLink", () => {
  it("reads the link the MCP emits", () => {
    expect(parseMessageLink(REAL)).toEqual({
      kind: "message",
      messageId: "SA0PR18MB36474429ABF474E0BDBB91DDAE732@SA0PR18MB3647.namprd18.prod.outlook.com",
      account: "chris@cxventures.io",
      folder: "INBOX",
      uid: 1108,
    });
  });

  it("round-trips every reserved character", () => {
    expect(parseMessageLink(RESERVED)).toEqual({
      kind: "message",
      messageId: "a+b=c/d&e?f#g%h@x.example",
      account: "me+tag@example.com",
      folder: "[Gmail]/All Mail",
      uid: 5,
    });
  });

  it("reads thread links, and links with no hints", () => {
    expect(parseMessageLink("cxmail://thread/x%40y.example")).toEqual({ kind: "thread", messageId: "x@y.example" });
    expect(parseMessageLink("CXMAIL://Message/x%40y.example/")).toEqual({ kind: "message", messageId: "x@y.example" });
  });

  it("drops bad hints but keeps the link", () => {
    expect(parseMessageLink("cxmail://message/x%40y?uid=0&folder=")).toEqual({ kind: "message", messageId: "x@y" });
    expect(parseMessageLink("cxmail://message/x%40y?uid=99999999999")).toEqual({ kind: "message", messageId: "x@y" });
    expect(parseMessageLink("cxmail://message/x%40y?uid=12x")).toEqual({ kind: "message", messageId: "x@y" });
  });

  it("rejects anything else", () => {
    for (const bad of [
      "mailto:a@b.example",
      "cxmail://draft/0278e6ec-4dd4-4661-bd7e-b1cf34edb637",
      "cxmail://message/",
      "cxmail://message/no-at-sign",
      "cxmail://message/a%40b/extra",
      "cxmail://message/%E0%A4%A",
      `cxmail://message/${"a".repeat(1000)}%40b`,
      "cxmail://messages/a%40b",
      // Needs You's single-Mac form, resolved by resolve_message_link instead.
      `cxmail://message/12/${"a".repeat(64)}`,
    ]) {
      expect(parseMessageLink(bad), bad).toBeNull();
    }
  });

  it("is routed apart from draft links", () => {
    expect(isMessageLinkUrl(REAL)).toBe(true);
    expect(isMessageLinkUrl("cxmail://thread/a%40b")).toBe(true);
    expect(isMessageLinkUrl("cxmail://draft/abc")).toBe(false);
    expect(parseDraftLink(REAL)).toBeNull();
  });
});
