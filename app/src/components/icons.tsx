import type { ReactNode } from "react";

const paths: Record<string, ReactNode> = {
  add: <path d="M12 5v14M5 12h14" />,
  resume: <path d="M7 5l12 7-12 7z" />,
  stop: <rect x="6" y="6" width="12" height="12" rx="1.5" />,
  stopAll: <><rect x="4" y="6" width="7" height="12" rx="1" /><rect x="13" y="6" width="7" height="12" rx="1" /></>,
  delete: <path d="M5 7h14M9 7V5h6v2M7 7l1 12h8l1-12" />,
  options: <><circle cx="12" cy="12" r="3" /><path d="M12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.1 2.1M16.3 16.3l2.1 2.1M5.6 18.4l2.1-2.1M16.3 7.7l2.1-2.1" /></>,
  scheduler: <><circle cx="12" cy="12" r="8" /><path d="M12 7v5l3 2" /></>,
  startQueue: <><path d="M4 7h10M4 12h10M4 17h6" /><path d="M16 14l5 3-5 3z" /></>,
  stopQueue: <><path d="M4 7h10M4 12h10M4 17h6" /><rect x="16" y="14" width="5" height="5" /></>,
  grabber: <><circle cx="12" cy="12" r="8" /><path d="M4 12h16M12 4c3 3 3 13 0 16M12 4c-3 3-3 13 0 16" /></>,
  folder: <path d="M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2z" />,
  all: <path d="M12 4v11m0 0l-4-4m4 4l4-4M5 19h14" />,
  unfinished: <><circle cx="12" cy="12" r="8" /><path d="M12 8v4l2 2" /></>,
  finished: <><circle cx="12" cy="12" r="8" /><path d="M8.5 12.5l2.5 2.5 4.5-5" /></>,
  queue: <path d="M4 7h16M4 12h16M4 17h10" />,
  search: <><circle cx="11" cy="11" r="6" /><path d="M16 16l4 4" /></>,
  file: <path d="M7 3h7l4 4v14H7zM14 3v4h4" />,
};

export type IconName = keyof typeof paths;

export function Icon({ name, size = 18 }: { name: IconName; size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8"
      strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      {paths[name]}
    </svg>
  );
}

export function Logo({ size = 22 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 64 64" role="img" aria-label="Ferry">
      <rect width="64" height="64" rx="14" fill="rgb(var(--accent))" />
      <path d="M10 38h44l-6 10H16z" fill="rgb(var(--accent-fg))" />
      <path d="M32 12v18m0 0-8-8m8 8 8-8" stroke="rgb(var(--accent-fg))" strokeWidth="5" fill="none" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}
