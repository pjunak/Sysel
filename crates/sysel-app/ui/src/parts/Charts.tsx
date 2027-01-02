// Pictures of numbers. Each says the same in words next to it.

import type { RunRecord } from '../api.ts';
import {
  type DiskUse,
  type Kept,
  byAge,
  count,
  dayAndTime,
  daysInWords,
  lastDays,
  size,
  total,
} from '../format.ts';
import { Icon, type IconName } from './Icons.tsx';

/** One grain for each copy that there is, like the store of a sysel. */
export function Copies({ job, copies }: { job: string; copies: Kept[] }) {
  if (copies.length === 0) return <p className="muted">No copies yet.</p>;
  return (
    <div className="stack tight">
      <div className="grains" aria-hidden="true">
        {byAge(copies).map((group) => (
          <div key={group.title}>
            <div>
              {group.copies.map((copy) => (
                // The button next to it leads to the same list, so Tab skips these.
                <a
                  key={copy.created}
                  className={copy.pinned ? 'grain pinned' : 'grain'}
                  href={`#restore/${job}`}
                  tabIndex={-1}
                  title={`${dayAndTime(new Date(copy.created))}, ${size(copy.size)}${
                    copy.pinned ? ', kept forever' : ''
                  }`}
                />
              ))}
            </div>
            <span className="small">{group.title}</span>
          </div>
        ))}
      </div>
      <p className="muted">
        {count(copies.length, 'copy', 'copies')} to go back to, {size(total(copies))} together
      </p>
    </div>
  );
}

const MARKS: Record<'saved' | 'failed', IconName> = { saved: 'check', failed: 'alert' };

/** How the last two weeks went. */
export function Days({ records }: { records: RunRecord[] }) {
  const days = lastDays(records, 14);
  return (
    <>
      <div className="days" aria-hidden="true">
        {days.map(({ date, state, label }) => (
          <div key={date.getTime()} title={label}>
            <div className={`day ${state}`}>{state !== 'nothing' && <Icon name={MARKS[state]} />}</div>
            {date.toLocaleDateString('en-GB', { weekday: 'short' })}
            <br />
            {date.getDate()}
          </div>
        ))}
      </div>
      <p className="muted">{daysInWords(days)}</p>
    </>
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
  const steps: [IconName, string, string][] = [
    ['folder', 'It reads your files', 'From a folder on this PC or on your server, every day.'],
    ['lock', 'It locks the copy', 'With your password, so that nobody else can open it.'],
    ['check', 'It checks the copy', 'By reading it back. What could not be read is listed.'],
    ['copies', 'It keeps older copies', 'Of the last days, weeks and months, to go back to.'],
  ];
  return (
    <ul className="steps">
      {steps.map(([icon, title, text]) => (
        <li key={title}>
          <Icon name={icon} />
          <h3>{title}</h3>
          <p className="muted">{text}</p>
        </li>
      ))}
    </ul>
  );
}
