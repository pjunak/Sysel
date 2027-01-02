import { useState } from 'react';

import { api } from '../api.ts';
import { Button, Field, FormDialog, LinkButton, Page, Problem } from '../components.tsx';
import { passwordProblem } from '../format.ts';
import { useAction, useApp } from '../hooks.ts';
import { NO_PASSWORD, NewPasswordFields } from './Password.tsx';

/** Shown instead of a page that would change something. */
export function LockedPage() {
  const { reload } = useApp();
  const [password, setPassword] = useState('');
  const { busy, error, run } = useAction();
  return (
    <Page
      title="The settings are locked"
      intro="Your backups go on as usual, and you can still get files back."
    >
      <form
        className="panel stack wide"
        onSubmit={(event) => {
          event.preventDefault();
          void run(async () => {
            await api.unlockSettings(password);
            await reload();
          });
        }}
      >
        <SettingsPasswordField value={password} onChange={setPassword} />
        <div>
          <Button primary type="submit" disabled={busy}>
            {busy ? 'Checking…' : 'Unlock'}
          </Button>
        </div>
        <Problem text={error} />
      </form>
      <p className="muted">
        Forgotten? It is not the password of your backups. To remove it, delete the entry
        settings_lock from the{' '}
        <LinkButton onClick={() => void api.showSettingsFile()}>settings file</LinkButton>.
      </p>
    </Page>
  );
}

/** Asks for the password in the middle of something else. */
export function UnlockDialog({ onDone }: { onDone: (unlocked: boolean) => void }) {
  const [password, setPassword] = useState('');
  const { busy, error, run } = useAction();
  const start = async () => {
    if (await run(() => api.unlockSettings(password))) onDone(true);
  };
  return (
    <FormDialog
      title="The settings are locked"
      busy={busy}
      error={error}
      onStart={() => void start()}
      onClose={() => onDone(false)}
    >
      {() => (
        <>
          <SettingsPasswordField value={password} onChange={setPassword} />
          <div className="row">
            <Button primary type="submit" disabled={busy}>
              {busy ? 'Checking…' : 'Unlock'}
            </Button>
            <Button disabled={busy} onClick={() => onDone(false)}>
              Cancel
            </Button>
          </div>
        </>
      )}
    </FormDialog>
  );
}

function SettingsPasswordField(props: { value: string; onChange: (password: string) => void }) {
  return (
    <Field label="Settings password">
      <input
        type="password"
        required
        autoFocus
        autoComplete="off"
        value={props.value}
        onChange={(event) => props.onChange(event.target.value)}
      />
    </Field>
  );
}

/** Sets, changes or removes the password. */
export function LockSettings() {
  const { settings, reload, say } = useApp();
  const { hasSettingsPassword, minSettingsPassword: shortest } = settings;
  const [open, setOpen] = useState(false);
  const [value, setValue] = useState(NO_PASSWORD);
  const { busy, error, run } = useAction();
  const save = (password?: string) =>
    run(async () => {
      await api.setSettingsPassword(password);
      await reload();
      say(password === undefined ? 'Password removed' : 'Password saved');
      close();
    });
  const close = () => {
    setOpen(false);
    setValue(NO_PASSWORD);
  };
  return (
    <form
      className="stack wide"
      onSubmit={(event) => {
        event.preventDefault();
        void save(value.password);
      }}
    >
      <p>
        {hasSettingsPassword
          ? 'Changing anything needs the settings password. It is asked for again after you close the window.'
          : 'Anyone at this PC can change your backups. With a password, they can only look and get files back.'}
      </p>
      <p className="muted">
        It is separate from the password of your backups. It does not stop someone who edits the
        files of your Windows account.
      </p>
      {open ? (
        <>
          <NewPasswordFields shortest={shortest} value={value} onChange={setValue} />
          <div className="row">
            <Button
              primary
              type="submit"
              disabled={
                busy || passwordProblem(value.password, value.repeated, shortest) !== undefined
              }
            >
              {busy ? 'Saving…' : 'Save password'}
            </Button>
            <Button onClick={close}>Cancel</Button>
          </div>
        </>
      ) : (
        <div className="row">
          <Button onClick={() => setOpen(true)}>
            {hasSettingsPassword ? 'Change it' : 'Set a settings password'}
          </Button>
          {hasSettingsPassword && (
            <Button disabled={busy} onClick={() => save()}>
              Remove it
            </Button>
          )}
        </div>
      )}
      <Problem text={error} />
    </form>
  );
}
