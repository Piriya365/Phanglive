// npm test (Node 22.18 or later: it reads the .ts file directly).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  formatBytes, formatCountdown, formatDate, formatMMSS, formatUptime, parseMMSS, secondsSince, secondsUntil, thaiDuration,
} from '../src/format.ts';

const KB = 1024, MB = KB * 1024, GB = MB * 1024, TB = GB * 1024;

test('sizes', () => {
  assert.equal(formatBytes(0), '0 B');
  assert.equal(formatBytes(1023), '1023 B');
  assert.equal(formatBytes(KB), '1.0 KB');
  assert.equal(formatBytes(1.5 * MB), '1.5 MB');
  assert.equal(formatBytes(250 * MB), '250 MB');
  assert.equal(formatBytes(5000 * TB), '5000 TB');
});

test('a size just under the next unit moves up to it', () => {
  assert.equal(formatBytes(MB - 1), '1.0 MB');
  assert.equal(formatBytes(GB - 1), '1.0 GB');
  assert.equal(formatBytes(1023 * KB), '1023 KB');
});

test('one decimal below 10, none from 10 up, also after rounding', () => {
  assert.equal(formatBytes(9.94 * MB), '9.9 MB');
  assert.equal(formatBytes(9.97 * MB), '10 MB');
  assert.equal(formatBytes(10 * MB), '10 MB');
});

test('pin times are read back as they are shown', () => {
  for (const s of [0, 5, 59, 60, 61, 3599, 3600, 7325]) assert.equal(parseMMSS(formatMMSS(s)), s);
  assert.equal(formatMMSS(-3), '0:00');
  assert.equal(formatMMSS(61.9), '1:01');
});

test('pin times a seller may type', () => {
  assert.equal(parseMMSS(' 1:05 '), 65);
  assert.equal(parseMMSS('01:5'), 65);
  assert.equal(parseMMSS('90'), 90);
  for (const bad of ['', '  ', '1:60', '1:2:3', ':30', '1:', '-5', '1.5', 'abc']) assert.equal(parseMMSS(bad), null, bad);
});

test('durations', () => {
  assert.equal(formatCountdown(59), '0:59');
  assert.equal(formatCountdown(3600), '1:00:00');
  assert.equal(formatCountdown(-1), '0:00');
  assert.equal(formatUptime(90061), '25:01:01');
  assert.equal(formatUptime(NaN), '00:00:00');
  assert.equal(thaiDuration(0), '0 วินาที');
  assert.equal(thaiDuration(65), '1 นาที 5 วินาที');
  assert.equal(thaiDuration(3605), '1 ชม.');
  assert.equal(thaiDuration(5400), '1 ชม. 30 นาที');
});

test('times from the engine', () => {
  const now = Date.parse('2026-01-01T00:00:10Z');
  assert.equal(secondsSince('2026-01-01T00:00:00Z', now), 10);
  assert.equal(secondsSince('2026-01-01T00:00:20Z', now), 0);
  assert.equal(secondsUntil('2026-01-01T00:00:10.200Z', now), 1);
  assert.equal(secondsUntil('2026-01-01T00:00:00Z', now), 0);
  for (const bad of ['', 'nope']) {
    assert.equal(secondsSince(bad, now), 0);
    assert.equal(secondsUntil(bad, now), 0);
    assert.equal(formatDate(bad), '—');
  }
});
