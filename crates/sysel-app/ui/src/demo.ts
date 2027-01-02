// Made-up data for working on the window in a browser. It is not part of the app.

import { emit } from '@tauri-apps/api/event';
import { mockIPC } from '@tauri-apps/api/mocks';

import type { Copy, Drive, Job, RunRecord, Settings, Status } from './api.ts';

const settings: Settings = {
  hasPassword: true,
  minPassword: 15,
  hasSettingsPassword: false,
  minSettingsPassword: 8,
  locked: false,
  startsWithWindows: true,
  sshKeyFile: 'C:\\Users\\me\\AppData\\Roaming\\Sysel\\ssh_key',
  googlePossible: true,
  googleAccount: 'me@example.com',
  waitingFolder: 'C:\\Users\\me\\AppData\\Local\\Sysel\\waiting',
  config: {
    version: 1,
    public_key: 'age1pq1demo',
    schedule: { every_days: 1, time: '20:00:00', catch_up: true },
    retention: { daily: 7, weekly: 4, monthly: 12 },
    app: {
      wait_for_full_screen: true,
      notify_failure: true,
      notify_success: false,
      look_for_updates: true,
      updates_wait_for_full_screen: true,
    },
    servers: [{ id: 'home', address: 'me@example.com' }],
    jobs: [
      {
        id: 'server-apps',
        name: 'Server apps',
        destination: 'E:\\Backups\\Server',
        google_drive: 'copy',
        encrypt: true,
        source: {
          kind: 'server',
          server: 'home',
          folder: '/opt/stacks',
          exclude: ['music/library', 'games/data'],
          sqlite_snapshots: true,
        },
      },
      {
        id: 'documents',
        name: 'Documents',
        destination: 'D:\\Backups\\Documents',
        encrypt: false,
        source: { kind: 'local', folder: 'C:\\Users\\me\\Documents', exclude: [] },
      },
    ],
  },
};

const asleep: Status = {
  mood: 'asleep',
  title: 'Your files are backed up',
  detail: 'Last backup yesterday at 20:04, next one today at 20:00.',
  percent: null,
  working: null,
  ready: true,
  paused: false,
  skipping: false,
  canSkip: true,
  transfers: [{ job: 'server-apps', state: 'done', problem: null }],
};
let status = asleep;
let trusted = false;
let settingsPassword: string | undefined;

function history(): RunRecord[] {
  const records: RunRecord[] = [];
  for (let days = 1; days < 14; days += 1) {
    const at = (hour: number, minute: number) => {
      const date = new Date();
      date.setDate(date.getDate() - days);
      date.setHours(hour, minute, 0, 0);
      return date.toISOString();
    };
    if (days === 6) continue;
    records.push({
      job: 'documents',
      started: at(20, 3),
      finished: at(20, 4),
      result: 'done',
      archive: 'D:\\Backups\\Documents\\documents.tar.zst',
      size: 91_000_000,
      files: 91,
      databases: 0,
      skipped: 0,
      skipped_files: [],
      warnings: [],
    });
    const times = { job: 'server-apps', started: at(20, 0), finished: at(20, 3) };
    records.push(
      days === 4
        ? { ...times, result: 'failed', reason: 'me@example.com could not be reached: timed out' }
        : {
            ...times,
            result: 'done',
            archive: 'E:\\Backups\\Server\\server-apps.tar.zst.age',
            size: 3_100_000_000,
            files: 18_204,
            databases: 15,
            skipped: 2,
            skipped_files: [
              { path: 'proxy/data/key.pem', reason: 'Permission denied' },
              { path: 'wiki/lost+found', reason: 'Permission denied' },
            ],
            warnings: [],
          },
    );
  }
  return records;
}

/** What is left of a year of backups that grew slowly. */
function copies(job: string, size: number, encrypted: boolean): Copy[] {
  const ages = [1, 2, 3, 4, 5, 7, 8, 12, 19, 26, 40, 71, 101, 132, 162, 193, 224, 254, 285];
  return ages.map((days, index) => {
    const created = new Date();
    created.setDate(created.getDate() - days);
    created.setHours(20, 0, 0, 0);
    const time = created.toISOString();
    return {
      path: `E:\\Backups\\${job}_${time.replace(/[-:.]/g, '')}.tar.zst${encrypted ? '.age' : ''}`,
      created: time,
      size: Math.round(size * (1 - index * 0.03)),
      pinned: index === 11,
      encrypted,
    };
  });
}

function drive(): Drive {
  const own = copies('server-apps', 3_100_000_000, true).slice(0, 12);
  const other = copies('old-laptop', 640_000_000, true).slice(0, 2);
  const onDrive = (copy: Copy, job: string, own: boolean) => ({
    id: `${job} ${copy.created}`,
    name: copy.path.slice('E:\\Backups\\'.length),
    job,
    created: copy.created,
    size: copy.size,
    pinned: copy.pinned,
    own,
  });
  return {
    used: 61_000_000_000,
    total: 100_000_000_000,
    copies: [
      ...own.map((copy) => onDrive(copy, 'server-apps', true)),
      ...other.map((copy) => onDrive(copy, 'old-laptop', false)),
    ],
  };
}

function restored() {
  return {
    folder: 'C:\\Users\\me\\Desktop\\documents',
    files: 91,
    skipped: [],
    missing: [],
    missing_total: 0,
  };
}

function show(change: Partial<Status>) {
  status = { ...status, ...change };
  void emit('status', status);
}

const pause = (time: number) => new Promise((done) => setTimeout(done, time));

// Every command has its own arguments.
const answers: Record<string, (args: any) => unknown> = {
  settings: () => structuredClone(settings),
  status: () => status,
  history,
  usage: () => [
    {
      job: 'server-apps',
      copies: copies('server-apps', 3_100_000_000, true).slice(1),
      disk: { free: 4_000_000_000_000, total: 5_000_000_000_000 },
    },
    {
      job: 'documents',
      copies: copies('documents', 91_000_000, false),
      disk: { free: 110_000_000_000, total: 1_000_000_000_000 },
    },
  ],
  run_now: () =>
    show({
      mood: 'working',
      title: 'Backing up Server apps',
      detail: 'Copying music. 1.9 GB of about 3.1 GB, then a check of the finished file.',
      percent: 61,
      working: 'server-apps',
    }),
  stop: () => show(asleep),
  pause: ({ paused }) =>
    show(
      paused
        ? { ...asleep, mood: 'paused', title: 'Paused', paused, canSkip: false }
        : asleep,
    ),
  skip_today: ({ skip }) => show({ skipping: skip, canSkip: !skip }),
  save_general: (general) => void Object.assign(settings.config, general),
  save_job: ({ job }: { job: Job }) => {
    const { jobs } = settings.config;
    const index = jobs.findIndex((other) => other.id === job.id);
    jobs.splice(index < 0 ? jobs.length : index, 1, job);
  },
  remove_job: ({ id }) => {
    settings.config.jobs = settings.config.jobs.filter((job) => job.id !== id);
  },
  save_server: ({ server }) => {
    const { servers } = settings.config;
    const index = servers.findIndex((other) => other.id === server.id);
    servers.splice(index < 0 ? servers.length : index, 1, server);
  },
  remove_server: ({ id }) => {
    settings.config.servers = settings.config.servers.filter((server) => server.id !== id);
  },
  connect: () =>
    trusted
      ? { kind: 'ready' }
      : {
          kind: 'stranger',
          key: 'ssh-ed25519',
          fingerprint: 'SHA256:made+up/for/the/demo+0123456789abcdefghijkl',
        },
  trust: () => {
    trusted = true;
  },
  ssh_key: () => ({
    file: settings.sshKeyFile,
    line: 'restrict ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMadeUpForTheDemo sysel',
  }),
  create_password: () => {
    settings.config.public_key = 'age1pq1demo';
    settings.hasPassword = true;
  },
  unlock_settings: async ({ password }) => {
    await pause(600);
    if (password !== settingsPassword) throw 'Settings password: wrong password.';
    settings.locked = false;
  },
  lock_settings: () => {
    settings.locked = settings.hasSettingsPassword;
  },
  set_settings_password: ({ password }) => {
    settingsPassword = password;
    settings.hasSettingsPassword = password !== undefined;
  },
  import_settings: () => false,
  updates: () => ({ version: '0.1.0', possible: true, found: '0.2.0' }),
  look_for_update: () => ({ version: '0.1.0', possible: true, found: '0.2.0' }),
  install_update: () => pause(3000),
  measure: () => ({
    bytes: 3_050_000_000,
    files: 18_206,
    unreadable: 1,
    folders: [
      { name: 'games', bytes: 900_000_000, files: 310 },
      { name: 'music', bytes: 617_000_000, files: 2_212 },
      { name: 'photos', bytes: 1_200_000_000, files: 9_071 },
      { name: 'wiki', bytes: 332_000_000, files: 6_611 },
    ],
  }),
  rehearse: () => ({
    files: 91,
    databases: 2,
    skipped_total: 0,
    skipped: [],
    warnings: [],
  }),
  archive_state: ({ archive }) => ({
    exists: true,
    pinned: false,
    encrypted: String(archive).endsWith('.age'),
  }),
  pick_archive: () => 'F:\\Old PC\\documents_20261224T190000Z.tar.zst.age',
  verify: ({ password }) => (password ? 91 : null),
  pick_folder: () => 'C:\\Users\\me\\Desktop',
  restore: async () => {
    await pause(3000);
    return restored();
  },
  google_sign_in: async ({ onAddress }) => {
    onAddress.onmessage(
      `https://accounts.google.com/o/oauth2/v2/auth?client_id=demo&state=${'made-up-'.repeat(20)}`,
    );
    await pause(4000);
    settings.googleAccount = 'me@example.com';
  },
  google_sign_out: () => {
    settings.googleAccount = null;
  },
  google_drive: drive,
  pin_on_drive: () => undefined,
  send_now: async () => {
    show({
      mood: 'working',
      title: 'Uploading Server apps to Google Drive',
      detail: '1.2 GB of 3.1 GB.',
      percent: 38,
      working: 'server-apps',
    });
  },
  restore_from_drive: async ({ onStep }) => {
    for (const bytes of [0, 200_000_000, 640_000_000]) {
      onStep.onmessage({ kind: 'downloading', bytes, total: 640_000_000 });
      await pause(1000);
    }
    return restored();
  },
};

/**
 * Add `?new` to the address to see the first start, `?locked` for "password", or
 * `?expired` for trouble with Google.
 */
export function startDemo() {
  if (location.search === '?new') {
    Object.assign(settings.config, { jobs: [], servers: [], public_key: undefined });
    settings.hasPassword = false;
    settings.googleAccount = null;
  }
  if (location.search === '?expired') {
    const reason = 'Google no longer accepts the sign-in. Sign in again under Settings.';
    status = {
      ...asleep,
      mood: 'problem',
      title: 'Server apps is not on Google Drive',
      detail: `${reason} The copy in the folder is fine.`,
      transfers: [{ job: 'server-apps', state: 'failed', problem: reason }],
    };
    answers.google_drive = () => Promise.reject(reason);
  }
  if (location.search === '?locked') {
    Object.assign(settings, { hasSettingsPassword: true, locked: true });
    settingsPassword = 'password';
  }
  mockIPC(
    async (command, args) => {
      await pause(150);
      return answers[command]?.(args);
    },
    { shouldMockEvents: true },
  );
}
