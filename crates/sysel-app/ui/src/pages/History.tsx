import { Fragment, useState } from 'react';

import { type RunRecord, api } from '../api.ts';
import { LinkButton, Notes, Page, Problem } from '../components.tsx';
import { count, dayAndTime, duration, result } from '../format.ts';
import { useApp, useLoad } from '../hooks.ts';
import { Archive, OtherArchive } from '../parts/Archive.tsx';

export function History() {
  const { settings, status } = useApp();
  const history = useLoad(api.history, status.working);
  const [open, setOpen] = useState<string>();
  const name = (id: string) => settings.config.jobs.find((job) => job.id === id)?.name ?? id;

  return (
    <Page title="History">
      <OtherArchive />
      <Problem text={history.error} />
      {history.value?.length === 0 && <p className="muted">Nothing has run yet.</p>}
      {history.value && history.value.length > 0 && (
        <table>
          <thead>
            <tr>
              <th>When</th>
              <th>Backup</th>
              <th>Result</th>
              <th className="number">Took</th>
            </tr>
          </thead>
          <tbody>
            {history.value.map((record) => {
              const key = `${record.job} ${record.started}`;
              const isOpen = key === open;
              return (
                <Fragment key={key}>
                  <tr>
                    <td>
                      <LinkButton
                        aria-expanded={isOpen}
                        onClick={() => setOpen(isOpen ? undefined : key)}
                      >
                        {dayAndTime(new Date(record.started))}
                      </LinkButton>
                    </td>
                    <td>{name(record.job)}</td>
                    <td className={record.result === 'failed' ? 'bad' : undefined}>
                      {result(record)}
                      {record.result === 'done' && record.skipped > 0 && (
                        <span className="muted">, {count(record.skipped, 'file')} unreadable</span>
                      )}
                    </td>
                    <td className="number">{duration(record)}</td>
                  </tr>
                  {isOpen && (
                    <tr className="details">
                      <td colSpan={4}>
                        <Details record={record} name={name(record.job)} />
                      </td>
                    </tr>
                  )}
                </Fragment>
              );
            })}
          </tbody>
        </table>
      )}
    </Page>
  );
}

function Details({ record, name }: { record: RunRecord; name: string }) {
  if (record.result !== 'done') {
    return (
      <div className="panel">
        {record.result === 'failed'
          ? 'Nothing was saved. Older backups were not touched.'
          : 'You stopped it, so nothing was saved. Older backups were not touched.'}
      </div>
    );
  }
  return (
    <div className="panel stack">
      <p>
        {count(record.files, 'file')} saved
        {record.databases > 0 && `, ${count(record.databases, 'database')} copied and tested`}.
      </p>
      <Notes title="Could not be read" notes={record.skipped_files} total={record.skipped} />
      <Notes title="Worth a look" notes={record.warnings} />
      {record.cleanup_error && (
        <Problem text={`Old backups could not be deleted. ${record.cleanup_error}`} />
      )}
      <Archive path={record.archive} name={name} />
    </div>
  );
}
