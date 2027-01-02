import type { ReactNode } from 'react';

import { type AppSettings, type Config, api } from '../api.ts';
import {
  Page,
  Problem,
  RetentionFields,
  ScheduleFields,
  Section,
  Switch,
  Tabs,
} from '../components.tsx';
import { size, spaceNeeded } from '../format.ts';
import { useAction, useApp, useLoad } from '../hooks.ts';
import { GoogleSettings } from '../parts/Google.tsx';
import { LockSettings } from '../parts/Lock.tsx';
import { PasswordSettings } from '../parts/Password.tsx';
import { UpdateSettings } from '../parts/Updates.tsx';

/** Every change is saved at once. `tab` is the part that is shown. */
export function Settings({ tab = 'schedule' }: { tab: string | undefined }) {
  const { settings, status, reload, say } = useApp();
  const { schedule, retention, app } = settings.config;
  const history = useLoad(api.history, status.working);
  const space = spaceNeeded(settings.config, history.value ?? []);
  const { error, run } = useAction();

  const save = (action: () => Promise<void>) =>
    run(async () => {
      await action();
      await reload();
      say('Saved');
    });
  const change = (part: Partial<Pick<Config, 'schedule' | 'retention' | 'app'>>) =>
    save(() => api.saveGeneral({ schedule, retention, app, ...part }));
  const changeApp = (part: Partial<AppSettings>) => change({ app: { ...app, ...part } });

  const tabs: { id: string; title: string; content: ReactNode }[] = [
    {
      id: 'schedule',
      title: 'Time and copies',
      content: (
        <>
          <p className="muted">
            These apply to every backup that has no rules of its own. Set those when you edit one.
          </p>
          <Section title="When to back up">
            <div className="panel stack wide">
              <ScheduleFields value={schedule} onChange={(schedule) => change({ schedule })} />
              <Switch
                label="Wait while a full-screen game or film is running"
                hint="The backup starts when it is closed."
                checked={app.wait_for_full_screen}
                onChange={(wait_for_full_screen) => changeApp({ wait_for_full_screen })}
              />
              <Switch
                label="Pause all backups"
                hint="Nothing starts on its own until you turn this off."
                checked={status.paused}
                onChange={(paused) => run(() => api.pause(paused))}
              />
            </div>
          </Section>
          <Section title="How far back copies go">
            <div className="panel stack wide">
              <RetentionFields value={retention} onChange={(retention) => change({ retention })} />
              {space !== undefined && (
                <p>
                  If your backups stay as large as they are now, they take {size(space)} at most.
                </p>
              )}
            </div>
          </Section>
        </>
      ),
    },
    {
      id: 'passwords',
      title: 'Passwords',
      content: (
        <>
          <Section title="Password of the backups">
            <div className="panel stack wide">
              <PasswordSettings />
            </div>
          </Section>
          <Section title="Password of the settings">
            <div className="panel">
              <LockSettings />
            </div>
          </Section>
        </>
      ),
    },
    ...(settings.googlePossible || settings.googleAccount !== null
      ? [
          {
            id: 'google',
            title: 'Google Drive',
            content: (
              <div className="panel stack wide">
                <GoogleSettings />
              </div>
            ),
          },
        ]
      : []),
    {
      id: 'app',
      title: 'Start and messages',
      content: (
        <div className="panel list">
          <Switch
            label="Start with Windows"
            hint="Sysel waits in the tray. Without this, backups run only while you have it open."
            checked={settings.startsWithWindows}
            onChange={(start) => save(() => api.startWithWindows(start))}
          />
          <Switch
            label="Tell me when a backup fails"
            checked={app.notify_failure}
            onChange={(notify_failure) => changeApp({ notify_failure })}
          />
          <Switch
            label="Tell me when a backup succeeds"
            checked={app.notify_success}
            onChange={(notify_success) => changeApp({ notify_success })}
          />
        </div>
      ),
    },
    {
      id: 'updates',
      title: 'Updates',
      content: (
        <div className="panel stack wide">
          <UpdateSettings app={app} onChange={changeApp} />
        </div>
      ),
    },
  ];
  const shown = tabs.find(({ id }) => id === tab) ?? tabs[0];

  return (
    <Page title="Settings" intro="Changes are saved at once.">
      <Tabs
        label="Settings"
        tabs={tabs.map(({ id, title }) => ({ href: `#settings/${id}`, title }))}
        current={`#settings/${shown?.id}`}
      />
      <Problem text={error} />
      {shown?.content}
    </Page>
  );
}
