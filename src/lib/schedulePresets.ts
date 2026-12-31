import { getNextMonday, getTomorrowMorning } from "@/lib/snoozePresets";

export interface SchedulePreset {
  key: "tomorrow" | "next-week";
  label: string;
  date: Date;
}

/**
 * `getNextMonday` always means the FOLLOWING Monday, so the label is "Next week" with the date
 * shown. Icons stay with the caller so this module is React-free.
 */
export function buildSchedulePresets(): SchedulePreset[] {
  const tomorrow = getTomorrowMorning();
  const nextWeek = getNextMonday();

  const presets: SchedulePreset[] = [
    { key: "tomorrow", label: "Tomorrow morning", date: tomorrow },
  ];

  // On a Sunday, next Monday IS tomorrow — offering both is two rows and one
  // outcome, so drop the duplicate rather than ask the user to spot it.
  if (nextWeek.getTime() !== tomorrow.getTime()) {
    presets.push({ key: "next-week", label: "Next week", date: nextWeek });
  }

  return presets;
}
