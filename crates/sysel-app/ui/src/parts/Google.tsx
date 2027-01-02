import { useState } from 'react';

import { type Drive, type GoogleDrive, type OnDrive, api } from '../api.ts';
import { Button, Choice, Code, Field, FolderField, Problem } from '../components.tsx';
import { dayAndTime, driveSpace, size } from '../format.ts';
import { useAction, useApp, useLoad } from '../hooks.ts';
import { DiskSpace } from './Charts.tsx';
import type { IconName } from './Icons.tsx';

/** What is on Google Drive, or nothing without an account or while it is not needed. */
export function useDrive(needed = true) {
  const { settings, status } = useApp();
  const account = needed ? settings.googleAccount : null;
  return useLoad<Drive | undefined>(
    () => (account === null ? Promise.resolve(undefined) : api.googleDrive()),
    `${account} ${status.working}`,
  );
}

/** Opens Google's page in the browser and waits until the user is done there. */
export function SignIn({ label = 'Sign in to Google' }: { label?: string }) {
  const { reload, unlock } = useApp();
  const [address, setAddress] = useState<string>();
  const { busy, error, run } = useAction();
  const start = () =>
    run(async () => {
      setAddress(undefined);
      if (!(await unlock())) return;
      await api.googleSignIn(setAddress);
      await reload();
    });
  return (
    <div className="stack">
      {busy ? (
        <>
          <div className="row apart">
            <span>Sign in on the page that opens in your browser. Sysel waits for it.</span>
            <Button onClick={() => void api.stopTask()}>Stop</Button>
          </div>
          {address && (
            <>
              <p className="muted">No page? Open this address yourself:</p>
              <Code text={address} />
            </>
          )}
        </>
      ) : (
        <div>
          <Button onClick={start}>{label}</Button>
        </div>
      )}
      <Problem text={error} />
    </div>
  );
}

/** Where a backup is saved. See `target` for what that means in the settings. */
export function DestinationFields(props: {
  encrypt: boolean;
  drive: GoogleDrive | undefined;
  folder: string;
  onDrive: (drive: GoogleDrive | undefined) => void;
  onFolder: (folder: string) => void;
}) {
  const { googlePossible, googleAccount } = useApp().settings;
  const { encrypt, onDrive } = props;
  const drive = encrypt ? props.drive : undefined;
  const choice = (
    value: GoogleDrive | undefined,
    icon: IconName,
    label: string,
    hint: string,
  ) => (
    <Choice
      name="destination"
      icon={icon}
      label={label}
      hint={hint}
      checked={drive === value}
      disabled={value !== undefined && !encrypt}
      onChoose={() => onDrive(value)}
    />
  );
  return (
    <>
      {(googlePossible || drive) && (
        <>
          {choice(undefined, 'disk', 'A folder', 'Best on another disk. Each backup is one file.')}
          {choice(
            'copy',
            'copies',
            'A folder and Google Drive',
            'The safest choice: one copy near you and one far away.',
          )}
          {choice(
            'only',
            'cloud',
            'Only Google Drive',
            'Backups stay on this PC just until they are uploaded.',
          )}
          {!encrypt && <p className="muted">Google Drive gets only encrypted backups.</p>}
        </>
      )}
      {drive !== 'only' && (
        <FolderField
          label="Save backups in"
          value={props.folder}
          placeholder="E:\Backups"
          hint={googlePossible ? undefined : 'Best on another disk. Each backup is one file.'}
          onChange={props.onFolder}
        />
      )}
      {drive &&
        (googleAccount === null ? (
          <div className="panel stack">
            <AboutAccess />
            <SignIn />
          </div>
        ) : (
          <p className="muted">Google Drive of {googleAccount}</p>
        ))}
    </>
  );
}

function AboutAccess() {
  return (
    <p>
      Sysel sees only the files that it puts on your Google Drive, and never your Google password.
    </p>
  );
}

/** The account, its space, and signing in and out. */
export function GoogleSettings() {
  const { settings, reload } = useApp();
  const { value: drive, error } = useDrive();
  const action = useAction();
  const { googleAccount } = settings;
  if (googleAccount === null) {
    return (
      <>
        <p>Encrypted backups can also be kept on your Google Drive. Choose that in each backup.</p>
        <AboutAccess />
        <SignIn />
      </>
    );
  }
  const signOut = () =>
    action.run(async () => {
      try {
        await api.googleSignOut();
      } finally {
        // This PC forgets the account even if Google could not be told.
        await reload();
      }
    });
  return (
    <>
      <div className="row apart">
        <p className="path">Signed in as {googleAccount}</p>
        <Button disabled={action.busy} onClick={signOut}>
          Sign out
        </Button>
      </div>
      <Problem text={action.error} />
      <Problem text={error} />
      {error && <SignIn label="Sign in again" />}
      {drive && <DriveSpace drive={drive} />}
      <p className="muted">After signing out, the backups on Google Drive stay there.</p>
    </>
  );
}

/** How full Google Drive is. */
export function DriveSpace({ drive }: { drive: Drive }) {
  const space = driveSpace(drive);
  return space.disk ? (
    <DiskSpace {...space} />
  ) : (
    <p>
      <span className="strong">{space.name}</span>: backups {size(space.backups)}, no limit
    </p>
  );
}

/** Lets the user pick any backup on Google Drive, also one of another computer. */
export function PickFromDrive(props: {
  chosen: OnDrive | undefined;
  onChoose: (copy: OnDrive | undefined) => void;
}) {
  const { settings } = useApp();
  const { value: drive, error } = useDrive();
  if (settings.googleAccount === null) {
    return (
      <>
        <AboutAccess />
        <SignIn />
      </>
    );
  }
  if (error) {
    return (
      <>
        <Problem text={error} />
        <SignIn label="Sign in again" />
      </>
    );
  }
  if (!drive) return <p className="muted">Looking on Google Drive…</p>;
  const { copies } = drive;
  if (copies.length === 0) {
    return (
      <p>
        There are no backups of Sysel on the Google Drive of{' '}
        <span className="path">{settings.googleAccount}</span>.
      </p>
    );
  }
  const name = (id: string) => settings.config.jobs.find((job) => job.id === id)?.name ?? id;
  return (
    <Field label="Backup on Google Drive">
      <select
        value={props.chosen?.id ?? ''}
        onChange={(event) => props.onChoose(copies.find((copy) => copy.id === event.target.value))}
      >
        <option value="">Choose one</option>
        {[...new Set(copies.map((copy) => copy.job))].map((job) => (
          <optgroup key={job} label={name(job)}>
            {copies
              .filter((copy) => copy.job === job)
              .map((copy) => (
                <option key={copy.id} value={copy.id}>
                  {dayAndTime(new Date(copy.created))}, {size(copy.size)}
                  {settings.hasPassword && !copy.own && ', from another computer'}
                </option>
              ))}
          </optgroup>
        ))}
      </select>
    </Field>
  );
}
