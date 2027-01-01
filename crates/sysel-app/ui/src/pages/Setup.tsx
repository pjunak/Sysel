import { useState } from 'react';

import { type Job, type Sizes, type Source, api } from '../api.ts';
import {
  Button,
  Check,
  Choice,
  Field,
  FolderField,
  LinkButton,
  Page,
  Problem,
  SizeTable,
} from '../components.tsx';
import { newId, passwordProblem } from '../format.ts';
import { useAction, useApp } from '../hooks.ts';
import { OtherArchive } from '../parts/Archive.tsx';
import { Connect } from '../parts/Connect.tsx';
import { NO_PASSWORD, NewPasswordFields, PasswordAdvice } from '../parts/Password.tsx';

type Step = 'what' | 'connect' | 'folders' | 'password' | 'ready';

/** The first start: from nothing to the first backup. */
export function Setup() {
  const { settings, reload } = useApp();
  const { config } = settings;
  // Decided once, so that the number of steps stays the same.
  const [needsPassword] = useState(config.public_key === undefined);
  const [step, setStep] = useState<Step>('what');
  const [source, setSource] = useState<Source>({ kind: 'local', folder: '', exclude: [] });
  const [name, setName] = useState('');
  const [destination, setDestination] = useState('');
  const [time, setTime] = useState(config.schedule.time.slice(0, 5));
  const [encrypt, setEncrypt] = useState(true);
  const [password, setPassword] = useState(NO_PASSWORD);
  /** The password that is in use already, if saving the rest failed the first time. */
  const [created, setCreated] = useState<string>();
  const [autostart, setAutostart] = useState(true);
  const { busy, error, run } = useAction();

  const steps: Step[] = [
    'what',
    ...(source.kind === 'server' ? (['connect'] as const) : []),
    'folders',
    ...(needsPassword ? (['password'] as const) : []),
    'ready',
  ];
  const move = (by: number) => {
    setStep(steps[steps.indexOf(step) + by] ?? step);
    scrollTo(0, 0);
  };
  const next = () => move(1);
  const intro = `Step ${steps.indexOf(step) + 1} of ${steps.length}`;

  const finish = () =>
    run(async () => {
      const title = name.trim() || (source.folder.split(/[\\/]/).findLast(Boolean) ?? 'Backup');
      const job: Job = {
        id: newId(title, []),
        name: title,
        destination: destination.trim(),
        encrypt,
        source: { ...source, folder: source.folder.trim() },
      };
      const { retention, app, schedule } = config;
      await api.saveGeneral({ retention, app, schedule: { ...schedule, time: `${time}:00` } });
      const chosen = password.password;
      if (encrypt && needsPassword && chosen !== created) {
        if (created === undefined) await api.createPassword(chosen);
        else await api.changePassword(created, chosen);
        setCreated(chosen);
        await reload();
      }
      await api.saveJob(job, true);
      if (autostart) await api.startWithWindows(true);
      await api.runNow(job.id);
      // From here on there is something to back up, and the overview takes over.
      await reload();
    });

  const back = <Button onClick={() => move(-1)}>Back</Button>;

  switch (step) {
    case 'what':
      return (
        <Page title="What do you want to back up?" intro={<Intro text={intro} />}>
          <p className="muted">You can add more later.</p>
          <Choice
            name="source"
            label="This PC"
            hint="Copy a folder to another disk or a synced folder."
            checked={source.kind === 'local'}
            onChoose={() => setSource({ kind: 'local', folder: '', exclude: [] })}
          />
          <Choice
            name="source"
            label="A server"
            hint="Fetch a folder from a Linux machine that you reach over SSH."
            checked={source.kind === 'server'}
            onChoose={() =>
              setSource({
                kind: 'server',
                server: config.servers[0]?.id ?? '',
                folder: '',
                exclude: [],
                sqlite_snapshots: true,
              })
            }
          />
          <div className="row apart">
            <LinkButton
              onClick={() =>
                run(async () => {
                  if (await api.importSettings()) await reload();
                })
              }
            >
              Set up from a saved settings file instead
            </LinkButton>
            <Button primary onClick={next}>
              Next
            </Button>
          </div>
          <Problem text={error} />
          <OtherArchive />
        </Page>
      );

    case 'connect':
      return (
        <Page title="Connect to your server" intro={<Intro text={intro} />}>
          <p className="muted">Sysel only reads from it. Nothing is installed there.</p>
          <Connect
            server={
              source.kind === 'server'
                ? config.servers.find((server) => server.id === source.server)
                : undefined
            }
            onDone={(server) => {
              if (source.kind === 'server') setSource({ ...source, server: server.id });
              next();
            }}
          />
          <div>{back}</div>
        </Page>
      );

    case 'folders':
      return (
        <form
          className="stack wide"
          onSubmit={(event) => {
            event.preventDefault();
            next();
          }}
        >
          <Page title="Choose a folder and a time" intro={<Intro text={intro} />}>
            {source.kind === 'local' ? (
              <FolderField
                label="Folder to back up"
                value={source.folder}
                placeholder="C:\Users\me\Documents"
                onChange={(folder) => setSource({ ...source, folder, exclude: [] })}
              />
            ) : (
              <Field label="Folder on the server">
                <input
                  type="text"
                  value={source.folder}
                  placeholder="/opt/stacks"
                  spellCheck={false}
                  onChange={(event) =>
                    setSource({ ...source, folder: event.target.value, exclude: [] })
                  }
                />
              </Field>
            )}
            <Folders key={source.folder} source={source} onChange={setSource} />
            <FolderField
              label="Save backups in"
              value={destination}
              placeholder="E:\Backups"
              hint="Best on another disk. Each backup is one file."
              onChange={setDestination}
            />
            <div className="row bottom">
              <div className="grow">
                <Field label="Name (optional)">
                  <input
                    type="text"
                    value={name}
                    placeholder="Documents"
                    onChange={(event) => setName(event.target.value)}
                  />
                </Field>
              </div>
              <Field label="Every day at" short>
                <input
                  type="time"
                  required
                  value={time}
                  onChange={(event) => setTime(event.target.value)}
                />
              </Field>
            </div>
            <div className="row apart">
              {back}
              <Button
                primary
                type="submit"
                disabled={source.folder.trim() === '' || destination.trim() === ''}
              >
                Next
              </Button>
            </div>
          </Page>
        </form>
      );

    case 'password':
      return (
        <form
          className="stack wide"
          onSubmit={(event) => {
            event.preventDefault();
            setEncrypt(true);
            next();
          }}
        >
          <Page title="Choose a password" intro={<Intro text={intro} />}>
            <p className="muted">Your backups are encrypted, so that only you can open them.</p>
            <PasswordAdvice />
            <NewPasswordFields value={password} onChange={setPassword} />
            <LinkButton
              onClick={() => {
                setEncrypt(false);
                next();
              }}
            >
              Continue without encryption. Anyone who gets the files can read them
            </LinkButton>
            <div className="row apart">
              {back}
              <Button
                primary
                type="submit"
                disabled={
                  passwordProblem(password.password, password.repeated, settings.minPassword) !==
                  undefined
                }
              >
                Next
              </Button>
            </div>
          </Page>
        </form>
      );

    case 'ready':
      return (
        <Page title="Ready" intro={<Intro text={intro} />}>
          <div className="panel stack">
            <p className="path">
              Every day at {time}, Sysel saves <strong>{source.folder}</strong> to{' '}
              <strong>{destination}</strong>
              {encrypt ? ', encrypted.' : ', without encryption.'}
            </p>
            {source.exclude.length > 0 && (
              <p className="path">Left out: {source.exclude.join(', ')}</p>
            )}
            <p>
              It keeps {config.retention.daily} daily, {config.retention.weekly} weekly and{' '}
              {config.retention.monthly} monthly backups. You can change all of this later.
            </p>
          </div>
          <Check
            label="Start with Windows, in the tray"
            hint="Without this, backups run only while you have Sysel open."
            checked={autostart}
            onChange={setAutostart}
          />
          <Problem text={error} />
          <div className="row apart">
            {back}
            <Button primary disabled={busy} onClick={finish}>
              {busy ? 'Saving…' : 'Make the first backup'}
            </Button>
          </div>
        </Page>
      );
  }
}

function Intro({ text }: { text: string }) {
  return <p className="intro muted">{text}</p>;
}

/** Shows what is in the folder and lets the user leave parts of it out. */
function Folders(props: { source: Source; onChange: (source: Source) => void }) {
  const { source, onChange } = props;
  const [sizes, setSizes] = useState<Sizes>();
  const { busy, error, run } = useAction();
  if (sizes) {
    return (
      <SizeTable
        sizes={sizes}
        excluded={source.exclude}
        onExclude={(exclude) => onChange({ ...source, exclude })}
      />
    );
  }
  return (
    <div className="stack">
      <div>
        <Button
          disabled={busy || source.folder.trim() === ''}
          onClick={() =>
            run(async () => setSizes(await api.measure({ ...source, exclude: [] })))
          }
        >
          {busy ? 'Adding up the sizes…' : 'Show what is in it'}
        </Button>
      </div>
      <Problem text={error} />
    </div>
  );
}
