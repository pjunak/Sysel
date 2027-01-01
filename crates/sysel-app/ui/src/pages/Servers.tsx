import { useState } from 'react';

import { type Server, api } from '../api.ts';
import { Button, Page, Problem } from '../components.tsx';
import { useAction, useApp } from '../hooks.ts';
import { Connect } from '../parts/Connect.tsx';

/** The servers that backups can fetch from. */
export function Servers() {
  const { servers } = useApp().settings.config;
  const [adding, setAdding] = useState(false);
  return (
    <Page
      title="Servers"
      intro={<p className="intro muted">Sysel only reads from them. Nothing is installed there.</p>}
      actions={
        !adding && (
          <Button primary onClick={() => setAdding(true)}>
            Add a server
          </Button>
        )
      }
    >
      {adding && (
        <section className="panel stack wide" aria-label="Add a server">
          <div className="row apart">
            <h2>Add a server</h2>
            <Button onClick={() => setAdding(false)}>Cancel</Button>
          </div>
          <Connect onDone={() => setAdding(false)} />
        </section>
      )}
      {servers.length > 0 ? (
        <div className="panel list">
          {servers.map((server) => (
            <ServerRow key={server.id} server={server} />
          ))}
        </div>
      ) : (
        !adding && (
          <p className="muted">There are none. You only need one to back up files that are on it.</p>
        )
      )}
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
          <div className="muted path">
            {server.key_file === undefined
              ? 'Signs in with an SSH key that this PC uses already.'
              : server.key_file === settings.sshKeyFile
                ? 'Signs in with a key that only Sysel uses.'
                : `Signs in with ${server.key_file}.`}
          </div>
        </div>
        <Button aria-expanded={open} onClick={() => setOpen(!open)}>
          Test or change the key
        </Button>
        {!used && <Button onClick={remove}>Remove</Button>}
      </div>
      {open && <Connect server={server} onDone={() => undefined} />}
      <Problem text={error} />
    </div>
  );
}
