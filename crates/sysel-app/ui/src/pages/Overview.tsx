import { type Copy, type Job, type RunRecord, type Transfer, api } from '../api.ts';
import { Bar, Button, NotEncrypted, Page, Problem, Section } from '../components.tsx';
import { count, dayAndTime, disks, lastDays, origin, savedTo, size } from '../format.ts';
import { useAction, useApp, useLoad } from '../hooks.ts';
import { OtherArchive } from '../parts/Archive.tsx';
import { Copies, DiskSpace, HowItWorks } from '../parts/Charts.tsx';
import { DriveSpace, useDrive } from '../parts/Google.tsx';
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
      <HowItWorks />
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
  const { settings, status, unlock } = useApp();
  // What is shown here changes when a backup starts or ends.
  const history = useLoad(api.history, status.working);
  const usage = useLoad(api.usage, status.working);
  const drive = useDrive(settings.config.jobs.some((job) => job.google_drive));
  const space = disks(usage.value ?? [], settings.config.jobs);
  const { error, run } = useAction();
  const copies = ({ id, google_drive }: Job): Copy[] | undefined =>
    google_drive === 'only'
      ? drive.value?.copies
          .filter((copy) => copy.job === id && copy.own)
          .map((copy) => ({ ...copy, encrypted: true }))
      : usage.value?.find((usage) => usage.job === id)?.copies;

  const pause = async (paused: boolean) => (await unlock()) && api.pause(paused);
  const skip = async (skip: boolean) => (await unlock()) && api.skipToday(skip);
  const actions = status.working ? (
    <Button onClick={() => run(api.stop)}>Stop</Button>
  ) : (
    status.ready && (
      <>
        {status.paused ? (
          <Button onClick={() => run(() => pause(false))}>Continue</Button>
        ) : (
          (status.canSkip || status.skipping) && (
            <Button onClick={() => run(() => skip(!status.skipping))}>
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
              copies={copies(job)}
              transfer={status.transfers.find((transfer) => transfer.job === job.id)}
              busy={status.working !== null}
            />
          ))}
        </div>
      </Section>
      <Section title="Last 14 days" actions={<a href="#history">See history</a>}>
        <Problem text={history.error} />
        <Days records={history.value ?? []} />
      </Section>
      <Section title="Disk space" actions={<a href="#settings">Change what is kept</a>}>
        <Problem text={usage.error} />
        <Problem text={drive.error} />
        {(space.length > 0 || drive.value) && (
          <div className="panel list">
            {space.map((disk) => (
              <DiskSpace key={disk.name} {...disk} />
            ))}
            {drive.value && <DriveSpace drive={drive.value} />}
          </div>
        )}
      </Section>
    </Page>
  );
}

function JobRow(props: {
  job: Job;
  last: RunRecord | undefined;
  copies: Copy[] | undefined;
  transfer: Transfer | undefined;
  busy: boolean;
}) {
  const { config } = useApp().settings;
  const { job, last, copies } = props;
  // Turning encryption on does not change what was saved before.
  const readable = copies?.filter((copy) => !copy.encrypted).length ?? 0;
  return (
    <div className="stack">
      <div className="row">
        <div className="grow">
          <div>
            <span className="strong">{job.name}</span> {!job.encrypt && <NotEncrypted />}
          </div>
          <div className="muted path">
            {origin(job, config)} to {savedTo(job)}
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
      {copies && <Copies copies={copies} />}
      {props.transfer && <Upload transfer={props.transfer} busy={props.busy} />}
      {job.encrypt && readable > 0 && (
        <p className="bad">
          {count(readable, 'older copy is', 'older copies are')} not encrypted.{' '}
          {readable === 1 ? 'It goes' : 'They go'} away with time, or delete{' '}
          {readable === 1 ? 'it' : 'them'} in the folder yourself.
        </p>
      )}
    </div>
  );
}

/** Whether the newest backup has reached Google Drive. */
function Upload({ transfer, busy }: { transfer: Transfer; busy: boolean }) {
  const { job, state, problem } = transfer;
  if (state === 'done') {
    return (
      <div>
        <p className="good">✓ The newest backup is on Google Drive</p>
        <Problem text={problem ?? undefined} />
      </div>
    );
  }
  const words = {
    waiting: 'The newest backup is not on Google Drive yet.',
    stopped: 'You stopped the upload to Google Drive.',
    failed: `Not on Google Drive. ${problem}`,
  }[state];
  return (
    <div className="row apart">
      <p className={state === 'failed' ? 'grow bad path' : 'grow muted'}>{words}</p>
      {!busy && <Button onClick={() => void api.sendNow(job)}>Upload now</Button>}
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
