import { type ReactNode, useEffect, useRef, useState } from 'react';

import { type Restored, type Step, api } from '../api.ts';
import {
  Button,
  Field,
  FolderField,
  LinkButton,
  Notes,
  Problem,
  TaskProgress,
} from '../components.tsx';
import { count } from '../format.ts';
import { useAction, useLoad } from '../hooks.ts';

/** Opens a backup that is not in the history, such as one from a computer that broke. */
export function OtherArchive() {
  const [path, setPath] = useState<string>();
  const { error, run } = useAction();
  const choose = () =>
    run(async () => {
      const chosen = await api.pickArchive();
      if (chosen !== null) setPath(chosen);
    });
  return (
    <div className="quiet stack">
      <p>
        Looking for a backup from another computer?{' '}
        <LinkButton onClick={choose}>Open a backup file</LinkButton>
      </p>
      <Problem text={error} />
      {path !== undefined && (
        <Archive key={path} path={path} name={path.split(/[\\/]/).at(-1) ?? path} />
      )}
    </div>
  );
}

/** What can be done with a finished backup. */
export function Archive({ path, name }: { path: string; name: string }) {
  const { value: state, error, reload } = useLoad(() => api.archiveState(path), path);
  const [task, setTask] = useState<'restore' | 'verify'>();
  const action = useAction();
  const close = () => setTask(undefined);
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
        <Button primary onClick={() => setTask('restore')}>
          Get files back
        </Button>
        <Button onClick={() => setTask('verify')}>Check it again</Button>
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
      {task === 'restore' && (
        <Restore path={path} name={name} encrypted={state.encrypted} onClose={close} />
      )}
      {task === 'verify' && (
        <Verify path={path} name={name} encrypted={state.encrypted} onClose={close} />
      )}
    </>
  );
}

interface TaskProps {
  path: string;
  name: string;
  encrypted: boolean;
  onClose: () => void;
}

/** Asks what a task needs and stays open until it is done. */
function TaskDialog(props: {
  title: string;
  busy: boolean;
  error: string | undefined;
  onStart: () => void;
  onClose: () => void;
  children: (close: () => void) => ReactNode;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => dialog.current?.showModal(), []);
  return (
    <dialog
      ref={dialog}
      aria-label={props.title}
      onClose={props.onClose}
      // Escape would hide a task that goes on. The browser lets a page refuse the
      // `cancel` event only once, so the key has to be stopped as well.
      onKeyDown={(event) => props.busy && event.key === 'Escape' && event.preventDefault()}
      onCancel={(event) => props.busy && event.preventDefault()}
    >
      <form
        className="stack wide"
        onSubmit={(event) => {
          event.preventDefault();
          props.onStart();
        }}
      >
        <h2 className="path">{props.title}</h2>
        {props.children(() => dialog.current?.close())}
        <Problem text={props.error} />
      </form>
    </dialog>
  );
}

function PasswordField(props: {
  hint: string;
  required?: boolean;
  value: string;
  onChange: (password: string) => void;
}) {
  return (
    <Field label={props.required ? 'Password' : 'Password (optional)'} hint={props.hint}>
      <input
        type="password"
        required={props.required}
        autoComplete="off"
        value={props.value}
        onChange={(event) => props.onChange(event.target.value)}
      />
    </Field>
  );
}

function Restore({ path, name, encrypted, onClose }: TaskProps) {
  const [password, setPassword] = useState('');
  const [folder, setFolder] = useState('');
  const [step, setStep] = useState<Step>({ kind: 'starting' });
  const [restored, setRestored] = useState<Restored>();
  const { busy, error, run } = useAction();
  const start = () =>
    run(async () => {
      setStep({ kind: 'starting' });
      setRestored(await api.restore(path, password, folder, setStep));
      setPassword('');
    });
  return (
    <TaskDialog
      title={`Get files back from ${name}`}
      busy={busy}
      error={error}
      onStart={() => void start()}
      onClose={onClose}
    >
      {(close) =>
        restored ? (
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
              <Button onClick={close}>Close</Button>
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
            {encrypted && (
              <PasswordField
                required
                hint="The recovery key itself works here too."
                value={password}
                onChange={setPassword}
              />
            )}
            {busy ? (
              <TaskProgress step={step} />
            ) : (
              <div className="row">
                <Button primary type="submit" disabled={folder === ''}>
                  Get files back
                </Button>
                <Button onClick={close}>Cancel</Button>
              </div>
            )}
          </>
        )
      }
    </TaskDialog>
  );
}

/** Reads a backup again, since a disk can go bad long after it was written. */
function Verify({ path, name, encrypted, onClose }: TaskProps) {
  const [password, setPassword] = useState('');
  const [step, setStep] = useState<Step>({ kind: 'starting' });
  const [checked, setChecked] = useState<{ files: number | null }>();
  const { busy, error, run } = useAction();
  const start = () =>
    run(async () => {
      setStep({ kind: 'starting' });
      setChecked({ files: await api.verify(path, password, setStep) });
      setPassword('');
    });
  return (
    <TaskDialog
      title={`Check ${name}`}
      busy={busy}
      error={error}
      onStart={() => void start()}
      onClose={onClose}
    >
      {(close) =>
        checked ? (
          <>
            <p className="good">
              {checked.files === null
                ? 'Undamaged. The file is the same as when it was made.'
                : `Undamaged. ${count(checked.files, 'file')} inside can be read.`}
            </p>
            <div>
              <Button onClick={close}>Close</Button>
            </div>
          </>
        ) : (
          <>
            <p>Sysel reads the whole file and compares it with what it wrote back then.</p>
            {encrypted && (
              <PasswordField
                hint="With it, Sysel also opens the backup and reads every file in it."
                value={password}
                onChange={setPassword}
              />
            )}
            {busy ? (
              <TaskProgress step={step} />
            ) : (
              <div className="row">
                <Button primary type="submit">
                  Check it
                </Button>
                <Button onClick={close}>Cancel</Button>
              </div>
            )}
          </>
        )
      }
    </TaskDialog>
  );
}
