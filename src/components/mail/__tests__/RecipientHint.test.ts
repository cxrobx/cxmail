import { it, expect } from "vitest";
import { recipientHint } from "../RecipientHint";

const known = [{ name: "Maya Chen", email: "maya@field.studio" }];
const hint = (email: string, name: string | null = null) =>
  recipientHint(known, [{ email, name }], "me@example.org");

it("flags lookalikes without correcting or guessing an address", () => {
  for (const host of [
    "fie1d.studio",
    "feild.studio",
    "fild.studio",
    "fieldd.studio",
  ]) {
    expect(hint("maya@" + host)?.warning).toBe(true);
  }
  expect(hint("maya@field.studio", "Maya Chen")).toBeNull();
  expect(hint("other@field.studio", "Maya Chen")?.warning).toBe(true);
  expect(hint("other@field.studio")).toBeNull();
  expect(hint("someone@example.org")).toBeNull();
  expect(hint("someone@new.example")?.warning).toBe(false);
});
