import { api } from './api.ts';
import { Button, Logo, Page, Problem } from './components.tsx';
import { AppContext, useApp, useLoad, usePage, useStatus } from './hooks.ts';
import { Backups } from './pages/Backups.tsx';
import { Edit } from './pages/Edit.tsx';
import { History } from './pages/History.tsx';
import { Overview } from './pages/Overview.tsx';
import { Settings } from './pages/Settings.tsx';
import { Setup } from './pages/Setup.tsx';

const PAGES = [
  { id: 'overview', title: 'Overview' },
  { id: 'backups', title: 'What to back up' },
  { id: 'history', title: 'History' },
  { id: 'settings', title: 'Settings' },
];

export function App() {
  const status = useStatus();
  const settings = useLoad(api.settings);
  const [page = '', id] = usePage().split('/');
  // Pages without an entry of their own belong to "What to back up".
  const current = PAGES.some((entry) => entry.id === page) ? page : page ? 'backups' : 'overview';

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
        {PAGES.map(({ id, title }) => (
          <a key={id} href={`#${id}`} aria-current={id === current ? 'page' : undefined}>
            {title}
          </a>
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
    case 'settings':
      return <Settings />;
    default:
      return <Start />;
  }
}

/** The overview, or the setup as long as there is nothing to look at. */
function Start() {
  return useApp().settings.config.jobs.length > 0 ? <Overview /> : <Setup />;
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
