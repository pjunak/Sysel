import type { Job } from '../api.ts';
import { Labelled } from '../components.tsx';
import { origin } from '../format.ts';
import { useApp } from '../hooks.ts';
import { Icon } from './Icons.tsx';

/** From where to where a backup goes. */
export function Way({ job }: { job: Job }) {
  return (
    <div className="way">
      <From job={job} />
      <Icon name="arrow" />
      <span className="hidden">to</span>
      <To job={job} />
    </div>
  );
}

/** Where the files come from. */
export function From({ job }: { job: Job }) {
  const { config } = useApp().settings;
  return (
    <Labelled icon={job.source.kind === 'server' ? 'server' : 'folder'}>
      {origin(job, config)}
    </Labelled>
  );
}

/** Where the copies are. */
export function To({ job: { destination, google_drive } }: { job: Job }) {
  return (
    <>
      {google_drive !== 'only' && <Labelled icon="disk">{destination}</Labelled>}
      {google_drive && <Labelled icon="cloud">Google Drive</Labelled>}
    </>
  );
}
