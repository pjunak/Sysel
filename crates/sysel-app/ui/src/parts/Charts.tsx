// Pictures of numbers. Each says the same in words next to it.

import { useState } from 'react';

import type { Copy } from '../api.ts';
import { type DiskUse, count, day, dayAndTime, size, total } from '../format.ts';

/** More bars than this would be too thin to point at. */
const MOST_BARS = 40;

/** One bar for each copy that is still there, as high as it is large. */
export function Copies({ copies }: { copies: Copy[] }) {
  const [pointed, setPointed] = useState<Copy>();
  const newest = copies[0];
  const oldest = copies.at(-1);
  if (!newest || !oldest) return <p className="muted">No copies yet.</p>;
  const shown = copies.slice(0, MOST_BARS).toReversed();
  const largest = Math.max(...shown.map((copy) => copy.size), 1);
  const summary = `${count(copies.length, 'copy', 'copies')}, ${size(total(copies))} together`;
  const since = copies.length > 1 ? `, back to ${day(new Date(oldest.created))}` : '';
  return (
    <div>
      <div
        className="copies"
        role="img"
        aria-label={`Sizes of the copies: ${summary}`}
        onMouseLeave={() => setPointed(undefined)}
      >
        {shown.map((copy) => (
          <div key={copy.created} className="copy" onMouseEnter={() => setPointed(copy)}>
            <div style={{ height: `${Math.max(4, (copy.size / largest) * 100)}%` }} />
          </div>
        ))}
      </div>
      <p className="muted">
        {pointed
          ? `${dayAndTime(new Date(pointed.created))}: ${size(pointed.size)}${
              pointed.pinned ? ', never deleted' : ''
            }`
          : `${summary}${since}`}
      </p>
    </div>
  );
}

/** How full a disk is, and how much of that are backups. */
export function DiskSpace({ name, backups, disk }: DiskUse) {
  if (!disk) return <p className="muted path">{name} is not connected.</p>;
  const other = Math.max(0, disk.total - disk.free - backups);
  const share = (bytes: number) => `${(bytes / Math.max(1, disk.total)) * 100}%`;
  return (
    <div className="stack">
      <div className="row apart">
        <span className="strong path">{name}</span>
        <span>
          {size(disk.free)} free of {size(disk.total)}
        </span>
      </div>
      <div className="disk" aria-hidden="true">
        <div className="backups" style={{ width: share(backups) }} />
        <div className="other" style={{ width: share(other) }} />
      </div>
      <div className="row muted">
        <span className="key backups">Backups {size(backups)}</span>
        <span className="key other">Other files {size(other)}</span>
      </div>
    </div>
  );
}

/** What happens to the files, for someone who has not set up anything yet. */
export function HowItWorks() {
  const steps = [
    ['Read', 'Sysel reads a folder on this PC or on your server, every day.'],
    ['Lock and check', 'It encrypts the copy with your password and reads it back.'],
    ['Keep', 'It keeps copies of the last days, weeks and months, and deletes the rest.'],
  ];
  return (
    <ol className="steps">
      {steps.map(([title, text]) => (
        <li key={title} className="panel">
          <div className="strong">{title}</div>
          <div className="muted">{text}</div>
        </li>
      ))}
    </ol>
  );
}
