import { useState } from 'react';

import { type Job, type Sizes, api } from '../api.ts';
import { Button, Page, Problem } from '../components.tsx';
import { count, origin, size } from '../format.ts';
import { useAction, useApp } from '../hooks.ts';

/** What to back up. */
export function Backups() {
  const { jobs } = useApp().settings.config;
  return (
    <Page
      title="What to back up"
      actions={
        <Button primary onClick={() => (location.hash = 'edit')}>
          Add a backup
        </Button>
      }
    >
      {jobs.length === 0 && <p className="muted">Nothing is backed up yet.</p>}
      {jobs.map((job) => (
        <JobPanel key={job.id} job={job} />
      ))}
    </Page>
  );
}

function JobPanel({ job }: { job: Job }) {
  const { settings, reload } = useApp();
  const [sizes, setSizes] = useState<Sizes>();
  const [removing, setRemoving] = useState(false);
  const { busy, error, run } = useAction();

  const remove = () =>
    run(async () => {
      await api.removeJob(job.id);
      await reload();
    });

  return (
    <section className="panel stack" aria-label={job.name}>
      <div className="row apart">
        <div className="grow">
          <h2>{job.name}</h2>
          <p className="muted path">
            From {origin(job, settings.config)}. Saved to {job.destination}.{' '}
            {job.encrypt ? 'Encrypted.' : 'Not encrypted.'}
          </p>
        </div>
        <Button onClick={() => (location.hash = `edit/${job.id}`)}>Edit</Button>
        <Button onClick={() => setRemoving(true)}>Remove</Button>
      </div>
      {removing && (
        <div className="quiet stack" role="alert">
          <p>
            Sysel stops backing up {job.name}. The backups that already exist stay in{' '}
            <span className="path">{job.destination}</span>.
          </p>
          <div className="row">
            <Button primary disabled={busy} onClick={remove}>
              Remove from the list
            </Button>
            <Button onClick={() => setRemoving(false)}>Keep it</Button>
          </div>
        </div>
      )}
      {job.source.exclude.length > 0 && (
        <p className="path">
          <span className="muted">Left out:</span> {job.source.exclude.join(', ')}
        </p>
      )}
      {sizes ? (
        <SizeTable sizes={sizes} />
      ) : (
        <div>
          <Button
            disabled={busy}
            onClick={() => run(async () => setSizes(await api.measure(job.source)))}
          >
            {busy ? 'Adding up the sizes…' : 'Show folder sizes'}
          </Button>
        </div>
      )}
      <Problem text={error} />
    </section>
  );
}

export function SizeTable({ sizes }: { sizes: Sizes }) {
  const loose = sizes.bytes - sizes.folders.reduce((sum, folder) => sum + folder.bytes, 0);
  const folders = sizes.folders.toSorted((a, b) => b.bytes - a.bytes);
  return (
    <>
      <table>
        <thead>
          <tr>
            <th>Folder</th>
            <th className="number">Files</th>
            <th className="number">Size</th>
          </tr>
        </thead>
        <tbody>
          {folders.map((folder) => (
            <tr key={folder.name}>
              <td>{folder.name}</td>
              <td className="number">{folder.files.toLocaleString('en')}</td>
              <td className="number">{size(folder.bytes)}</td>
            </tr>
          ))}
          {loose > 0 && (
            <tr>
              <td className="muted">Files next to the folders</td>
              <td />
              <td className="number">{size(loose)}</td>
            </tr>
          )}
          <tr className="strong">
            <td>Together</td>
            <td className="number">{sizes.files.toLocaleString('en')}</td>
            <td className="number">{size(sizes.bytes)}</td>
          </tr>
        </tbody>
      </table>
      {sizes.unreadable > 0 && (
        <p className="bad">
          {count(sizes.unreadable, 'folder')} could not be opened, so the real size is larger.
        </p>
      )}
      <p className="muted">Before compression. New folders are included automatically.</p>
    </>
  );
}
