// Turns data into words. Nothing here touches the screen, so it can be tested.

import type {
  Config,
  Copy,
  Drive,
  GoogleDrive,
  Job,
  OnDrive,
  Retention,
  RunRecord,
  Schedule,
  Step,
  Usage,
} from './api.ts';

/** A size for people, such as `1.4 GB`. The app counts the same way. */
export function size(bytes: number): string {
  if (bytes < 1000) return `${bytes} B`;
  const units = ['kB', 'MB', 'GB', 'TB'];
  let value = bytes / 1000;
  let unit = 0;
  while (value >= 999.95 && unit < units.length - 1) {
    value /= 1000;
    unit += 1;
  }
  return `${value.toFixed(1)} ${units[unit]}`;
}

export function count(number: number, one: string, many = `${one}s`): string {
  return `${number.toLocaleString('en')} ${number === 1 ? one : many}`;
}

function midnight(date: Date): Date {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate());
}

/** The day in words, such as `Yesterday` or `24 Dec`. */
export function day(date: Date, now = new Date()): string {
  const days = Math.round((midnight(now).getTime() - midnight(date).getTime()) / 86_400_000);
  if (days === 0) return 'Today';
  if (days === 1) return 'Yesterday';
  // In January, everyone knows which December is meant.
  const year = days < 180 || date.getFullYear() === now.getFullYear() ? undefined : 'numeric';
  return date.toLocaleDateString('en-GB', { day: 'numeric', month: 'short', year });
}

export function time(date: Date): string {
  return date.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' });
}

export function dayAndTime(date: Date, now = new Date()): string {
  return `${day(date, now)} at ${time(date)}`;
}

/** How long something took, such as `3 min`. */
export function duration(record: RunRecord): string {
  const seconds = Math.max(0, Date.parse(record.finished) - Date.parse(record.started)) / 1000;
  if (seconds < 60) return `${Math.max(1, Math.round(seconds))} s`;
  const minutes = Math.round(seconds / 60);
  return minutes < 60 ? `${minutes} min` : `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

export function result(record: RunRecord): string {
  switch (record.result) {
    case 'done':
      return `Saved and checked, ${size(record.size)}`;
    case 'failed':
      return `Failed. ${record.reason}`;
    case 'stopped':
      return 'Stopped';
  }
}

export function step(step: Step): string {
  switch (step.kind) {
    case 'starting':
      return 'Starting.';
    case 'copying':
      return `Reading ${step.folder || 'files'}, ${size(step.bytes)} so far.`;
    case 'checking':
      return `Checking, ${size(step.bytes)} of ${size(step.total)}.`;
    case 'uploading':
      return `Uploading, ${size(step.bytes)} of ${size(step.total)}.`;
    case 'downloading':
      return `Downloading, ${size(step.bytes)} of ${size(step.total)}.`;
  }
}

/**
 * The most space that all kept backups will take, if they stay as large as the last
 * ones. Nothing if one of them has never been made.
 */
export function spaceNeeded(config: Config, records: RunRecord[]): number | undefined {
  let bytes = 0;
  for (const job of config.jobs) {
    const last = records.find((record) => record.job === job.id && record.result === 'done');
    if (last?.result !== 'done') return undefined;
    const { daily, weekly, monthly } = job.retention ?? config.retention;
    bytes += last.size * Math.max(1, daily + weekly + monthly);
  }
  return bytes || undefined;
}

/** When backups run, such as `every day at 20:00`. */
export function rhythm({ every_days, time }: Schedule): string {
  const days = every_days === 1 ? 'every day' : `every ${every_days} days`;
  return `${days} at ${time.slice(0, 5)}`;
}

/** The first letter as at the start of a sentence. */
export function capital(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/** How many copies are kept, and so for how long. */
export function keeps({ daily, weekly, monthly }: Retention): string {
  const parts = [
    daily > 0 && count(daily, 'day'),
    weekly > 0 && count(weekly, 'week'),
    monthly > 0 && count(monthly, 'month'),
  ].filter((part) => part !== false);
  // The newest one always stays, whatever the rules say.
  if (parts.length === 0) return 'only the newest copy';
  const last = parts.pop();
  const list = parts.length > 0 ? `${parts.join(', ')} and ${last}` : last;
  return `one copy for each of the last ${list}`;
}

/** Where the files of a backup come from. */
export function origin(job: Job, config: Config): string {
  const { source } = job;
  if (source.kind === 'local') return source.folder;
  const server = config.servers.find((server) => server.id === source.server);
  return `${server?.address ?? source.server}, ${source.folder}`;
}

/** Where the copies of a backup are. */
export function savedTo({ destination, google_drive }: Job): string {
  if (google_drive === 'only') return 'Google Drive';
  return google_drive === 'copy' ? `${destination} and Google Drive` : destination;
}

/** The user's choice of a destination, the way the settings store it. */
export function target(
  choice: { encrypt: boolean; drive: GoogleDrive | undefined; folder: string },
  waitingFolder: string,
): Pick<Job, 'destination' | 'google_drive'> {
  const google_drive = choice.encrypt ? choice.drive : undefined;
  const destination = google_drive === 'only' ? waitingFolder : choice.folder.trim();
  return { destination, google_drive };
}

export interface Day {
  date: Date;
  state: 'saved' | 'failed' | 'nothing';
  label: string;
}

/** What happened on each of the last days, oldest first. `records` are newest first. */
export function lastDays(records: RunRecord[], days: number, now = new Date()): Day[] {
  return Array.from({ length: days }, (_, index) => {
    const date = midnight(now);
    date.setDate(date.getDate() - (days - 1 - index));
    const ofDay = records.filter(
      (record) => midnight(new Date(record.started)).getTime() === date.getTime(),
    );
    // What counts is how each backup ended that day, not every single try.
    const last = [...new Set(ofDay.map((record) => record.job))].map((job) =>
      ofDay.find((record) => record.job === job),
    );
    const failed = last.some((record) => record?.result === 'failed');
    const saved = last.some((record) => record?.result === 'done');
    const state = failed ? 'failed' : saved ? 'saved' : 'nothing';
    const words = { failed: 'a backup failed', saved: 'backed up', nothing: 'no backup' }[state];
    return { date, state, label: `${day(date, now)}: ${words}` };
  });
}

/** The same days in a sentence. */
export function daysInWords(days: Day[], now = new Date()): string {
  const saved = days.filter((day) => day.state === 'saved').length;
  const failed = days.filter((day) => day.state === 'failed');
  if (saved + failed.length === 0) return `Nothing ran in the last ${days.length} days.`;
  const good = `Backups worked on ${saved} of the last ${days.length} days.`;
  if (failed.length === 0) return good;
  const names = failed.map(({ date }) => {
    const name = day(date, now);
    return /^\d/.test(name) ? `on ${name}` : name.toLowerCase();
  });
  const last = names.pop();
  const list = names.length > 0 ? `${names.join(', ')} and ${last}` : last;
  return `${good} A backup failed ${list}.`;
}

export interface DiskUse {
  name: string;
  /** What the backups of Sysel take. */
  backups: number;
  /** Nothing if the disk is not connected. */
  disk: Usage['disk'];
}

/** Used and free space on each disk that holds backups. */
export function disks(usage: Usage[], jobs: Job[]): DiskUse[] {
  const disks = new Map<string, DiskUse>();
  for (const { job, copies, disk } of usage) {
    const found = jobs.find((other) => other.id === job);
    // What waits for Google Drive is gone in a moment.
    if (!found || found.google_drive === 'only') continue;
    const folder = found.destination;
    const name = /^[a-z]:/i.exec(folder)?.[0].toUpperCase() ?? folder;
    const backups = (disks.get(name)?.backups ?? 0) + total(copies);
    disks.set(name, { name, backups, disk });
  }
  return [...disks.values()];
}

/** The same for Google Drive. Nothing about the disk if the account has no limit. */
export function driveSpace({ used, total: limit, copies }: Drive): DiskUse {
  const disk = limit === null ? null : { free: Math.max(0, limit - used), total: limit };
  return { name: 'Google Drive', backups: total(copies), disk };
}

/** The space that copies take together. */
export function total(copies: Pick<Copy, 'size'>[]): number {
  return copies.reduce((sum, copy) => sum + copy.size, 0);
}

/** A copy of a backup, in its folder, on Google Drive or in both. */
export interface Kept extends Omit<Copy, 'path'> {
  path?: string;
  drive?: OnDrive;
}

/** The copies in a folder together with those on Google Drive, newest first. */
export function kept(copies: Copy[], onDrive: OnDrive[]): Kept[] {
  const all = new Map<string, Kept>(copies.map((copy) => [fileName(copy.path), copy]));
  for (const drive of onDrive) {
    const { name, created, size, pinned } = drive;
    const copy = all.get(name) ?? { created, size, pinned, encrypted: true };
    all.set(name, { ...copy, pinned: copy.pinned || pinned, drive });
  }
  return [...all.values()].sort((a, b) => Date.parse(b.created) - Date.parse(a.created));
}

/** Copies in groups by age, without the empty ones. */
export function byAge<T extends { created: string }>(copies: T[], now = new Date()) {
  const age = ({ created }: T) =>
    Math.round((midnight(now).getTime() - midnight(new Date(created)).getTime()) / 86_400_000);
  const between = (from: number, to: number) =>
    copies.filter((copy) => age(copy) >= from && age(copy) < to);
  return [
    { title: 'Last 7 days', copies: between(-Infinity, 8) },
    { title: 'Weeks before', copies: between(8, 36) },
    { title: 'Older', copies: between(36, Infinity) },
  ].filter((group) => group.copies.length > 0);
}

/** The last part of a path. */
export function fileName(path: string): string {
  return path.split(/[\\/]/).at(-1) ?? path;
}

/** A permanent id for a new backup, made from its name. */
export function newId(name: string, taken: string[]): string {
  const plain = name
    .normalize('NFD')
    .replace(/\p{M}/gu, '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .slice(0, 36)
    .replace(/^-+|-+$/g, '');
  const base = plain || 'backup';
  let id = base;
  for (let number = 2; taken.includes(id); number += 1) id = `${base}-${number}`;
  return id;
}

/** Why a new password cannot be used yet. Counts like the app, not like `length`. */
export function passwordProblem(
  password: string,
  repeated: string,
  shortest: number,
): string | undefined {
  if ([...password].length < shortest) return `Use at least ${shortest} characters.`;
  if (password !== repeated) return 'The two passwords are not the same.';
  return undefined;
}

/** One path per line, the way people type them on Windows. */
export function lines(text: string): string[] {
  return text
    .split('\n')
    .map((line) => line.trim().replaceAll('\\', '/').replace(/^\/+|\/+$/g, ''))
    .filter((line) => line !== '');
}
