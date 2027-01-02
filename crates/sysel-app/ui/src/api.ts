// The commands of the app, see `src/app/commands.rs`. The names inside the settings
// and the history are those of the files.

import { Channel, invoke } from '@tauri-apps/api/core';

export interface Schedule {
  every_days: number;
  /** Local time, such as `20:00:00`. */
  time: string;
  catch_up: boolean;
}

export interface Retention {
  daily: number;
  weekly: number;
  monthly: number;
}

export interface AppSettings {
  wait_for_full_screen: boolean;
  notify_failure: boolean;
  notify_success: boolean;
  look_for_updates: boolean;
  updates_wait_for_full_screen: boolean;
}

export interface Server {
  id: string;
  address: string;
  port?: number;
  key_file?: string;
}

export interface LocalSource {
  kind: 'local';
  folder: string;
  exclude: string[];
}

export interface ServerSource {
  kind: 'server';
  server: string;
  folder: string;
  exclude: string[];
  sqlite_snapshots: boolean;
  before?: string;
}

export type Source = LocalSource | ServerSource;

/** Whether encrypted backups go to Google Drive as well, or nowhere else. */
export type GoogleDrive = 'copy' | 'only';

export interface Job {
  id: string;
  name: string;
  destination: string;
  google_drive?: GoogleDrive;
  encrypt: boolean;
  schedule?: Schedule;
  retention?: Retention;
  source: Source;
}

export interface Config {
  version: number;
  public_key?: string;
  schedule: Schedule;
  retention: Retention;
  app: AppSettings;
  servers: Server[];
  jobs: Job[];
}

export interface Settings {
  config: Config;
  hasPassword: boolean;
  minPassword: number;
  hasSettingsPassword: boolean;
  minSettingsPassword: number;
  /** Whether that password has to be entered before anything can be changed. */
  locked: boolean;
  startsWithWindows: boolean;
  /** Where Sysel's own SSH key is, or will be once it is made. */
  sshKeyFile: string;
  /** Whether this copy of Sysel can use Google Drive at all. */
  googlePossible: boolean;
  /** The Google account that Sysel is signed in to. */
  googleAccount: string | null;
  /** Where backups wait that are kept only on Google Drive. */
  waitingFolder: string;
}

export type Connection =
  | { kind: 'ready' }
  | { kind: 'stranger'; key: string; fingerprint: string }
  | { kind: 'refused' };

export interface SshKey {
  file: string;
  /** The line for `authorized_keys` on the server. */
  line: string;
}

export interface Updates {
  version: string;
  /** Whether this copy can update itself. */
  possible: boolean;
  /** The newer version that can be installed. */
  found: string | null;
}

export interface Status {
  mood: 'asleep' | 'working' | 'paused' | 'problem';
  title: string;
  detail: string;
  percent: number | null;
  working: string | null;
  ready: boolean;
  paused: boolean;
  skipping: boolean;
  canSkip: boolean;
  transfers: Transfer[];
}

/** Whether the newest backup of a job is on Google Drive. */
export interface Transfer {
  job: string;
  state: 'waiting' | 'done' | 'stopped' | 'failed';
  problem: string | null;
}

export interface Note {
  path: string;
  reason: string;
}

export type RunResult =
  | {
      result: 'done';
      archive: string;
      size: number;
      files: number;
      databases: number;
      skipped: number;
      skipped_files: Note[];
      warnings: Note[];
      cleanup_error?: string;
    }
  | { result: 'failed'; reason: string }
  | { result: 'stopped' };

export type RunRecord = { job: string; started: string; finished: string } & RunResult;

export interface Report {
  files: number;
  databases: number;
  skipped_total: number;
  skipped: Note[];
  warnings: Note[];
}

export interface Sizes {
  bytes: number;
  files: number;
  unreadable: number;
  folders: { name: string; bytes: number; files: number }[];
}

/** An archive that is still there. */
export interface Copy {
  path: string;
  created: string;
  size: number;
  pinned: boolean;
  encrypted: boolean;
}

export interface Usage {
  job: string;
  /** Newest first. */
  copies: Copy[];
  /** Missing if the disk is not connected. */
  disk: { free: number; total: number } | null;
}

/** A backup on Google Drive. */
export interface OnDrive {
  id: string;
  /** The name of the file, the same as in a folder. */
  name: string;
  job: string;
  created: string;
  size: number;
  pinned: boolean;
  /** Whether it was locked with the password of this computer. */
  own: boolean;
}

export interface Drive {
  used: number;
  /** Missing if there is no limit. */
  total: number | null;
  /** Newest first. */
  copies: OnDrive[];
}

export interface ArchiveState {
  exists: boolean;
  pinned: boolean;
  encrypted: boolean;
}

export interface Restored {
  folder: string;
  files: number;
  skipped: Note[];
  missing: Note[];
  missing_total: number;
}

export type Step =
  | { kind: 'starting' }
  | { kind: 'copying'; bytes: number; folder: string }
  | { kind: 'checking' | 'uploading' | 'downloading'; bytes: number; total: number };

export type OnStep = (step: Step) => void;

function channel<T>(onMessage: (message: T) => void): Channel<T> {
  const channel = new Channel<T>();
  channel.onmessage = onMessage;
  return channel;
}

export const api = {
  settings: () => invoke<Settings>('settings'),
  status: () => invoke<Status>('status'),
  runNow: (job?: string) => invoke<void>('run_now', { job }),
  stop: () => invoke<void>('stop'),
  pause: (paused: boolean) => invoke<void>('pause', { paused }),
  skipToday: (skip: boolean) => invoke<void>('skip_today', { skip }),
  saveGeneral: (general: Pick<Config, 'schedule' | 'retention' | 'app'>) =>
    invoke<void>('save_general', { ...general }),
  startWithWindows: (start: boolean) => invoke<void>('start_with_windows', { start }),
  saveJob: (job: Job, isNew: boolean) => invoke<void>('save_job', { job, isNew }),
  removeJob: (id: string) => invoke<void>('remove_job', { id }),
  saveServer: (server: Server) => invoke<void>('save_server', { server }),
  removeServer: (id: string) => invoke<void>('remove_server', { id }),
  connect: (server: Server) => invoke<Connection>('connect', { server }),
  trust: (fingerprint: string) => invoke<void>('trust', { fingerprint }),
  sshKey: () => invoke<SshKey>('ssh_key'),
  createPassword: (password: string) => invoke<void>('create_password', { password }),
  checkPassword: (password: string) => invoke<void>('check_password', { password }),
  changePassword: (old: string, next: string) =>
    invoke<void>('change_password', { old, new: next }),
  unlockSettings: (password: string) => invoke<void>('unlock_settings', { password }),
  lockSettings: () => invoke<void>('lock_settings'),
  /** Without a password, the settings are not protected any more. */
  setSettingsPassword: (password?: string) => invoke<void>('set_settings_password', { password }),
  updates: () => invoke<Updates>('updates'),
  lookForUpdate: () => invoke<Updates>('look_for_update'),
  /** Ends the app. It answers only if that fails. */
  installUpdate: () => invoke<void>('install_update'),
  showChanges: () => invoke<void>('show_changes'),
  importSettings: () => invoke<boolean>('import_settings'),
  measure: (source: Source) => invoke<Sizes>('measure', { source }),
  rehearse: (job: Job, onStep: OnStep) =>
    invoke<Report>('rehearse', { job, onStep: channel(onStep) }),
  stopTask: () => invoke<void>('stop_task'),
  history: () => invoke<RunRecord[]>('history'),
  usage: () => invoke<Usage[]>('usage'),
  archiveState: (archive: string) => invoke<ArchiveState>('archive_state', { archive }),
  setPinned: (archive: string, pinned: boolean) =>
    invoke<void>('set_pinned', { archive, pinned }),
  pickArchive: () => invoke<string | null>('pick_archive'),
  /** The number of files, or nothing if only the checksum could be compared. */
  verify: (archive: string, password: string, onStep: OnStep) =>
    invoke<number | null>('verify', { archive, password, onStep: channel(onStep) }),
  restore: (archive: string, password: string, folder: string, onStep: OnStep) =>
    invoke<Restored>('restore', { archive, password, folder, onStep: channel(onStep) }),
  /** Answers once the user is done in the browser. `onAddress` gets the page. */
  googleSignIn: (onAddress: (address: string) => void) =>
    invoke<void>('google_sign_in', { onAddress: channel(onAddress) }),
  googleSignOut: () => invoke<void>('google_sign_out'),
  googleDrive: () => invoke<Drive>('google_drive'),
  /** Uploads the newest backup again after a failure or a stop. */
  sendNow: (job: string) => invoke<void>('send_now', { job }),
  pinOnDrive: (id: string, pinned: boolean) => invoke<void>('pin_on_drive', { id, pinned }),
  restoreFromDrive: (id: string, password: string, folder: string, onStep: OnStep) =>
    invoke<Restored>('restore_from_drive', { id, password, folder, onStep: channel(onStep) }),
  pickFolder: (title: string) => invoke<string | null>('pick_folder', { title }),
  showInExplorer: (path: string) => invoke<void>('show_in_explorer', { path }),
  showSettingsFile: () => invoke<void>('show_settings_file'),
};
