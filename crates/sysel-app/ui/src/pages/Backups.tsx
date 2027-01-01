import { useState } from 'react';

import { type Job, type Sizes, api } from '../api.ts';
import { Button, NotEncrypted, Page, Problem, SizeTable } from '../components.tsx';
import { keeps, origin, rhythm, savedTo } from '../format.ts';
import { useAction, useApp } from '../hooks.ts';
import { Rules } from '../parts/Rules.tsx';

/** What is backed up, from where, to where and how. */
export function Backups() {
  const { jobs } = useApp().settings.config;
  // The first one comes with a guide.
  const add = () => (location.hash = jobs.length > 0 ? 'edit' : 'setup');
  return (
    <Page
      title="Backups"
      actions={
        <Button primary onClick={add}>
          Add a backup
        </Button>
      }
    >
      {jobs.length === 0 && <p className="muted">No backups set up yet.</p>}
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
  const [changing, setChanging] = useState(false);
  const { busy, error, run } = useAction();

  const change = (part: Partial<Job>) =>
    run(async () => {
      await api.saveJob({ ...job, ...part }, false);
      await reload();
    });
  const remove = () =>
    run(async () => {
      await api.removeJob(job.id);
      await reload();
    });

  return (
    <section className="panel stack" aria-label={job.name}>
      <div className="row apart">
        <div className="grow">
          <h2>
            {job.name} {!job.encrypt && <NotEncrypted />}
          </h2>
          <p className="muted path">
            From {origin(job, settings.config)}. Saved to {savedTo(job)}.
            {job.encrypt && ' Encrypted.'}
          </p>
        </div>
        <Button onClick={() => (location.hash = `edit/${job.id}`)}>Edit</Button>
        <Button onClick={() => setRemoving(true)}>Remove</Button>
      </div>
      {removing && (
        <div className="quiet stack" role="alert">
          <p>
            Sysel stops backing up {job.name}. The backups that already exist stay in{' '}
            <span className="path">{savedTo(job)}</span>.
          </p>
          <div className="row">
            <Button primary disabled={busy} onClick={remove}>
              Remove from the list
            </Button>
            <Button onClick={() => setRemoving(false)}>Keep it</Button>
          </div>
        </div>
      )}
      <div className="row">
        <div className="grow">
          <p>
            <span className="muted">Runs</span> {rhythm(job.schedule ?? settings.config.schedule)}
          </p>
          <p>
            <span className="muted">Keeps</span> {keeps(job.retention ?? settings.config.retention)}
          </p>
        </div>
        <Button aria-expanded={changing} onClick={() => setChanging(!changing)}>
          {changing ? 'Done' : 'Change'}
        </Button>
      </div>
      {changing && (
        <div className="quiet stack wide">
          <Rules job={job} onChange={change} />
          <p className="muted">
            Changes are saved at once. Copies that are no longer kept go after the next backup.
          </p>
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
