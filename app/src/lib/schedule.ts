/** Queue schedule, stored as JSON in `queue.schedule` (enforced by the app layer). */
export interface Schedule {
  enabled: boolean;
  start: string; // "HH:MM"
  stop: string | null; // "HH:MM" or null = run until done
  days: number[]; // 0 = Sunday ... 6 = Saturday
}

export const EVERY_DAY = [0, 1, 2, 3, 4, 5, 6];
export const DEFAULT_SCHEDULE: Schedule = { enabled: false, start: "23:00", stop: null, days: EVERY_DAY };

const HHMM = /^([01]\d|2[0-3]):[0-5]\d$/;

export function parseSchedule(json: string | null | undefined): Schedule {
  if (!json) return { ...DEFAULT_SCHEDULE };
  try {
    const o = JSON.parse(json) as Partial<Schedule>;
    const days = Array.isArray(o.days) ? [...new Set(o.days.filter((d) => Number.isInteger(d) && d >= 0 && d <= 6))].sort() : EVERY_DAY;
    return {
      enabled: o.enabled === true,
      start: typeof o.start === "string" && HHMM.test(o.start) ? o.start : DEFAULT_SCHEDULE.start,
      stop: typeof o.stop === "string" && HHMM.test(o.stop) ? o.stop : null,
      days,
    };
  } catch {
    return { ...DEFAULT_SCHEDULE };
  }
}

export function serializeSchedule(s: Schedule): string {
  return JSON.stringify({ enabled: s.enabled, start: s.start, stop: s.stop, days: [...s.days].sort() });
}

export function validateSchedule(s: Schedule): string | null {
  if (!HHMM.test(s.start)) return "start";
  if (s.stop != null && !HHMM.test(s.stop)) return "stop";
  if (s.enabled && s.days.length === 0) return "days";
  return null;
}

export const AFTER_FINISH = ["none", "exit", "sleep", "shutdown"] as const;
