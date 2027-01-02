import { useState } from 'react';

import { type Job, type Sizes, api } from '../api.ts';
import { Button, Encryption, Facts, Page, Problem, SizeTable } from '../components.tsx';
import { capital, keeps, rhythm, savedTo } from '../format.ts';
import { useAction, useApp } from '../hooks.ts';
import { From, To } from '../parts/Way.tsx';

/** What is backed up, from where, to where and how. */
export function Backups() {
  const { jobs } = useApp().settings.config;
  const empty = jobs.length === 0;
  return (
    <Page
      title="Backups"
      intro="What Sysel copies, where it puts the copies and how long it keeps them."
      actions={
        // The first one comes with a guide.
        <Button primary onClick={() => (location.hash = empty ? 'setup' : 'edit')}>
          {empty ? 'Set up the first backup' : 'Add a backup'}
        </Button>
      }
    >
      {empty && <p className="muted">There are none yet.</p>}
      {jobs.map((job) => (
        <JobPanel key={job.id} job={job} />
      ))}
    </Page>
  );
}

function JobPanel({ job }: { job: Job }) {
  const { settings, reload, say } = useApp();
  const [sizes, setSizes] = useState<Sizes>();
  const [removing, setRemoving] = useState(false);
  const { busy, error, run } = useAction();
  const { exclude } = job.source;

  const remove = () =>
    run(async () => {
      await api.removeJob(job.id);
      say(`${job.name} removed`);
      await reload();
    });

  return (
    <section className="panel stack" aria-label={job.name}>
      <div className="row apart top">
        <div className="row grow">
          <h2 className="path">{job.name}</h2>
          <Encryption encrypted={job.encrypt} />
        </div>
        <div className="row">
          <Button
            aria-label={`Edit ${job.name}`}
            onClick={() => (location.hash = `edit/${job.id}`)}
          >
            Edit
          </Button>
          <Button aria-label={`Remove ${job.name}`} onClick={() => setRemoving(true)}>
            Remove
          </Button>
        </div>
      </div>
      {removing && (
        <div className="quiet stack" role="alert">
          <p>
            Sysel stops backing up {job.name}. The copies that there are stay in{' '}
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
      <Facts
        facts={{
          From: <From job={job} />,
          To: (
            <div className="row">
              <To job={job} />
            </div>
          ),
          Runs: capital(rhythm(job.schedule ?? settings.config.schedule)),
          Keeps: capital(keeps(job.retention ?? settings.config.retention)),
          'Left out': exclude.length > 0 && exclude.join(', '),
        }}
      />
      {sizes ? (
        <SizeTable sizes={sizes} />
      ) : (
        <div>
          <Button
            disabled={busy}
            onClick={() => run(async () => setSizes(await api.measure(job.source)))}
          >
            {busy ? 'Adding up the sizes…' : 'Show what takes the space'}
          </Button>
        </div>
      )}
      <Problem text={error} />
    </section>
  );
}
