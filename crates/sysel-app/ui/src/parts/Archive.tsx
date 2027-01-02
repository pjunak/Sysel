import { useState } from 'react';

import { type OnDrive, type OnStep, type Restored, type Step, api } from '../api.ts';
import {
  Button,
  Field,
  FolderField,
  FormDialog,
  Notes,
  Problem,
  TaskProgress,
} from '../components.tsx';
import { count, fileName } from '../format.ts';
import { useAction, useApp, useLoad } from '../hooks.ts';
import { PickFromDrive, useDrive } from './Google.tsx';
import { Icon } from './Icons.tsx';

/** Opens a backup that is not in the list, such as one from a computer that broke. */
export function OtherArchive() {
  const { googlePossible } = useApp().settings;
  const [path, setPath] = useState<string>();
  const [onDrive, setOnDrive] = useState(false);
  const [copy, setCopy] = useState<OnDrive>();
  const { error, run } = useAction();
  const choose = () =>
    run(async () => {
      const chosen = await api.pickArchive();
      if (chosen === null) return;
      setPath(chosen);
      setOnDrive(false);
    });
  return (
    <div className="stack wide">
      <p className="muted">
        Sysel opens backups of any computer. If one is encrypted, you need the password that was
        used there.
      </p>
      <div className="row">
        <Button onClick={choose}>
          <Icon name="disk" />
          Open a backup file
        </Button>
        {googlePossible && (
          <Button
            onClick={() => {
              setPath(undefined);
              setOnDrive(true);
            }}
          >
            <Icon name="cloud" />
            Look on Google Drive
          </Button>
        )}
      </div>
      <Problem text={error} />
      {path !== undefined && (
        <div className="panel stack">
          <Archive key={path} path={path} name={fileName(path)} />
        </div>
      )}
      {onDrive && (
        <div className="panel stack">
          <PickFromDrive chosen={copy} onChoose={setCopy} />
          {copy && <DriveArchive key={copy.id} copy={copy} name={copy.name} />}
        </div>
      )}
    </div>
  );
}

/** What can be done with a backup on Google Drive. `onChange` follows a change to it. */
export function DriveArchive(props: {
  copy: OnDrive;
  name: string;
  onChange?: () => Promise<void>;
}) {
  const { copy, name } = props;
  const { unlock } = useApp();
  const [pinned, setPinned] = useState(copy.pinned);
  const [restoring, setRestoring] = useState(false);
  const { busy, error, run } = useAction();
  return (
    <>
      <div className="row">
        <Button primary onClick={() => setRestoring(true)}>
          Get files back
        </Button>
        <PinButton
          pinned={pinned}
          disabled={busy}
          onClick={() =>
            run(async () => {
              if (!(await unlock())) return;
              await api.pinOnDrive(copy.id, !pinned);
              setPinned(!pinned);
              await props.onChange?.();
            })
          }
        />
      </div>
      <Problem text={error} />
      {restoring && (
        <Restore
          name={name}
          encrypted
          onClose={() => setRestoring(false)}
          restore={(...args) => api.restoreFromDrive(copy.id, ...args)}
        />
      )}
    </>
  );
}

/** A backup whose file is not in its folder any more. It may still be on Google Drive. */
function Gone({ path, name }: { path: string; name: string }) {
  const { value: drive, error } = useDrive();
  const { googleAccount } = useApp().settings;
  const copy = drive?.copies.find((copy) => copy.own && copy.name === fileName(path));
  if (copy) {
    return (
      <>
        <p className="muted">This backup is on Google Drive.</p>
        <DriveArchive copy={copy} name={name} />
      </>
    );
  }
  if (googleAccount !== null && !drive && !error) {
    return <p className="muted">Looking on Google Drive…</p>;
  }
  return (
    <>
      <p className="muted">
        This backup is not there any more. It was replaced by newer ones, or its disk is not
        connected.
      </p>
      <Problem text={error} />
    </>
  );
}

function PinButton(props: { pinned: boolean; disabled: boolean; onClick: () => void }) {
  return (
    <Button disabled={props.disabled} onClick={props.onClick}>
      <Icon name="pin" />
      {props.pinned ? 'Stop keeping forever' : 'Keep forever'}
    </Button>
  );
}

/** What can be done with a finished backup. `onChange` follows a change to it. */
export function Archive(props: { path: string; name: string; onChange?: () => Promise<void> }) {
  const { path, name } = props;
  const { unlock } = useApp();
  const { value: state, error, reload } = useLoad(() => api.archiveState(path), path);
  const [task, setTask] = useState<'restore' | 'verify'>();
  const action = useAction();
  const close = () => setTask(undefined);
  if (error) return <Problem text={error} />;
  if (!state) return null;
  if (!state.exists) return <Gone path={path} name={name} />;
  return (
    <>
      <p className="muted path">{path}</p>
      <div className="row">
        <Button primary onClick={() => setTask('restore')}>
          Get files back
        </Button>
        <Button onClick={() => setTask('verify')}>Check for damage</Button>
        <Button onClick={() => action.run(() => api.showInExplorer(path))}>Show in Explorer</Button>
        <PinButton
          pinned={state.pinned}
          disabled={action.busy}
          onClick={() =>
            action.run(async () => {
              if (!(await unlock())) return;
              await api.setPinned(path, !state.pinned);
              await reload();
              await props.onChange?.();
            })
          }
        />
      </div>
      <Problem text={action.error} />
      {task === 'restore' && (
        <Restore
          name={name}
          encrypted={state.encrypted}
          onClose={close}
          restore={(...args) => api.restore(path, ...args)}
        />
      )}
      {task === 'verify' && (
        <Verify path={path} name={name} encrypted={state.encrypted} onClose={close} />
      )}
    </>
  );
}

interface TaskProps {
  name: string;
  encrypted: boolean;
  onClose: () => void;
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

function Restore({
  name,
  encrypted,
  onClose,
  restore,
}: TaskProps & {
  restore: (password: string, folder: string, onStep: OnStep) => Promise<Restored>;
}) {
  const [password, setPassword] = useState('');
  const [folder, setFolder] = useState('');
  const [step, setStep] = useState<Step>({ kind: 'starting' });
  const [restored, setRestored] = useState<Restored>();
  const { busy, error, run } = useAction();
  const start = () =>
    run(async () => {
      setStep({ kind: 'starting' });
      setRestored(await restore(password, folder, setStep));
      setPassword('');
    });
  return (
    <FormDialog
      title={`Get files back: ${name}`}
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
                hint="The one that you chose for your backups. The recovery key works here too."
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
    </FormDialog>
  );
}

/** Reads a backup again, since a disk can go bad long after it was written. */
function Verify({ path, name, encrypted, onClose }: TaskProps & { path: string }) {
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
    <FormDialog
      title={`Check for damage: ${name}`}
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
    </FormDialog>
  );
}
