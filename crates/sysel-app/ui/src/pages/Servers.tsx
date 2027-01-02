import { useState } from 'react';

import { type Server, api } from '../api.ts';
import { Button, Labelled, Page, Problem } from '../components.tsx';
import { useAction, useApp } from '../hooks.ts';
import { Connect } from '../parts/Connect.tsx';

/** The servers that backups can fetch from. */
export function Servers() {
  const { servers } = useApp().settings.config;
  const [adding, setAdding] = useState(false);
  return (
    <Page
      title="Servers"
      intro="Where Sysel fetches files from over SSH. It only reads, and installs nothing there."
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
  const { settings, reload, say } = useApp();
  const [open, setOpen] = useState(false);
  const { error, run } = useAction();
  const users = settings.config.jobs.filter(
    ({ source }) => source.kind === 'server' && source.server === server.id,
  );
  const remove = () =>
    run(async () => {
      await api.removeServer(server.id);
      say(`${server.address} removed`);
      await reload();
    });
  return (
    <div className="stack">
      <div className="row">
        <div className="grow stack tight">
          <Labelled icon="server">
            <span className="strong">{server.address}</span>
          </Labelled>
          <p className="path">
            {users.length > 0
              ? `Used by ${users.map((job) => job.name).join(', ')}.`
              : 'No backup uses it.'}
          </p>
          <p className="muted path">
            {server.key_file === undefined
              ? 'Signs in with an SSH key that this PC uses already.'
              : server.key_file === settings.sshKeyFile
                ? 'Signs in with a key that only Sysel uses.'
                : `Signs in with ${server.key_file}.`}
          </p>
        </div>
        <Button aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? 'Close' : 'Test or change'}
        </Button>
        {users.length === 0 && <Button onClick={remove}>Remove</Button>}
      </div>
      {open && <Connect server={server} onDone={() => say('Connected and saved')} />}
      <Problem text={error} />
    </div>
  );
}
