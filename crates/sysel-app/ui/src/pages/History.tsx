import { Fragment, useEffect, useRef, useState } from 'react';

import { type Restored, type RunRecord, type Step, api } from '../api.ts';
import {
  Button,
  Field,
  FolderField,
  LinkButton,
  Notes,
  Page,
  Problem,
  TaskProgress,
} from '../components.tsx';
import { count, dayAndTime, duration, result } from '../format.ts';
import { useAction, useApp, useLoad } from '../hooks.ts';

export function History() {
  const { settings, status } = useApp();
  const history = useLoad(api.history, status.working);
  const [open, setOpen] = useState<string>();
  const name = (id: string) => settings.config.jobs.find((job) => job.id === id)?.name ?? id;

  return (
    <Page title="History">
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

function Archive({ path, name }: { path: string; name: string }) {
  const { value: state, error, reload } = useLoad(() => api.archiveState(path), path);
  const [restoring, setRestoring] = useState(false);
  const action = useAction();
  if (error) return <Problem text={error} />;
  if (!state) return null;
  if (!state.exists) {
    return (
      <p className="muted">
        This backup is not there any more. It was replaced by newer ones, or its disk is not
        connected.
      </p>
    );
  }
  return (
    <>
      <p className="muted path">{path}</p>
      <div className="row">
        <Button primary onClick={() => setRestoring(true)}>
          Get files back
        </Button>
        <Button onClick={() => action.run(() => api.showInExplorer(path))}>Show in Explorer</Button>
        <Button
          disabled={action.busy}
          onClick={() =>
            action.run(async () => {
              await api.setPinned(path, !state.pinned);
              await reload();
            })
          }
        >
          {state.pinned ? 'Allow deleting this one again' : 'Never delete this one'}
        </Button>
      </div>
      <Problem text={action.error} />
      {restoring && (
        <Restore
          path={path}
          name={name}
          encrypted={state.encrypted}
          onClose={() => setRestoring(false)}
        />
      )}
    </>
  );
}

function Restore(props: {
  path: string;
  name: string;
  encrypted: boolean;
  onClose: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [password, setPassword] = useState('');
  const [folder, setFolder] = useState('');
  const [step, setStep] = useState<Step>({ kind: 'starting' });
  const [restored, setRestored] = useState<Restored>();
  const { busy, error, run } = useAction();
  useEffect(() => dialog.current?.showModal(), []);

  const start = () =>
    run(async () => {
      setStep({ kind: 'starting' });
      setRestored(await api.restore(props.path, password, folder, setStep));
      setPassword('');
    });

  return (
    <dialog
      ref={dialog}
      aria-label={`Get files back from ${props.name}`}
      onClose={props.onClose}
      // Escape would hide a restore that goes on.
      onCancel={(event) => busy && event.preventDefault()}
    >
      <form
        className="stack wide"
        onSubmit={(event) => {
          event.preventDefault();
          void start();
        }}
      >
        <h2>Get files back from {props.name}</h2>
        {restored ? (
          <>
            <p className="good">{count(restored.files, 'file')} restored.</p>
            <p className="path">They are in {restored.folder}.</p>
            <Notes
              title="Missing or incomplete since the backup was made"
              notes={restored.missing}
              total={restored.missing_total}
            />
            <Notes title="Cannot exist on this PC" notes={restored.skipped} />
            <div className="row">
              <Button primary onClick={() => void run(() => api.showInExplorer(restored.folder))}>
                Show in Explorer
              </Button>
              <Button onClick={() => dialog.current?.close()}>Close</Button>
            </div>
          </>
        ) : (
          <>
            <FolderField
              label="Put them in"
              value={folder}
              placeholder="C:\Users\me\Desktop"
              hint="Sysel makes a new folder there. Nothing is replaced."
              onChange={setFolder}
            />
            {props.encrypted && (
              <Field label="Password" hint="The recovery key itself works here too.">
                <input
                  type="password"
                  required
                  autoComplete="off"
                  value={password}
                  onChange={(event) => setPassword(event.target.value)}
                />
              </Field>
            )}
            {busy ? (
              <TaskProgress step={step} />
            ) : (
              <div className="row">
                <Button primary type="submit" disabled={folder === ''}>
                  Get files back
                </Button>
                <Button onClick={() => dialog.current?.close()}>Cancel</Button>
              </div>
            )}
          </>
        )}
        <Problem text={error} />
      </form>
    </dialog>
  );
}
