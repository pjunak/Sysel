import { useState } from 'react';

import { api } from '../api.ts';
import { Button, Check, Field, Problem } from '../components.tsx';
import { passwordProblem } from '../format.ts';
import { useAction, useApp } from '../hooks.ts';

export interface NewPassword {
  password: string;
  repeated: string;
}

export const NO_PASSWORD: NewPassword = { password: '', repeated: '' };

/** A new password, typed twice. */
export function NewPasswordFields(props: {
  /** Fewest characters, if not those for the password of the backups. */
  shortest?: number;
  value: NewPassword;
  onChange: (value: NewPassword) => void;
}) {
  const { minPassword } = useApp().settings;
  const { value, onChange, shortest = minPassword } = props;
  const [visible, setVisible] = useState(false);
  const type = visible ? 'text' : 'password';
  const problem = passwordProblem(value.password, value.repeated, shortest);
  return (
    <>
      <Field
        label="Password"
        hint={`At least ${shortest} characters. Four random words are good and easy to type.`}
      >
        <input
          type={type}
          autoComplete="new-password"
          spellCheck={false}
          value={value.password}
          onChange={(event) => onChange({ ...value, password: event.target.value })}
        />
      </Field>
      <Field label="Password again">
        <input
          type={type}
          autoComplete="new-password"
          spellCheck={false}
          value={value.repeated}
          onChange={(event) => onChange({ ...value, repeated: event.target.value })}
        />
      </Field>
      <Check label="Show what I type" checked={visible} onChange={setVisible} />
      {/* Complaining makes sense only after both have been typed. */}
      {value.repeated !== '' && <Problem text={problem} />}
    </>
  );
}

/** What everyone has to know before choosing a password. */
export function PasswordAdvice() {
  return (
    <div className="quiet stack">
      <p className="strong">Nobody can open your backups without this password, not even you.</p>
      <p>
        Save it in a password manager and on paper, not only on this PC. Sysel does not keep it and
        does not need it for the daily backups, only for getting files back.
      </p>
    </div>
  );
}

/** Checks or changes the password. */
export function PasswordSettings() {
  const { settings } = useApp();
  if (settings.hasPassword) {
    return (
      <>
        <CheckPassword />
        <ChangePassword />
      </>
    );
  }
  return (
    <p className="muted">
      {settings.config.public_key
        ? 'Your backups open only with the recovery key itself. There is no password for it on this PC.'
        : 'You choose a password when you add the first encrypted backup.'}
    </p>
  );
}

function CheckPassword() {
  const [password, setPassword] = useState('');
  const [right, setRight] = useState(false);
  const { busy, error, run } = useAction();
  return (
    <form
      className="stack"
      onSubmit={(event) => {
        event.preventDefault();
        setRight(false);
        void run(async () => {
          await api.checkPassword(password);
          setRight(true);
          setPassword('');
        });
      }}
    >
      <p>Check now and then that the password you saved is still the right one.</p>
      <div className="row bottom">
        <div className="grow">
          <Field label="My password">
            <input
              type="password"
              required
              autoComplete="off"
              value={password}
              onChange={(event) => setPassword(event.target.value)}
            />
          </Field>
        </div>
        <Button type="submit" disabled={busy}>
          {busy ? 'Checking…' : 'Check'}
        </Button>
      </div>
      {right && <p className="good">✓ This password opens your backups.</p>}
      <Problem text={error} />
    </form>
  );
}

function ChangePassword() {
  const { minPassword } = useApp().settings;
  const [open, setOpen] = useState(false);
  const [old, setOld] = useState('');
  const [value, setValue] = useState(NO_PASSWORD);
  const [changed, setChanged] = useState(false);
  const { busy, error, run } = useAction();
  if (!open) {
    return (
      <div className="stack">
        {changed && (
          <p className="good">
            ✓ The password is changed. It opens your old backups too, on this PC at once and on
            other computers after the next backup.
          </p>
        )}
        <div>
          <Button onClick={() => setOpen(true)}>Change password</Button>
        </div>
      </div>
    );
  }
  const close = () => {
    setOpen(false);
    setOld('');
    setValue(NO_PASSWORD);
  };
  return (
    <form
      className="stack wide"
      onSubmit={(event) => {
        event.preventDefault();
        void run(async () => {
          await api.changePassword(old, value.password);
          setChanged(true);
          close();
        });
      }}
    >
      <Field label="Present password">
        <input
          type="password"
          required
          autoComplete="off"
          value={old}
          onChange={(event) => setOld(event.target.value)}
        />
      </Field>
      <NewPasswordFields value={value} onChange={setValue} />
      <p className="muted">
        Whoever copied your backup disk before can still use the old password with that copy.
      </p>
      <div className="row">
        <Button
          primary
          type="submit"
          disabled={
            busy || passwordProblem(value.password, value.repeated, minPassword) !== undefined
          }
        >
          {busy ? 'Changing…' : 'Change password'}
        </Button>
        <Button onClick={close}>Cancel</Button>
      </div>
      <Problem text={error} />
    </form>
  );
}
