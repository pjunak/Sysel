// Line icons, drawn for this window. They take the colour of the text around them.

/** What each one shows, on a square of 24. */
const DRAWINGS = {
  home: 'M4 11.5 12 5l8 6.5V19a1 1 0 0 1-1 1h-4v-5H9v5H5a1 1 0 0 1-1-1z',
  restore: 'M4 5v5h5M4.6 10a8 8 0 1 1-.6 4',
  history: 'M12 4a8 8 0 1 1 0 16 8 8 0 0 1 0-16zM12 8v4.3l3 1.8',
  backups: 'M4 5h16v4H4zM5.5 9v10h13V9M10 13h4',
  server: 'M5 5h14v6H5zM5 13h14v6H5zM8 8h.01M8 16h.01',
  settings:
    'M4 7.5h8.5M17.5 7.5H20M4 16.5h2.5M11.5 16.5H20M15 5a2.5 2.5 0 1 1 0 5 2.5 2.5 0 0 1 0-5zM9 14a2.5 2.5 0 1 1 0 5 2.5 2.5 0 0 1 0-5z',
  folder:
    'M4 7a1 1 0 0 1 1-1h4.5l2 2H19a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1z',
  disk: 'M6.5 6h11L21 13v5H3v-5zM3 13h18M17 15.5h.01',
  cloud: 'M7.5 18a4 4 0 0 1-.6-7.95A5.5 5.5 0 0 1 17.6 11a3.5 3.5 0 0 1-.6 7z',
  pc: 'M4 5h16v11H4zM9 20h6M12 16v4',
  lock: 'M6 11h12v8.5H6zM8.5 11V8a3.5 3.5 0 0 1 7 0v3',
  unlocked: 'M6 11h12v8.5H6zM8.5 11V7.5a3.5 3.5 0 0 1 6.8-1.2',
  check: 'M5 12.5 9.5 17 19 7.5',
  alert: 'M12 4.5 21 19.5H3zM12 10.5v4M12 17h.01',
  stopped: 'M7 12h10',
  clock: 'M12 4a8 8 0 1 1 0 16 8 8 0 0 1 0-16zM12 8v4.3l3 1.8',
  pin: 'M7 4.5h10v15l-5-3.5-5 3.5z',
  arrow: 'M5 12h14M13 6l6 6-6 6',
  more: 'm6 9.5 6 6 6-6',
  update: 'M12 4v11M7 10.5l5 5 5-5M5 20h14',
  copies: 'M8 8h11v11H8zM5 15V5h10',
  skipped: 'M4 4l16 16M12 4a8 8 0 1 1 0 16 8 8 0 0 1 0-16z',
} as const;

export type IconName = keyof typeof DRAWINGS;

/** A picture next to words that say the same. Screen readers skip it. */
export function Icon({ name }: { name: IconName }) {
  return (
    <svg className="icon" viewBox="0 0 24 24" aria-hidden="true">
      <path d={DRAWINGS[name]} />
    </svg>
  );
}
