import { type AppSettings, type Config, api } from '../api.ts';
import {
  Check,
  Page,
  Problem,
  RetentionFields,
  ScheduleFields,
  Section,
} from '../components.tsx';
import { size, spaceNeeded } from '../format.ts';
import { useAction, useApp, useLoad } from '../hooks.ts';
import { GoogleSettings } from '../parts/Google.tsx';
import { LockSettings } from '../parts/Lock.tsx';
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
      <Section title="Password of the backups">
        <div className="panel stack wide">
          <PasswordSettings />
        </div>
      </Section>
      <Section title="Settings password">
        <div className="panel">
          <LockSettings />
        </div>
      </Section>
      {(settings.googlePossible || settings.googleAccount !== null) && (
        <Section title="Google Drive">
          <div className="panel stack wide">
            <GoogleSettings />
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
