import { useEffect, useRef, useState } from 'react';

import { api } from './api.ts';
import { Button, Labelled, Logo, Page, Problem } from './components.tsx';
import { AppContext, useApp, useLoad, usePage, useStatus } from './hooks.ts';
import { Backups } from './pages/Backups.tsx';
import { Edit } from './pages/Edit.tsx';
import { History } from './pages/History.tsx';
import { Overview } from './pages/Overview.tsx';
import { Restore } from './pages/Restore.tsx';
import { Servers } from './pages/Servers.tsx';
import { Settings } from './pages/Settings.tsx';
import { Setup } from './pages/Setup.tsx';
import { Icon, type IconName } from './parts/Icons.tsx';
import { LockedPage, UnlockDialog } from './parts/Lock.tsx';
import { UpdateLink } from './parts/Updates.tsx';

/** Looking at what happens is kept apart from changing it. */
const GROUPS: { title: string; pages: { id: string; title: string; icon: IconName }[] }[] = [
  {
    title: 'Monitor',
    pages: [
      { id: 'overview', title: 'Overview', icon: 'home' },
      { id: 'restore', title: 'Get files back', icon: 'restore' },
      { id: 'history', title: 'History', icon: 'history' },
    ],
  },
  {
    title: 'Set up',
    pages: [
      { id: 'backups', title: 'Backups', icon: 'backups' },
      { id: 'servers', title: 'Servers', icon: 'server' },
      { id: 'settings', title: 'Settings', icon: 'settings' },
    ],
  },
];
/** What needs the settings password, if there is one. */
const SETUP = ['backups', 'servers', 'settings'];
/** The entries for pages that have none of their own. */
const PARENTS: Record<string, string> = { '': 'overview', edit: 'backups', setup: 'backups' };

export function App() {
  const status = useStatus();
  const settings = useLoad(api.settings);
  const [page = '', ...rest] = usePage().split('/');
  const current = PARENTS[page] ?? page;

  const reload = settings.reload;
  // Answers whoever is waiting for the password.
  const [waiting, setWaiting] = useState<(unlocked: boolean) => void>();
  const unlock = () =>
    settings.value?.locked
      ? new Promise<boolean>((resolve) => setWaiting(() => resolve))
      : Promise.resolve(true);
  const unlocked = async (unlocked: boolean) => {
    setWaiting(undefined);
    if (unlocked) await reload();
    waiting?.(unlocked);
  };
  const lock = async () => {
    await api.lockSettings();
    await reload();
  };
  const locked = settings.value?.locked ?? false;
  const [said, say] = useSaid();

  let content = null;
  if (settings.error) {
    content = <Broken error={settings.error} retry={reload} />;
  } else if (settings.value && status) {
    const app = { settings: settings.value, status, reload, unlock, say };
    content = (
      <AppContext value={app}>
        {locked && SETUP.includes(current) ? <LockedPage /> : <CurrentPage page={page} rest={rest} />}
        {waiting && <UnlockDialog onDone={unlocked} />}
      </AppContext>
    );
  }
  return (
    <div className="app">
      <nav className="navigation" aria-label="Main">
        <div className="brand">
          <Logo />
          Sysel
        </div>
        {GROUPS.map((group) => (
          <div key={group.title} className="group" role="group" aria-label={group.title}>
            {group.pages.map(({ id, title, icon }) => (
              <a key={id} href={`#${id}`} aria-current={id === current ? 'page' : undefined}>
                <Icon name={icon} />
                {title}
              </a>
            ))}
          </div>
        ))}
        <div className="group last">
          <UpdateLink />
          {settings.value?.hasSettingsPassword &&
            (locked ? (
              <Labelled icon="lock" tone="muted">
                Settings are locked
              </Labelled>
            ) : (
              <Button onClick={() => void lock()}>
                <Icon name="unlocked" />
                Lock settings
              </Button>
            ))}
        </div>
      </nav>
      <main className="page">{content}</main>
      <div className="said" role="status">
        {said}
      </div>
    </div>
  );
}

/** Words that stay for a moment. */
function useSaid() {
  const [said, setSaid] = useState('');
  const timer = useRef<number>(undefined);
  const say = (words: string) => {
    clearTimeout(timer.current);
    setSaid(words);
    timer.current = window.setTimeout(() => setSaid(''), 2500);
  };
  return [said, say] as const;
}

/** `rest` is what follows in the address, such as the backup to show. */
function CurrentPage({ page, rest }: { page: string; rest: string[] }) {
  const id = rest[0];
  switch (page) {
    case 'backups':
      return <Backups />;
    case 'edit':
      return <Edit key={id} id={id} />;
    case 'history':
      return <History key={rest.join()} shown={rest.join('/')} />;
    case 'restore':
      return <Restore id={id} />;
    case 'servers':
      return <Servers />;
    case 'settings':
      return <Settings tab={id} />;
    case 'setup':
      return <FirstBackup />;
    default:
      return <Overview />;
  }
}

/** The guided setup. Once it has done its work, the overview takes over. */
function FirstBackup() {
  const done = useApp().settings.config.jobs.length > 0;
  useEffect(() => {
    // Replaced, so that Back does not lead here again.
    if (done) location.replace('#overview');
  }, [done]);
  return done ? null : <Setup />;
}

/** Shown instead of every page while the settings file cannot be used. */
function Broken({ error, retry }: { error: string; retry: () => Promise<void> }) {
  return (
    <Page title="The settings cannot be read">
      <Problem text={error} />
      <p>Sysel makes no backups until this is repaired. Your old backups are not affected.</p>
      <div className="row">
        <Button primary onClick={() => void retry()}>
          Try again
        </Button>
        <Button onClick={() => void api.showSettingsFile()}>Show the settings file</Button>
      </div>
    </Page>
  );
}
