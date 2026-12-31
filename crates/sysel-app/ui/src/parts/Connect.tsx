import { useState } from 'react';

import { type Connection, type Server, type SshKey, api } from '../api.ts';
import { Button, Choice, Code, Field, Problem } from '../components.tsx';
import { newId } from '../format.ts';
import { useAction, useApp } from '../hooks.ts';

/**
 * Connects to a server and saves it once that works. The user confirms an unknown
 * server by its fingerprint. This is never done for them.
 *
 * It is not a form, because it is also used inside of one.
 */
export function Connect(props: { server?: Server; onDone: (server: Server) => void }) {
  const { settings, reload } = useApp();
  const { servers } = settings.config;
  const [address, setAddress] = useState(props.server?.address ?? '');
  const [port, setPort] = useState(props.server?.port?.toString() ?? '');
  const [keyFile, setKeyFile] = useState(props.server?.key_file);
  const [ownKey, setOwnKey] = useState<SshKey>();
  const [connection, setConnection] = useState<Connection>();
  const { busy, error, run } = useAction();

  const server = (): Server => {
    const known = props.server ?? servers.find((server) => server.address === address.trim());
    const host = address.trim().split('@').at(-1) ?? '';
    return {
      id: known?.id ?? newId(host, servers.map((server) => server.id)),
      address: address.trim(),
      port: port === '' ? undefined : Number(port),
      key_file: keyFile,
    };
  };
  const connect = async () => {
    setConnection(undefined);
    const tried = server();
    const connection = await api.connect(tried);
    setConnection(connection);
    if (connection.kind === 'ready') {
      await api.saveServer(tried);
      await reload();
      props.onDone(tried);
    }
  };
  /** An answer belongs to the values that were tried. */
  const change = (set: () => void) => {
    set();
    setConnection(undefined);
  };
  const connectOnEnter = (event: React.KeyboardEvent) => {
    if (event.key === 'Enter') {
      event.preventDefault();
      if (!busy) void run(connect);
    }
  };

  return (
    <div className="stack wide">
      <div className="row top">
        <div className="grow">
          <Field label="Address">
            <input
              type="text"
              value={address}
              placeholder="you@your-server.com"
              spellCheck={false}
              onKeyDown={connectOnEnter}
              onChange={(event) => change(() => setAddress(event.target.value))}
            />
          </Field>
        </div>
        <Field label="Port, if not 22" short>
          <input
            type="number"
            min={1}
            max={65535}
            value={port}
            onKeyDown={connectOnEnter}
            onChange={(event) => change(() => setPort(event.target.value))}
          />
        </Field>
      </div>
      <fieldset>
        <legend>Sign in with</legend>
        <Choice
          name="key"
          label="An SSH key already on this PC"
          hint="It must work without a password. Sysel never asks for one."
          checked={keyFile === undefined}
          onChoose={() => change(() => setKeyFile(undefined))}
        />
        <Choice
          name="key"
          label="A new key that Sysel makes for this"
          hint="You add it to the server once."
          checked={keyFile !== undefined}
          onChoose={() =>
            run(async () => {
              const key = await api.sshKey();
              change(() => {
                setOwnKey(key);
                setKeyFile(key.file);
              });
            })
          }
        />
        {ownKey && keyFile === ownKey.file && (
          <div className="quiet stack">
            <p>Sign in to the server the way you usually do and run this there:</p>
            <Code
              text={`mkdir -p -m 700 ~/.ssh && echo '${ownKey.line}' >> ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys`}
            />
            <p className="muted path">
              Whoever has the file {ownKey.file} can sign in to the server, so keep it on this PC.
            </p>
          </div>
        )}
      </fieldset>
      {connection?.kind === 'stranger' ? (
        <Stranger
          address={address}
          connection={connection}
          busy={busy}
          onTrust={() =>
            run(async () => {
              await api.trust(connection.fingerprint);
              await connect();
            })
          }
          onRefuse={() => setConnection(undefined)}
        />
      ) : (
        <div>
          <Button primary disabled={busy || address.trim() === ''} onClick={() => run(connect)}>
            {busy ? 'Connecting…' : 'Connect'}
          </Button>
        </div>
      )}
      {connection?.kind === 'ready' && <p className="good">✓ Connected</p>}
      {connection?.kind === 'refused' && (
        <Problem
          text={
            keyFile === undefined
              ? 'The server did not accept any key of this PC. If your key has a password, let Sysel make a new one.'
              : 'The server does not know this key yet. Run the command on the server first, as the same user as in the address.'
          }
        />
      )}
      <Problem text={error} />
    </div>
  );
}

function Stranger(props: {
  address: string;
  connection: Extract<Connection, { kind: 'stranger' }>;
  busy: boolean;
  onTrust: () => void;
  onRefuse: () => void;
}) {
  const { key, fingerprint } = props.connection;
  // `ecdsa-sha2-nistp256` is in a file called `ssh_host_ecdsa_key`.
  const file = /ed25519|ecdsa|rsa/.exec(key)?.[0] ?? '*';
  return (
    <div className="panel stack" role="alert">
      <h2>Is this really your server?</h2>
      <p>
        This PC has not connected to <span className="path">{props.address}</span> before. The
        server that answered has this fingerprint:
      </p>
      <Code text={fingerprint} />
      <p>
        Compare it with the real one. Your provider may show it, or run this on the server, signed
        in another way than from this PC:
      </p>
      <Code text={`ssh-keygen -lf /etc/ssh/ssh_host_${file}_key.pub`} />
      <p className="muted">
        If it differs, something else is answering in its place. Nothing has been sent to it so far.
      </p>
      <div className="row">
        <Button disabled={props.busy} onClick={props.onTrust}>
          It is the same, trust this server
        </Button>
        <Button disabled={props.busy} onClick={props.onRefuse}>
          It is different, stop
        </Button>
      </div>
    </div>
  );
}
