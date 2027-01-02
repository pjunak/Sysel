import { useState } from 'react';

import { type Job, type Report, type Source, type Step, api } from '../api.ts';
import {
  Button,
  Check,
  EncryptCheck,
  ExcludeField,
  Field,
  FolderField,
  Notes,
  Page,
  Problem,
  TaskProgress,
} from '../components.tsx';
import { count, lines, newId, passwordProblem, target } from '../format.ts';
import { useAction, useApp } from '../hooks.ts';
import { Connect } from '../parts/Connect.tsx';
import { DestinationFields } from '../parts/Google.tsx';
import { NO_PASSWORD, NewPasswordFields, PasswordAdvice } from '../parts/Password.tsx';
import { Rules } from '../parts/Rules.tsx';

const NEW: Job = {
  id: '',
  name: '',
  destination: '',
  encrypt: true,
  source: { kind: 'local', folder: '', exclude: [] },
};

// Choices that are not servers. An id cannot look like either.
const THIS_PC = '.';
/** Being empty, it keeps the form from being saved before the server works. */
const ANOTHER = '';

/** Changes the backup called `id`, or adds one if there is no `id`. */
export function Edit({ id }: { id: string | undefined }) {
  const { settings, reload, say } = useApp();
  const { jobs } = settings.config;
  const saved = jobs.find((job) => job.id === id);
  const [job, setJob] = useState(saved ?? NEW);
  const [folder, setFolder] = useState(job.google_drive === 'only' ? '' : job.destination);
  const [password, setPassword] = useState(NO_PASSWORD);
  const [exclude, setExclude] = useState(job.source.exclude.join('\n'));
  const { busy, error, run } = useAction();

  if (id !== undefined && !saved) {
    return (
      <Page title="This backup is gone">
        <a href="#backups">Back to all backups</a>
      </Page>
    );
  }

  const change = (part: Partial<Job>) => setJob((job) => ({ ...job, ...part }));
  /** The backup as it would be saved. */
  const complete = (): Job => ({
    ...job,
    id: job.id || newId(job.name, jobs.map((job) => job.id)),
    name: job.name.trim(),
    ...target(
      { encrypt: job.encrypt, drive: job.google_drive, folder },
      settings.waitingFolder,
    ),
    source: { ...job.source, exclude: lines(exclude) },
  });
  const needsPassword = job.encrypt && settings.config.public_key === undefined;
  const save = () =>
    run(async () => {
      if (needsPassword) {
        const { password: first, repeated } = password;
        const problem = passwordProblem(first, repeated, settings.minPassword);
        if (problem) throw problem;
        await api.createPassword(first);
        await reload();
      }
      await api.saveJob(complete(), !saved);
      await reload();
      say('Backup saved');
      location.hash = 'backups';
    });

  return (
    <form
      className="stack wide"
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      <a href="#backups">Back to all backups</a>
      <Page
        title={saved ? `Edit ${saved.name}` : 'Add a backup'}
        intro={saved && 'Nothing changes until you save.'}
      >
        <Field label="Name">
          <input
            type="text"
            required
            value={job.name}
            placeholder="Documents"
            onChange={(event) => change({ name: event.target.value })}
          />
        </Field>
        <fieldset>
          <legend>Who can read it</legend>
          <EncryptCheck checked={job.encrypt} onChange={(encrypt) => change({ encrypt })} />
          {needsPassword && (
            <>
              <PasswordAdvice />
              <NewPasswordFields value={password} onChange={setPassword} />
            </>
          )}
        </fieldset>
        <fieldset>
          <legend>What to back up</legend>
          <SourceFields source={job.source} onChange={(source) => change({ source })} />
          <ExcludeField value={exclude} onChange={setExclude} />
        </fieldset>
        <fieldset>
          <legend>Where the copies go</legend>
          <DestinationFields
            encrypt={job.encrypt}
            drive={job.google_drive}
            folder={folder}
            onDrive={(google_drive) => change({ google_drive })}
            onFolder={setFolder}
          />
        </fieldset>
        <fieldset>
          <legend>When, and how far back</legend>
          <Rules job={job} onChange={change} />
        </fieldset>
        <Problem text={error} />
        <div className="row">
          <Button primary type="submit" disabled={busy}>
            {busy ? 'Saving…' : 'Save backup'}
          </Button>
          <Button onClick={() => (location.hash = 'backups')}>Cancel</Button>
        </div>
        <Trial job={complete} />
      </Page>
    </form>
  );
}

function SourceFields(props: { source: Source; onChange: (source: Source) => void }) {
  const { servers } = useApp().settings.config;
  const { source, onChange } = props;
  const [adding, setAdding] = useState(false);
  const choose = (server: string) => {
    setAdding(server === ANOTHER);
    if (server === ANOTHER) return;
    onChange(
      server === THIS_PC
        ? { kind: 'local', folder: '', exclude: source.exclude }
        : { kind: 'server', server, folder: '', exclude: source.exclude, sqlite_snapshots: true },
    );
  };
  return (
    <>
      <Field label="Where the files are">
        <select
          required
          value={adding ? ANOTHER : source.kind === 'server' ? source.server : THIS_PC}
          onChange={(event) => choose(event.target.value)}
        >
          <option value={THIS_PC}>This PC</option>
          {servers.map((server) => (
            <option key={server.id} value={server.id}>
              {server.address}, over SSH
            </option>
          ))}
          <option value={ANOTHER}>Add another server</option>
        </select>
      </Field>
      {adding ? (
        <div className="panel">
          <Connect onDone={(server) => choose(server.id)} />
        </div>
      ) : source.kind === 'local' ? (
        <FolderField
          label="Folder"
          value={source.folder}
          placeholder="C:\Users\me\Documents"
          onChange={(folder) => onChange({ ...source, folder })}
        />
      ) : (
        <>
          <Field label="Folder">
            <input
              type="text"
              value={source.folder}
              placeholder="/opt/stacks"
              spellCheck={false}
              onChange={(event) => onChange({ ...source, folder: event.target.value })}
            />
          </Field>
          <Check
            label="Take safe copies of SQLite databases"
            hint="Recommended. A copy made while an app writes could be broken."
            checked={source.sqlite_snapshots}
            onChange={(sqlite_snapshots) => onChange({ ...source, sqlite_snapshots })}
          />
          <Field
            label="Run a command first (optional)"
            hint="It runs on the server before every backup, for example to dump a database. It is stored as plain text, so do not put a password in it."
          >
            <input
              type="text"
              className="code"
              value={source.before ?? ''}
              spellCheck={false}
              onChange={(event) => onChange({ ...source, before: event.target.value || undefined })}
            />
          </Field>
        </>
      )}
    </>
  );
}

/** Reads everything like a backup would, but saves nothing. */
function Trial({ job }: { job: () => Job }) {
  const [step, setStep] = useState<Step>({ kind: 'starting' });
  const [report, setReport] = useState<Report>();
  const { busy, error, run } = useAction();
  const start = () =>
    run(async () => {
      setReport(undefined);
      setStep({ kind: 'starting' });
      setReport(await api.rehearse(job(), setStep));
    });
  return (
    <div className="quiet stack">
      <p>Not sure? Sysel can read everything once without saving it.</p>
      {busy ? (
        <TaskProgress step={step} />
      ) : (
        <div>
          <Button onClick={start}>Try it without saving anything</Button>
        </div>
      )}
      <Problem text={error} />
      {report && (
        <>
          <p className="good">
            It works. {count(report.files, 'file')} would be saved
            {report.databases > 0 && `, ${count(report.databases, 'database')} among them`}.
          </p>
          <Notes title="Could not be read" notes={report.skipped} total={report.skipped_total} />
          <Notes title="Worth a look" notes={report.warnings} />
        </>
      )}
    </div>
  );
}
