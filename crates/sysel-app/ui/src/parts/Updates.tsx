import { useState } from 'react';

import { type Updates, api } from '../api.ts';
import { Button, Check, LinkButton, Problem } from '../components.tsx';
import { useAction, useLoad } from '../hooks.ts';

/** Shows the version, and installs a newer one. */
export function UpdateSettings(props: {
  look: boolean;
  install: boolean;
  onChange: (change: { look_for_updates?: boolean; install_updates?: boolean }) => void;
}) {
  const [latest, setLatest] = useState<Updates>();
  const loaded = useLoad(api.updates);
  const updates = latest ?? loaded.value;
  if (!updates) return <Problem text={loaded.error} />;
  if (!updates.possible) {
    return (
      <p className="muted">
        You have version {updates.version}. This copy was built without updates.
      </p>
    );
  }
  return (
    <>
      <Version updates={updates} onLook={async () => setLatest(await api.lookForUpdate())} />
      <Check
        label="Look for updates once a day"
        hint="This asks GitHub, which then sees your internet address."
        checked={props.look}
        onChange={(look_for_updates) => props.onChange({ look_for_updates })}
      />
      <Check
        label="Install updates by itself while asleep"
        checked={props.install}
        onChange={(install_updates) => props.onChange({ install_updates })}
      />
      <p className="muted">
        An update never interrupts a backup. Your settings and backups stay as they are.
      </p>
    </>
  );
}

function Version(props: { updates: Updates; onLook: () => Promise<void> }) {
  const { version, found } = props.updates;
  const [looked, setLooked] = useState(false);
  const { busy, error, run } = useAction();
  const look = () =>
    run(async () => {
      await props.onLook();
      setLooked(true);
    });
  return (
    <div className="stack">
      <div className="row">
        <div className="grow" aria-live="polite">
          {found ? `Version ${found} is ready. You have ${version}. ` : `You have version ${version}. `}
          {found && (
            <LinkButton onClick={() => run(api.showChanges)}>See what changed</LinkButton>
          )}
          {!found && looked && 'It is the newest one.'}
        </div>
        {found ? (
          <Button primary disabled={busy} onClick={() => run(api.installUpdate)}>
            {busy ? 'Updating…' : 'Update now'}
          </Button>
        ) : (
          <Button disabled={busy} onClick={look}>
            {busy ? 'Looking…' : 'Look now'}
          </Button>
        )}
      </div>
      <Problem text={error} />
    </div>
  );
}

/** A line about a newer version, if there is one. */
export function UpdateHint() {
  const { value } = useLoad(api.updates);
  return value?.found ? (
    <p className="quiet">
      Sysel {value.found} is ready. <a href="#settings">Update in the settings</a>
    </p>
  ) : null;
}
