import { type Job, api } from '../api.ts';
import { type Kept, kept } from '../format.ts';
import { useApp, useLoad } from '../hooks.ts';
import { useDrive } from './Google.tsx';

/** The copies that there are of each backup, and the space that they take. */
export function useKept() {
  const { settings, status } = useApp();
  // They change when a backup starts or ends.
  const usage = useLoad(api.usage, status.working);
  const drive = useDrive(settings.config.jobs.some((job) => job.google_drive));
  /** Newest first. Nothing while it is not known. */
  const copies = ({ id, google_drive }: Job): Kept[] | undefined => {
    const here = usage.value?.find((usage) => usage.job === id)?.copies;
    const there = drive.value?.copies.filter((copy) => copy.job === id && copy.own);
    // Without an answer from Google it would look as if there were none.
    if (!here || (google_drive === 'only' && !there)) return undefined;
    return kept(here, there ?? []);
  };
  const reload = async () => {
    await Promise.all([usage.reload(), drive.reload()]);
  };
  return { copies, usage, drive, reload };
}
