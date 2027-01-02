import { useState } from 'react';

import type { Job } from '../api.ts';
import { Entry, Page, Problem, Tabs } from '../components.tsx';
import { type Kept, count, dayAndTime, size } from '../format.ts';
import { useApp } from '../hooks.ts';
import { Archive, DriveArchive, OtherArchive } from '../parts/Archive.tsx';
import { Icon } from '../parts/Icons.tsx';
import { useKept } from '../parts/Kept.tsx';

/** Not one of the own backups. An id cannot look like this. */
const OTHER = '.';

/** Every copy that there is, to get files back from. `id` is the backup that is shown. */
export function Restore({ id }: { id: string | undefined }) {
  const { jobs } = useApp().settings.config;
  const job = jobs.find((job) => job.id === id) ?? (id === OTHER ? undefined : jobs[0]);
  const tabs = [
    ...jobs.map((job) => ({ href: `#restore/${job.id}`, title: job.name })),
    { href: `#restore/${OTHER}`, title: 'From another computer' },
  ];
  return (
    <Page
      title="Get files back"
      intro="Choose how far back you want to go. Sysel puts the files into a new folder, so nothing that you have now is replaced."
    >
      {jobs.length > 0 && (
        <Tabs label="Backups" tabs={tabs} current={`#restore/${job?.id ?? OTHER}`} />
      )}
      {job ? <CopiesOf key={job.id} job={job} /> : <OtherArchive />}
    </Page>
  );
}

function CopiesOf({ job }: { job: Job }) {
  const { copies, usage, drive, reload } = useKept();
  const [open, setOpen] = useState<string>();
  const found = copies(job);
  const where = ({ path, drive }: Kept) =>
    [
      path !== undefined && (job.google_drive === 'only' ? 'this PC' : job.destination),
      drive && 'Google Drive',
    ]
      .filter(Boolean)
      .join(' and ');
  return (
    <div className="stack">
      <Problem text={usage.error} />
      {job.google_drive && <Problem text={drive.error} />}
      {!found && !usage.error && !drive.error && <p className="muted">Looking for copies…</p>}
      {found?.length === 0 && (
        <p className="muted">
          There are no copies of {job.name} yet, or their disk is not connected.
        </p>
      )}
      {found && found.length > 0 && (
        <>
          <p className="muted">{count(found.length, 'copy', 'copies')}, newest first</p>
          <div className="panel entries">
            {found.map((copy) => {
              const { created, path, drive } = copy;
              const time = dayAndTime(new Date(created));
              const name = `${job.name}, ${time}`;
              return (
                <Entry
                  key={created}
                  icon={path === undefined ? 'cloud' : 'disk'}
                  tone="muted"
                  title={time}
                  text={
                    <>
                      <span className="muted">On {where(copy)}</span>{' '}
                      {copy.pinned && (
                        <span className="tag">
                          <Icon name="pin" />
                          Kept forever
                        </span>
                      )}
                    </>
                  }
                  end={size(copy.size)}
                  open={open === created}
                  onToggle={() => setOpen(open === created ? undefined : created)}
                >
                  {path !== undefined ? (
                    <Archive path={path} name={name} onChange={reload} />
                  ) : (
                    drive && <DriveArchive copy={drive} name={name} onChange={reload} />
                  )}
                </Entry>
              );
            })}
          </div>
        </>
      )}
    </div>
  );
}
