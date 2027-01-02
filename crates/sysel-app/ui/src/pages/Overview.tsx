import { type ReactNode, useState } from 'react';

import { type Job, type RunRecord, type Transfer, api } from '../api.ts';
import {
  Bar,
  Button,
  Encryption,
  Labelled,
  Problem,
  Section,
  Warning,
} from '../components.tsx';
import { type Kept, count, dayAndTime, disks, size } from '../format.ts';
import { useAction, useApp, useLoad } from '../hooks.ts';
import { Copies, Days, DiskSpace, HowItWorks } from '../parts/Charts.tsx';
import { DriveSpace } from '../parts/Google.tsx';
import { useKept } from '../parts/Kept.tsx';
import { Scene } from '../parts/Scene.tsx';
import { Way } from '../parts/Way.tsx';

/** How the backups are doing. */
export function Overview() {
  return useApp().settings.config.jobs.length > 0 ? <Backups /> : <NoBackups />;
}

/** The state of the app in large letters, with the sysel next to it. */
function State(props: { copies: number; title: string; detail: string; children?: ReactNode }) {
  const { mood } = useApp().status;
  return (
    <section className={`state ${mood}`} aria-label="Now">
      <Scene mood={mood} copies={props.copies} />
      <div>
        <h1>{props.title}</h1>
        <p>{props.detail}</p>
      </div>
      {props.children}
    </section>
  );
}

/** Before the first backup. Setting one up happens on a page of its own. */
function NoBackups() {
  return (
    <>
      <State
        copies={0}
        title="Nothing is backed up yet"
        detail="Choose a folder and a place for the copies. Sysel does the rest, every day."
      >
        <div className="row">
          <Button primary onClick={() => (location.hash = 'setup')}>
            Set up the first backup
          </Button>
          <Button onClick={() => (location.hash = 'restore')}>Open an old backup</Button>
        </div>
      </State>
      <Section title="What Sysel does">
        <HowItWorks />
      </Section>
    </>
  );
}

function Backups() {
  const { settings, status, unlock } = useApp();
  const { jobs } = settings.config;
  // What is shown here changes when a backup starts or ends.
  const history = useLoad(api.history, status.working);
  const { copies, usage, drive } = useKept();
  const space = disks(usage.value ?? [], jobs);
  const { error, run } = useAction();
  const several = jobs.length > 1;
  const all = jobs.reduce((sum, job) => sum + (copies(job)?.length ?? 0), 0);

  const pause = async (paused: boolean) => (await unlock()) && api.pause(paused);
  const skip = async (skip: boolean) => (await unlock()) && api.skipToday(skip);

  return (
    <>
      <State title={status.title} detail={status.detail} copies={all}>
        {status.working ? (
          <>
            <Bar percent={status.percent} />
            <div className="row">
              <Button onClick={() => run(api.stop)}>Stop</Button>
            </div>
          </>
        ) : (
          status.ready && (
            <div className="row">
              <Button primary onClick={() => run(() => api.runNow())}>
                {several ? 'Back up everything now' : 'Back up now'}
              </Button>
              {status.paused ? (
                <Button onClick={() => run(() => pause(false))}>Continue</Button>
              ) : (
                <>
                  {(status.canSkip || status.skipping) && (
                    <Button onClick={() => run(() => skip(!status.skipping))}>
                      {status.skipping ? 'Do not skip today' : 'Skip today'}
                    </Button>
                  )}
                  <Button onClick={() => run(() => pause(true))}>Pause</Button>
                </>
              )}
            </div>
          )
        )}
      </State>
      <Problem text={error} />
      <Section title={several ? 'Your backups' : 'Your backup'}>
        {jobs.map((job) => (
          <JobCard
            key={job.id}
            job={job}
            last={history.value?.find((record) => record.job === job.id)}
            copies={copies(job)}
            transfer={status.transfers.find((transfer) => transfer.job === job.id)}
            busy={status.working !== null}
            alone={!several}
          />
        ))}
      </Section>
      <Section title="Last two weeks" actions={<a href="#history">Everything that ran</a>}>
        <Problem text={history.error} />
        {history.value && <Days records={history.value} />}
      </Section>
      <Section
        title="Space"
        actions={<a href="#settings/schedule">Change how many copies are kept</a>}
      >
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
    </>
  );
}

function JobCard(props: {
  job: Job;
  last: RunRecord | undefined;
  copies: Kept[] | undefined;
  transfer: Transfer | undefined;
  busy: boolean;
  /** The button at the top does the same if there is only one backup. */
  alone: boolean;
}) {
  const { job, last, copies } = props;
  const [error, setError] = useState<string>();
  // Turning encryption on does not change what was saved before.
  const readable = copies?.filter((copy) => !copy.encrypted).length ?? 0;
  return (
    <article className="panel stack" aria-label={job.name}>
      <div className="row apart top">
        <div className="row grow">
          <h3 className="path">{job.name}</h3>
          <Encryption encrypted={job.encrypt} />
        </div>
        <div className="row">
          <Button
            aria-label={`Get files back from ${job.name}`}
            onClick={() => (location.hash = `restore/${job.id}`)}
          >
            Get files back
          </Button>
          {!props.alone && (
            <Button
              disabled={props.busy}
              aria-label={`Back up ${job.name} now`}
              onClick={() => void api.runNow(job.id).catch((error) => setError(String(error)))}
            >
              Back up now
            </Button>
          )}
        </div>
      </div>
      <Way job={job} />
      <Problem text={error} />
      <div className="stack tight">
        <Outcome last={last} />
        {props.transfer && <Upload transfer={props.transfer} busy={props.busy} />}
      </div>
      {copies && <Copies job={job.id} copies={copies} />}
      {job.encrypt && readable > 0 && (
        <Warning>
          {count(readable, 'older copy is', 'older copies are')} not encrypted.{' '}
          {readable === 1 ? 'It goes' : 'They go'} away with time, or delete{' '}
          {readable === 1 ? 'it' : 'them'} in the folder yourself.
        </Warning>
      )}
    </article>
  );
}

/** How the last run ended. */
function Outcome({ last }: { last: RunRecord | undefined }) {
  if (!last) return <Labelled icon="clock">Has not run yet</Labelled>;
  const time = dayAndTime(new Date(last.finished));
  switch (last.result) {
    case 'done':
      return (
        <>
          <Labelled icon="check" tone="good">
            {time}: saved and checked, {size(last.size)}
          </Labelled>
          {last.skipped > 0 && (
            <Labelled icon="skipped" tone="muted">
              {count(last.skipped, 'file')} could not be read.{' '}
              <a href={`#history/${last.job}/${last.started}`}>See which</a>
            </Labelled>
          )}
        </>
      );
    case 'failed':
      return (
        <Labelled icon="alert" tone="bad">
          {time}: failed. {last.reason}
        </Labelled>
      );
    case 'stopped':
      return (
        <Labelled icon="stopped" tone="muted">
          {time}: stopped by you, nothing was saved
        </Labelled>
      );
  }
}

/** Whether the newest backup has reached Google Drive. */
function Upload({ transfer, busy }: { transfer: Transfer; busy: boolean }) {
  const { job, state, problem } = transfer;
  if (state === 'done') {
    return (
      <>
        <Labelled icon="cloud" tone="good">
          The newest copy is on Google Drive too
        </Labelled>
        <Problem text={problem ?? undefined} />
      </>
    );
  }
  const words = {
    waiting: 'The newest copy is not on Google Drive yet',
    stopped: 'You stopped the upload to Google Drive',
    failed: `Not on Google Drive. ${problem}`,
  }[state];
  return (
    <div className="row apart">
      <Labelled icon="cloud" tone={state === 'failed' ? 'bad' : 'muted'}>
        {words}
      </Labelled>
      {!busy && (
        <div className="row">
          {state === 'failed' && <a href="#settings/google">Google Drive settings</a>}
          <Button onClick={() => void api.sendNow(job)}>Upload now</Button>
        </div>
      )}
    </div>
  );
}
