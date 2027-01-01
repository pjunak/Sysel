import assert from 'node:assert/strict';
import { test } from 'node:test';

import type { Config, Job, RunRecord } from '../src/api.ts';
import {
  day,
  disks,
  driveSpace,
  duration,
  keeps,
  lastDays,
  lines,
  newId,
  passwordProblem,
  rhythm,
  savedTo,
  size,
  spaceNeeded,
  target,
} from '../src/format.ts';

const now = new Date(2026, 11, 30, 10, 0);

function run(job: string, date: Date, result: 'done' | 'failed'): RunRecord {
  const time = { job, started: date.toISOString(), finished: date.toISOString() };
  return result === 'failed'
    ? { ...time, result, reason: 'no answer' }
    : {
        ...time,
        result,
        archive: 'a',
        size: 1,
        files: 1,
        databases: 0,
        skipped: 0,
        skipped_files: [],
        warnings: [],
      };
}

test('sizes are short', () => {
  assert.equal(size(999), '999 B');
  assert.equal(size(999_999), '1.0 MB');
  assert.equal(size(3_141_592_653), '3.1 GB');
});

test('days are named the way people do', () => {
  assert.equal(day(new Date(2026, 11, 30, 23, 59), now), 'Today');
  assert.equal(day(new Date(2026, 11, 29, 0, 1), now), 'Yesterday');
  assert.equal(day(new Date(2026, 11, 24), now), '24 Dec');
  assert.equal(day(new Date(2025, 11, 24), now), '24 Dec 2025');
});

test('a run takes at least a second', () => {
  const record = run('a', now, 'done');
  assert.equal(duration(record), '1 s');
  record.finished = new Date(now.getTime() + 185_000).toISOString();
  assert.equal(duration(record), '3 min');
});

test('a day counts as saved if the last try of each backup worked', () => {
  const records = [
    run('a', new Date(2026, 11, 29, 20, 30), 'done'),
    run('a', new Date(2026, 11, 29, 20, 0), 'failed'),
    run('b', new Date(2026, 11, 28, 20, 0), 'failed'),
    run('a', new Date(2026, 11, 28, 20, 0), 'done'),
  ];
  const states = lastDays(records, 4, now).map((day) => day.state);
  assert.deepEqual(states, ['nothing', 'failed', 'saved', 'nothing']);
});

test('ids are safe in file names and unique', () => {
  assert.equal(newId('Server apps', []), 'server-apps');
  assert.equal(newId('Žluťoučký kůň!', []), 'zlutoucky-kun');
  assert.equal(newId('文書', ['backup']), 'backup-2');
  assert.match(newId('x'.repeat(80), []), /^x{36}$/);
});

test('a new password must be long and typed twice', () => {
  assert.match(passwordProblem('short', 'short', 15) ?? '', /15 characters/);
  // Each of these takes up two places in a JavaScript string.
  assert.match(passwordProblem('🐹'.repeat(8), '🐹'.repeat(8), 15) ?? '', /15 characters/);
  assert.match(passwordProblem('four random words', 'four random word', 15) ?? '', /not the same/);
  assert.equal(passwordProblem('four random words', 'four random words', 15), undefined);
});

test('paths to leave out can be typed in any style', () => {
  assert.deepEqual(lines(' cache\\images\\ \n\n/tmp/\r\n'), ['cache/images', 'tmp']);
});

test('the space needed is known once every backup has been made', () => {
  const retention = { daily: 7, weekly: 4, monthly: 12 };
  const job = (id: string, own?: Job['retention']): Job => ({
    id,
    name: id,
    destination: 'E:/',
    encrypt: true,
    retention: own,
    source: { kind: 'local', folder: 'C:/', exclude: [] },
  });
  const config = {
    retention,
    jobs: [job('a'), job('b', { daily: 0, weekly: 0, monthly: 0 })],
  } as unknown as Config;
  const [a, b] = [run('a', now, 'done'), run('b', now, 'done')];
  assert.equal(spaceNeeded(config, [a]), undefined);
  assert.equal(spaceNeeded(config, [run('b', now, 'failed'), a, b]), 23 + 1);
});

test('backups on the same disk are added up', () => {
  const job = (id: string, destination: string): Job => ({
    id,
    name: id,
    destination,
    encrypt: true,
    source: { kind: 'local', folder: 'C:\\a', exclude: [] },
  });
  const copy = { created: '', size: 5, pinned: false, encrypted: true };
  const disk = { free: 1, total: 100 };
  const usage = [
    { job: 'a', copies: [copy, copy], disk },
    { job: 'b', copies: [copy], disk },
    { job: 'c', copies: [], disk: null },
    { job: 'removed meanwhile', copies: [copy], disk },
  ];
  const jobs = [job('a', 'e:\\a'), job('b', 'E:\\b'), job('c', 'F:\\c')];
  assert.deepEqual(disks(usage, jobs), [
    { name: 'E:', backups: 15, disk },
    { name: 'F:', backups: 0, disk: null },
  ]);
});

test('space on Google Drive is counted even without a limit', () => {
  const copy = { id: '1', name: 'a', job: 'a', created: '', size: 5, pinned: false, own: true };
  const drive = { used: 12, total: 10, copies: [copy, { ...copy, id: '2', own: false }] };
  const space = { name: 'Google Drive', backups: 10 };
  assert.deepEqual(driveSpace(drive), { ...space, disk: { free: 0, total: 10 } });
  assert.deepEqual(driveSpace({ ...drive, total: null }), { ...space, disk: null });
});

test('only an encrypted backup can choose Google Drive', () => {
  const choice = { encrypt: true, drive: 'only', folder: ' E:/Backups ' } as const;
  const only = target(choice, 'C:/waiting');
  assert.deepEqual(only, { destination: 'C:/waiting', google_drive: 'only' });
  assert.equal(savedTo({ ...only } as Job), 'Google Drive');
  const copy = target({ ...choice, drive: 'copy' }, 'C:/waiting');
  assert.equal(savedTo({ ...copy } as Job), 'E:/Backups and Google Drive');
  const readable = target({ ...choice, encrypt: false }, 'C:/waiting');
  assert.deepEqual(readable, { destination: 'E:/Backups', google_drive: undefined });
});

test('the rules of a backup are told in words', () => {
  const schedule = { every_days: 1, time: '20:00:00', catch_up: true };
  assert.equal(rhythm(schedule), 'every day at 20:00');
  assert.equal(rhythm({ ...schedule, every_days: 7 }), 'every 7 days at 20:00');
  assert.equal(
    keeps({ daily: 7, weekly: 4, monthly: 12 }),
    'one copy for each of the last 7 days, 4 weeks and 12 months',
  );
  assert.equal(keeps({ daily: 3, weekly: 0, monthly: 0 }), 'one copy for each of the last 3 days');
  assert.equal(keeps({ daily: 0, weekly: 0, monthly: 0 }), 'only the newest copy');
});
