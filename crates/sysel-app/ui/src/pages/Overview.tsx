import { type Job, type RunRecord, type Usage, api } from '../api.ts';
import { Bar, Button, Page, Problem, Section } from '../components.tsx';
import { count, dayAndTime, lastDays, origin, size } from '../format.ts';
import { useAction, useApp, useLoad } from '../hooks.ts';
import { OtherArchive } from '../parts/Archive.tsx';
import { UpdateHint } from '../parts/Updates.tsx';

export function Overview() {
  return useApp().settings.config.jobs.length > 0 ? <Backups /> : <NoBackups />;
}

/** Before the first backup. Setting one up happens on a page of its own. */
function NoBackups() {
  return (
    <Page
      title="No backups set up yet"
      intro={
        <p className="intro muted">
          Once there is one, this page shows when it ran, whether it worked and how much it takes.
        </p>
      }
    >
      <UpdateHint />
      <div>
        <Button primary onClick={() => (location.hash = 'setup')}>
          Set up the first backup
        </Button>
      </div>
      <OtherArchive />
    </Page>
  );
}

function Backups() {
  const { settings, status } = useApp();
  // What is shown here changes when a backup starts or ends.
  const history = useLoad(api.history, status.working);
  const usage = useLoad(api.usage, status.working);
  const { error, run } = useAction();

  const actions = status.working ? (
    <Button onClick={() => run(api.stop)}>Stop</Button>
  ) : (
    status.ready && (
      <>
        {status.paused ? (
          <Button onClick={() => run(() => api.pause(false))}>Continue</Button>
        ) : (
          (status.canSkip || status.skipping) && (
            <Button onClick={() => run(() => api.skipToday(!status.skipping))}>
              {status.skipping ? 'Do not skip today' : 'Skip today'}
            </Button>
          )
        )}
        <Button primary onClick={() => run(() => api.runNow())}>
          Back up now
        </Button>
      </>
    )
  );

  return (
    <Page
      title={status.title}
      intro={
        <p className={status.mood === 'problem' ? 'intro bad path' : 'intro muted path'}>
          {status.detail}
        </p>
      }
      actions={actions}
    >
      {status.working && <Bar percent={status.percent} />}
      <Problem text={error} />
      <UpdateHint />
      <Section title="Backups">
        <div className="panel list">
          {settings.config.jobs.map((job) => (
            <JobRow
              key={job.id}
              job={job}
              last={history.value?.find((record) => record.job === job.id)}
              busy={status.working !== null}
            />
          ))}
        </div>
      </Section>
      <Section title="Last 14 days" actions={<a href="#history">See history</a>}>
        <Problem text={history.error} />
        <Days records={history.value ?? []} />
      </Section>
      <div className="row apart">
        <Space usage={usage.value ?? []} jobs={settings.config.jobs} />
        <a href="#settings">Change what is kept</a>
      </div>
    </Page>
  );
}

function JobRow(props: { job: Job; last: RunRecord | undefined; busy: boolean }) {
  const { config } = useApp().settings;
  const { job, last } = props;
  return (
    <div className="row">
      <div className="grow">
        <div className="strong">{job.name}</div>
        <div className="muted path">
          {origin(job, config)} to {job.destination}
        </div>
      </div>
      <div>
        {last && dayAndTime(new Date(last.finished))}
        {last?.result === 'done' && `, ${size(last.size)}`}
      </div>
      <Outcome last={last} />
      <Button
        disabled={props.busy}
        aria-label={`Back up ${job.name} now`}
        onClick={() => void api.runNow(job.id)}
      >
        Back up
      </Button>
    </div>
  );
}

function Outcome({ last }: { last: RunRecord | undefined }) {
  switch (last?.result) {
    case 'done':
      return last.skipped > 0 ? (
        <a href="#history">{count(last.skipped, 'file')} unreadable</a>
      ) : (
        <span className="good">✓ Checked</span>
      );
    case 'failed':
      return <span className="bad">Failed</span>;
    case 'stopped':
      return <span className="muted">Stopped</span>;
    default:
      return <span className="muted">Not yet</span>;
  }
}

function Days({ records }: { records: RunRecord[] }) {
  return (
    <>
      <div className="days">
        {lastDays(records, 14).map((day) => (
          <div key={day.date.getTime()} role="img" aria-label={day.label} title={day.label}>
            <div className={`day ${day.state}`}>{day.state === 'failed' && '!'}</div>
            {day.date.getDate()}
          </div>
        ))}
      </div>
      <p className="muted">
        Filled: backed up. Outlined: nothing ran. Exclamation mark: a backup failed.
      </p>
    </>
  );
}

/** Used and free space for each disk that holds backups. */
function Space({ usage, jobs }: { usage: Usage[]; jobs: Job[] }) {
  const disks = new Map<string, { bytes: number; free: number | null }>();
  for (const { job, bytes, free } of usage) {
    const folder = jobs.find((other) => other.id === job)?.destination ?? '';
    const name = /^[a-z]:/i.exec(folder)?.[0].toUpperCase() ?? folder;
    disks.set(name, { bytes: (disks.get(name)?.bytes ?? 0) + bytes, free });
  }
  return (
    <div>
      {[...disks].map(([name, { bytes, free }]) => (
        <p key={name}>
          {free === null
            ? `${name} is not connected`
            : `Backups use ${size(bytes)} on ${name}, with ${size(free)} free`}
        </p>
      ))}
    </div>
  );
}
