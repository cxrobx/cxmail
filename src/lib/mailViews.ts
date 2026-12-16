import {
  BellRing,
  CalendarDays,
  Clock,
  ListChecks,
  Megaphone,
  Send,
} from "lucide-react";

export const mailViews = [
  {
    id: "view-snoozed",
    label: "Snoozed",
    view: "snoozed",
    icon: Clock,
    keywords: "sleeping wake",
  },
  {
    id: "view-needs-you",
    label: "Needs You",
    view: "needs_you",
    icon: ListChecks,
    keywords: "briefing waiting promises decisions priority",
  },
  {
    id: "view-scheduled",
    label: "Outbox",
    view: "scheduled",
    icon: Send,
    keywords: "scheduled send later history undo outgoing",
  },
  {
    id: "view-followups",
    label: "Follow-ups",
    view: "followups",
    icon: BellRing,
    keywords: "followup reminders",
  },
  {
    id: "view-calendar",
    label: "Calendar",
    view: "calendar",
    icon: CalendarDays,
    keywords: "events meetings",
  },
  {
    id: "view-campaigns",
    label: "Campaigns",
    view: "campaigns",
    icon: Megaphone,
    keywords: "sequences approvals results",
  },
] as const;
