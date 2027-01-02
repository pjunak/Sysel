import type { Job } from '../api.ts';
import { RetentionFields, ScheduleFields, Switch } from '../components.tsx';
import { keeps, rhythm } from '../format.ts';
import { useApp } from '../hooks.ts';

/** When one backup runs and how many copies it keeps, if not as in the settings. */
export function Rules(props: { job: Job; onChange: (part: Partial<Job>) => void }) {
  const { config } = useApp().settings;
  const { job, onChange } = props;
  return (
    <>
      <Switch
        label="Run at its own time"
        hint={job.schedule ? undefined : `Otherwise as in Settings: ${rhythm(config.schedule)}.`}
        checked={job.schedule !== undefined}
        onChange={(own) => onChange({ schedule: own ? config.schedule : undefined })}
      />
      {job.schedule && (
        <ScheduleFields value={job.schedule} onChange={(schedule) => onChange({ schedule })} />
      )}
      <Switch
        label="Keep its own number of copies"
        hint={job.retention ? undefined : `Otherwise as in Settings: ${keeps(config.retention)}.`}
        checked={job.retention !== undefined}
        onChange={(own) => onChange({ retention: own ? config.retention : undefined })}
      />
      {job.retention && (
        <RetentionFields value={job.retention} onChange={(retention) => onChange({ retention })} />
      )}
    </>
  );
}
