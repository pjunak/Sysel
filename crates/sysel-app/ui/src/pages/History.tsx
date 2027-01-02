import { useState } from 'react';

import { type RunRecord, api } from '../api.ts';
import { Entry, Notes, Page, Problem } from '../components.tsx';
import { count, dayAndTime, duration, result } from '../format.ts';
import { useApp, useLoad } from '../hooks.ts';
import { Archive } from '../parts/Archive.tsx';
import type { IconName } from '../parts/Icons.tsx';

const ICONS: Record<RunRecord['result'], [IconName, 'good' | 'bad' | 'muted']> = {
  done: ['check', 'good'],
  failed: ['alert', 'bad'],
  stopped: ['stopped', 'muted'],
};

/** Everything that ran. `shown` is the run that is open at first, see `keyOf`. */
export function History({ shown }: { shown: string }) {
  const { settings, status } = useApp();
  const history = useLoad(api.history, status.working);
  const [open, setOpen] = useState(shown);
  const name = (id: string) => settings.config.jobs.find((job) => job.id === id)?.name ?? id;

  return (
    <Page title="History" intro="Every backup that ran, and what it could not read.">
      <Problem text={history.error} />
      {history.value?.length === 0 && (
        <p className="muted">Nothing has run yet. The first backup will show up here.</p>
      )}
      {history.value && history.value.length > 0 && (
        <div className="panel entries">
          {history.value.map((record) => {
            const key = keyOf(record);
            const [icon, tone] = ICONS[record.result];
            return (
              <Entry
                key={key}
                icon={icon}
                tone={tone}
                title={dayAndTime(new Date(record.started))}
                text={
                  <>
                    {name(record.job)}{' '}
                    <span className={record.result === 'failed' ? 'bad' : 'muted'}>
                      {result(record)}
                      {record.result === 'done' &&
                        record.skipped > 0 &&
                        `, ${count(record.skipped, 'file')} unreadable`}
                    </span>
                  </>
                }
                end={duration(record)}
                open={key === open}
                onToggle={() => setOpen(key === open ? '' : key)}
              >
                <Details record={record} name={name(record.job)} />
              </Entry>
            );
          })}
        </div>
      )}
    </Page>
  );
}

function keyOf({ job, started }: RunRecord): string {
  return `${job}/${started}`;
}

function Details({ record, name }: { record: RunRecord; name: string }) {
  if (record.result !== 'done') {
    return (
      <p>
        {record.result === 'stopped' && 'You stopped it. '}
        Nothing was saved. Older backups were not touched.
      </p>
    );
  }
  return (
    <>
      <p>
        {count(record.files, 'file')} saved
        {record.databases > 0 && `, ${count(record.databases, 'database')} copied and tested`}.
      </p>
      <Notes title="Could not be read" notes={record.skipped_files} total={record.skipped} />
      <Notes title="Worth a look" notes={record.warnings} />
      {record.cleanup_error && (
        <Problem text={`Old backups could not be deleted. ${record.cleanup_error}`} />
      )}
      <Archive
        path={record.archive}
        name={`${name}, ${dayAndTime(new Date(record.started))}`}
      />
    </>
  );
}
