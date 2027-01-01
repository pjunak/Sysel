import { useEffect } from 'react';

import { api } from './api.ts';
import { Button, Logo, Page, Problem } from './components.tsx';
import { AppContext, useApp, useLoad, usePage, useStatus } from './hooks.ts';
import { Backups } from './pages/Backups.tsx';
import { Edit } from './pages/Edit.tsx';
import { History } from './pages/History.tsx';
import { Overview } from './pages/Overview.tsx';
import { Servers } from './pages/Servers.tsx';
import { Settings } from './pages/Settings.tsx';
import { Setup } from './pages/Setup.tsx';

/** Looking at what happens is kept apart from changing it. */
const GROUPS = [
  {
    title: 'Monitor',
    pages: [
      { id: 'overview', title: 'Overview' },
      { id: 'history', title: 'History' },
    ],
  },
  {
    title: 'Set up',
    pages: [
      { id: 'backups', title: 'Backups' },
      { id: 'servers', title: 'Servers' },
      { id: 'settings', title: 'Settings' },
    ],
  },
];
/** The entries for pages that have none of their own. */
const PARENTS: Record<string, string> = { '': 'overview', edit: 'backups', setup: 'backups' };

export function App() {
  const status = useStatus();
  const settings = useLoad(api.settings);
  const [page = '', id] = usePage().split('/');
  const current = PARENTS[page] ?? page;

  let content = null;
  if (settings.error) {
    content = <Broken error={settings.error} retry={settings.reload} />;
  } else if (settings.value && status) {
    const app = { settings: settings.value, status, reload: settings.reload };
    content = (
      <AppContext value={app}>
        <CurrentPage page={page} id={id} />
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
            <div className="group-title">{group.title}</div>
            {group.pages.map(({ id, title }) => (
              <a key={id} href={`#${id}`} aria-current={id === current ? 'page' : undefined}>
                {title}
              </a>
            ))}
          </div>
        ))}
      </nav>
      <main className="page">{content}</main>
    </div>
  );
}

function CurrentPage({ page, id }: { page: string; id: string | undefined }) {
  switch (page) {
    case 'backups':
      return <Backups />;
    case 'edit':
      return <Edit key={id} id={id} />;
    case 'history':
      return <History />;
    case 'servers':
      return <Servers />;
    case 'settings':
      return <Settings />;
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
