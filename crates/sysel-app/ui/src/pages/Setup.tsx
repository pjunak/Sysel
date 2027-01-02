import { type ReactNode, useState } from 'react';

import { type GoogleDrive, type Job, type Sizes, type Source, api } from '../api.ts';
import {
  Button,
  Choice,
  EncryptCheck,
  ExcludeField,
  Facts,
  Field,
  FolderField,
  LinkButton,
  Page,
  Problem,
  SizeTable,
  SlowInput,
  Steps,
  Switch,
} from '../components.tsx';
import { capital, keeps, lines, newId, passwordProblem, target } from '../format.ts';
import { useAction, useApp } from '../hooks.ts';
import { Connect } from '../parts/Connect.tsx';
import { DestinationFields } from '../parts/Google.tsx';
import { NO_PASSWORD, NewPasswordFields, PasswordAdvice } from '../parts/Password.tsx';
import { From, To } from '../parts/Way.tsx';

type Step = 'what' | 'connect' | 'files' | 'place' | 'password' | 'ready';

/** What each step is called in the line at the top. */
const STEPS: Record<Step, string> = {
  what: 'Start',
  connect: 'Server',
  files: 'Files',
  place: 'Place',
  password: 'Password',
  ready: 'Time and start',
};

/** The first start: from nothing to the first backup. */
export function Setup() {
  const { settings, reload } = useApp();
  const { config } = settings;
  // Decided once, so that the number of steps stays the same.
  const [needsPassword] = useState(config.public_key === undefined);
  const [step, setStep] = useState<Step>('what');
  const [source, setSource] = useState<Source>({ kind: 'local', folder: '', exclude: [] });
  /** What to leave out in addition to whole folders in `source`. */
  const [more, setMore] = useState('');
  const exclude = [...new Set([...source.exclude, ...lines(more)])];
  const [name, setName] = useState('');
  const [folder, setFolder] = useState('');
  const [drive, setDrive] = useState<GoogleDrive>();
  const [time, setTime] = useState(config.schedule.time.slice(0, 5));
  const [encrypt, setEncrypt] = useState(true);
  const [password, setPassword] = useState(NO_PASSWORD);
  /** The password that is in use already, if saving the rest failed the first time. */
  const [created, setCreated] = useState<string>();
  const [autostart, setAutostart] = useState(true);
  const { busy, error, run } = useAction();

  const title = name.trim() || (source.folder.split(/[\\/]/).findLast(Boolean) ?? 'Backup');
  const job: Job = {
    id: newId(title, []),
    name: title,
    encrypt,
    ...target({ encrypt, drive, folder }, settings.waitingFolder),
    source: { ...source, folder: source.folder.trim(), exclude },
  };

  const steps: Step[] = [
    'what',
    ...(source.kind === 'server' ? (['connect'] as const) : []),
    'files',
    'place',
    ...(encrypt && needsPassword ? (['password'] as const) : []),
    'ready',
  ];
  const move = (by: number) => {
    setStep(steps[steps.indexOf(step) + by] ?? step);
    scrollTo(0, 0);
  };
  const next = () => move(1);
  const back = <Button onClick={() => move(-1)}>Back</Button>;
  const progress = (
    <Steps steps={steps.map((step) => STEPS[step])} current={steps.indexOf(step)} />
  );
  /** A page that goes on with Enter as well. */
  const form = (title: string, intro: string, ready: boolean, content: ReactNode) => (
    <form
      key={step}
      className="stack wide"
      onSubmit={(event) => {
        event.preventDefault();
        next();
      }}
    >
      {progress}
      <Page title={title} intro={intro}>
        {content}
        <div className="row apart">
          {back}
          <Button primary type="submit" disabled={!ready}>
            Next
          </Button>
        </div>
      </Page>
    </form>
  );

  const finish = () =>
    run(async () => {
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
      // From here on there is a backup, so the app shows the overview.
      await reload();
    });

  switch (step) {
    case 'what':
      return (
        <div className="stack wide">
          {progress}
          <Page
            title="Where are the files?"
            intro="Start with what would hurt most to lose. You can add more backups later."
          >
            <div className="stack">
              <Choice
                name="source"
                icon="pc"
                label="On this PC"
                hint="Copies a folder to another disk, a synced folder or Google Drive."
                checked={source.kind === 'local'}
                onChoose={() => setSource({ kind: 'local', folder: '', exclude: [] })}
              />
              <Choice
                name="source"
                icon="server"
                label="On a server"
                hint="Fetches a folder from a Linux machine that you reach over SSH."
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
            </div>
            <EncryptCheck checked={encrypt} onChange={setEncrypt} />
            <div className="row apart">
              <LinkButton
                onClick={() =>
                  run(async () => {
                    if (await api.importSettings()) await reload();
                  })
                }
              >
                Use a saved settings file instead
              </LinkButton>
              <Button primary onClick={next}>
                Next
              </Button>
            </div>
            <Problem text={error} />
          </Page>
        </div>
      );

    case 'connect':
      return (
        <div className="stack wide">
          {progress}
          <Page
            title="Connect to your server"
            intro="Sysel only reads from it. Nothing is installed there."
          >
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
        </div>
      );

    case 'files':
      return form(
        'Which folder?',
        'Everything inside is backed up, unless you leave it out here.',
        job.source.folder !== '',
        <>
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
          <ExcludeField value={more} onChange={setMore} />
        </>,
      );

    case 'place':
      return form(
        'Where should the copies go?',
        'Not on the same disk as the files, or both could be lost at once.',
        job.destination !== '' &&
          (job.google_drive === undefined || settings.googleAccount !== null),
        <DestinationFields
          encrypt={encrypt}
          drive={drive}
          folder={folder}
          onDrive={setDrive}
          onFolder={setFolder}
        />,
      );

    case 'password':
      return form(
        'Choose a password',
        'It opens your encrypted backups, and nothing else does.',
        passwordProblem(password.password, password.repeated, settings.minPassword) === undefined,
        <>
          <PasswordAdvice />
          <NewPasswordFields value={password} onChange={setPassword} />
        </>,
      );

    case 'ready':
      return (
        <div className="stack wide">
          {progress}
          <Page title="Almost done" intro="Look it over. You can change all of this later.">
            <div className="row top">
              <div className="grow">
                <Field label="Name of this backup">
                  <input
                    type="text"
                    value={name}
                    placeholder={title}
                    onChange={(event) => setName(event.target.value)}
                  />
                </Field>
              </div>
              <Field label="Every day at" short>
                <SlowInput type="time" required value={time} onDone={setTime} />
              </Field>
            </div>
            <div className="panel">
              <Facts
                facts={{
                  From: <From job={job} />,
                  To: (
                    <div className="row">
                      <To job={job} />
                    </div>
                  ),
                  'Left out': exclude.length > 0 && exclude.join(', '),
                  Keeps: capital(keeps(config.retention)),
                  Protection: encrypt
                    ? 'Encrypted with your password'
                    : 'None, anyone who gets the files can read them',
                }}
              />
            </div>
            <Switch
              label="Start with Windows"
              hint="Sysel waits in the tray. Without this, backups run only while you have it open."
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
        </div>
      );
  }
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
          {busy ? 'Adding up the sizes…' : 'Show what is in it, and how large'}
        </Button>
      </div>
      <Problem text={error} />
    </div>
  );
}
