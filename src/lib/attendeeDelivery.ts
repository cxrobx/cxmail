import {
  AlertTriangle,
  CheckCircle2,
  HelpCircle,
  MailCheck,
  type LucideIcon,
} from "lucide-react";
import type { AttendeeDelivery, AttendeeDeliveryState } from "@/types/email";

/**
 * Presentation only; states come from Rust (`db::invite_notifications::derive`) and must never be
 * inferred here (gotcha #36).
 * The wording is load-bearing: `sent` means Google accepted the request, not receipt (don't call
 * it "received"); only `responded` proves receipt.
 * Pinned by `attendeeDelivery.test.ts`.
 */
export interface DeliveryPresentation {
  Icon: LucideIcon;
  className: string;
  /** Terse right-aligned status shown in the guest row. */
  summary: string;
  /** Full explanation, used as the row tooltip and screen-reader text. */
  label: string;
}

export const DELIVERY_PRESENTATION: Record<
  AttendeeDeliveryState,
  DeliveryPresentation
> = {
  responded: {
    Icon: CheckCircle2,
    className: "text-success",
    summary: "replied",
    label: "Replied — they definitely received the invitation",
  },
  sent: {
    Icon: MailCheck,
    className: "text-content-secondary",
    summary: "invite sent",
    label:
      "Invite sent, no reply yet — Google accepted the send, which is not a delivery receipt",
  },
  unsent: {
    Icon: AlertTriangle,
    className: "text-warning",
    summary: "not notified",
    label: "Never notified — this person has not been sent an invitation",
  },
  unknown: {
    Icon: HelpCircle,
    className: "text-content-secondary opacity-60",
    summary: "no record",
    label:
      "No record — created or changed outside CXMail, so we cannot tell either way",
  },
};

/**
 * Returns null for `needsAction`: it is stamped on every attendee at attach time, so showing it is
 * the false signal this replaces.
 */
export function responseDetail(attendee: AttendeeDelivery): string | null {
  switch (attendee.response_status?.toLowerCase()) {
    case "accepted":
      return "accepted";
    case "declined":
      return "declined";
    case "tentative":
      return "maybe";
    default:
      return null;
  }
}

/** How many guests we have positive reason to believe were never told. */
export function countUnsent(attendees: AttendeeDelivery[]): number {
  return attendees.filter((attendee) => attendee.state === "unsent").length;
}
