import { useState } from 'react';

import { type AppSettings, type Config, type Server, api } from '../api.ts';
import {
  Button,
  Check,
  Page,
  Problem,
  RetentionFields,
  ScheduleFields,
  Section,
} from '../components.tsx';
import { size, spaceNeeded } from '../format.ts';
import { useAction, useApp, useLoad } from '../hooks.ts';
import { Connect } from '../parts/Connect.tsx';
import { PasswordSettings } from '../parts/Password.tsx';
import { UpdateSettings } from '../parts/Updates.tsx';

/** Every change is saved at once. */
export function Settings() {
  const { settings, status, reload } = useApp();
  const { schedule, retention, app } = settings.config;
  const history = useLoad(api.history, status.working);
  const space = spaceNeeded(settings.config, history.value ?? []);
  const { error, run } = useAction();

  const change = (part: Partial<Pick<Config, 'schedule' | 'retention' | 'app'>>) =>
    run(async () => {
      await api.saveGeneral({ schedule, retention, app, ...part });
      await reload();
    });
  const changeApp = (part: Partial<AppSettings>) => change({ app: { ...app, ...part } });

  return (
    <Page title="Settings">
      <Problem text={error} />
      <Section title="When to run">
        <div className="panel stack wide">
          <ScheduleFields value={schedule} onChange={(schedule) => change({ schedule })} />
          <Check
            label="Hold backups while a full-screen game or film is running"
            checked={app.wait_for_full_screen}
            onChange={(wait_for_full_screen) => changeApp({ wait_for_full_screen })}
          />
          <Check
            label="Pause"
            hint="Nothing starts on its own until you turn this off."
            checked={status.paused}
            onChange={(paused) => run(() => api.pause(paused))}
          />
        </div>
      </Section>
      <Section title="What to keep">
        <div className="panel stack wide">
          <RetentionFields value={retention} onChange={(retention) => change({ retention })} />
          {space !== undefined && (
            <p className="muted">
              If your backups stay as large as they are now, that is {size(space)} at most.
            </p>
          )}
        </div>
      </Section>
      <Section title="Password">
        <div className="panel stack wide">
          <PasswordSettings />
        </div>
      </Section>
      {settings.config.servers.length > 0 && (
        <Section title="Servers">
          <div className="panel list">
            {settings.config.servers.map((server) => (
              <ServerRow key={server.id} server={server} />
            ))}
          </div>
        </Section>
      )}
      <Section title="Updates">
        <div className="panel stack wide">
          <UpdateSettings app={app} onChange={changeApp} />
        </div>
      </Section>
      <Section title="App">
        <div className="panel stack wide">
          <Check
            label="Start with Windows, in the tray"
            checked={settings.startsWithWindows}
            onChange={(start) =>
              run(async () => {
                await api.startWithWindows(start);
                await reload();
              })
            }
          />
          <Check
            label="Tell me when a backup fails"
            checked={app.notify_failure}
            onChange={(notify_failure) => changeApp({ notify_failure })}
          />
          <Check
            label="Tell me when a backup succeeds"
            checked={app.notify_success}
            onChange={(notify_success) => changeApp({ notify_success })}
          />
        </div>
      </Section>
    </Page>
  );
}

function ServerRow({ server }: { server: Server }) {
  const { settings, reload } = useApp();
  const [open, setOpen] = useState(false);
  const { error, run } = useAction();
  const used = settings.config.jobs.some(
    ({ source }) => source.kind === 'server' && source.server === server.id,
  );
  const remove = () =>
    run(async () => {
      await api.removeServer(server.id);
      await reload();
    });
  return (
    <div className="stack">
      <div className="row">
        <div className="grow">
          <div className="strong path">{server.address}</div>
          <div className="muted">
            {server.key_file
              ? 'Signs in with a key file. No password is stored.'
              : 'Signs in with the SSH key of this PC. No password is stored.'}
          </div>
        </div>
        <Button aria-expanded={open} onClick={() => setOpen(!open)}>
          Test or change
        </Button>
        {!used && <Button onClick={remove}>Remove</Button>}
      </div>
      {open && <Connect server={server} onDone={() => undefined} />}
      <Problem text={error} />
    </div>
  );
}
