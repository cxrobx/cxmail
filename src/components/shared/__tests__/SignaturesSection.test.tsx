import { describe, it, expect, beforeEach, vi } from "vitest";
import { render, screen, waitFor, fireEvent } from "@testing-library/react";
import SignaturesSection from "@/components/shared/SignaturesSection";
import { api } from "@/lib/tauri";
import type { Account, SendAsAddress, SignatureAccountConfig, SignaturePreset } from "@/types/email";

const account = {
  id: "acct",
  email: "chris@example.com",
  display_name: "Chris",
} as unknown as Account;

const primaryAddr: SendAsAddress = {
  account_id: "acct",
  email: "chris@example.com",
  display_name: "Chris",
  signature_html: null,
  is_primary: true,
  identity_id: null,
};

const fullPreset: SignaturePreset = {
  id: 10,
  account_id: "acct",
  identity_id: null,
  name: "Full",
  html: "<p>Best,<br>Chris</p>",
  created_at: "2026-01-01",
  updated_at: "2026-01-01",
};

const shortPreset: SignaturePreset = {
  id: 11,
  account_id: "acct",
  identity_id: null,
  name: "Short",
  html: "<p>— Chris</p>",
  created_at: "2026-01-01",
  updated_at: "2026-01-01",
};

beforeEach(() => {
  vi.restoreAllMocks();
  vi.spyOn(api.accounts, "list").mockResolvedValue([account]);
  vi.spyOn(api.identities, "listSendAs").mockResolvedValue([primaryAddr]);
});

describe("SignaturesSection", () => {
  it("converts plain-text input to HTML and seeds new/reply defaults (leaving styled as None) on first preset", async () => {
    vi.spyOn(api.signatures, "list").mockResolvedValue({ presets: [], defaults: [] });
    const upsert = vi.spyOn(api.signatures, "upsert").mockResolvedValue(fullPreset);
    const setDefault = vi.spyOn(api.signatures, "setDefault").mockResolvedValue(undefined);

    render(<SignaturesSection />);
    await screen.findByText("Signatures");

    fireEvent.click(screen.getByRole("button", { name: /add/i }));
    fireEvent.change(screen.getByLabelText("Signature name"), { target: { value: "Full" } });
    fireEvent.change(screen.getByLabelText("Signature HTML or text"), {
      target: { value: "Best,\nChris" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() =>
      expect(upsert).toHaveBeenCalledWith({
        id: null,
        accountId: "acct",
        identityId: null,
        name: "Full",
        html: "<p>Best,<br>Chris</p>",
      }),
    );
    expect(setDefault).toHaveBeenCalledWith({
      accountId: "acct",
      identityId: 0,
      context: "new",
      signatureId: 10,
    });
    expect(setDefault).toHaveBeenCalledWith({
      accountId: "acct",
      identityId: 0,
      context: "reply",
      signatureId: 10,
    });
    expect(setDefault).toHaveBeenCalledWith({
      accountId: "acct",
      identityId: 0,
      context: "styled",
      signatureId: null,
    });
  });

  it("updates contextual defaults and deletes presets", async () => {
    const config: SignatureAccountConfig = {
      presets: [fullPreset, shortPreset],
      defaults: [
        { account_id: "acct", identity_id: 0, context: "new", signature_id: 10 },
        { account_id: "acct", identity_id: 0, context: "reply", signature_id: 11 },
        { account_id: "acct", identity_id: 0, context: "styled", signature_id: null },
      ],
    };
    vi.spyOn(api.signatures, "list").mockResolvedValue(config);
    const setDefault = vi.spyOn(api.signatures, "setDefault").mockResolvedValue(undefined);
    const del = vi.spyOn(api.signatures, "delete").mockResolvedValue(undefined);

    render(<SignaturesSection />);
    await screen.findByLabelText("Delete Short");

    const replySelect = screen.getByLabelText("Default signature for Replies & forwards") as HTMLSelectElement;
    expect(replySelect.value).toBe("11");

    fireEvent.change(replySelect, { target: { value: "__none__" } });
    await waitFor(() =>
      expect(setDefault).toHaveBeenCalledWith({
        accountId: "acct",
        identityId: 0,
        context: "reply",
        signatureId: null,
        inherit: false,
      }),
    );

    fireEvent.click(screen.getByLabelText("Delete Short"));
    await waitFor(() => expect(del).toHaveBeenCalledWith(11));
  });
});
