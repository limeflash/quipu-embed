import assert from 'node:assert/strict';
import test from 'node:test';
import { adds, fixture } from './fixture.js';
import { createDayOf, daysOf, monthsOf, previousPeriod } from './stats.js';

test('days are calendar days across a clock change', () => {
  const span = { from: '2026-03-28', to: '2026-03-30' };
  assert.deepEqual(daysOf(span), ['2026-03-28', '2026-03-29', '2026-03-30']);
  assert.deepEqual(previousPeriod(span), { from: '2026-03-25', to: '2026-03-27' });
  const berlin = createDayOf('Europe/Berlin');
  // An hour after the clocks went forward, and late in that evening.
  assert.equal(berlin(Date.parse('2026-03-29T01:00:00Z')), '2026-03-29');
  assert.equal(berlin(Date.parse('2026-03-29T22:30:00Z')), '2026-03-30');
  // The day the clocks went back: 23:30 and 00:30 by the wall clock.
  assert.equal(berlin(Date.parse('2026-10-25T22:30:00Z')), '2026-10-25');
  assert.equal(berlin(Date.parse('2026-10-25T23:30:00Z')), '2026-10-26');
});

test('periods across months and years', () => {
  assert.deepEqual(monthsOf({ from: '2026-11-30', to: '2027-02-01' }), [
    '2026-11', '2026-12', '2027-01', '2027-02',
  ]);
  assert.deepEqual(previousPeriod({ from: '2026-03-01', to: '2026-03-31' }), {
    from: '2026-01-29',
    to: '2026-02-28',
  });
});

test('counters fall on the day of the time zone', async () => {
  const { user, clock } = fixture({ timeZone: 'Europe/Berlin' });
  for (const moment of ['2026-03-28T22:30:00Z', '2026-03-28T23:30:00Z', '2026-03-29T22:30:00Z']) {
    clock.time = Date.parse(moment);
    await user.recall({ message: 'Кино' });
  }
  const stats = await user.stats({ from: '2026-03-28', to: '2026-03-30' });
  assert.deepEqual(stats.series.map(point => [point.day, point.answers]), [
    ['2026-03-28', 1],
    ['2026-03-29', 1],
    ['2026-03-30', 1],
  ]);
});

test('a person sees the period, the one before, months and the notes', async () => {
  const replace = JSON.stringify({ changes: [{ do: 'replace', id: 1, text: 'Теперь любит ужасы' }] });
  const { user, clock } = fixture({ script: [adds('Не любит ужасы', 'Reads poetry'), replace] });
  clock.time = Date.parse('2026-03-31T12:00:00Z');
  await user.learn({ message: 'Ужасы не люблю' });
  clock.time = Date.parse('2026-04-01T12:00:00Z');
  await user.learn({ message: 'Полюбил ужасы' });
  const stats = await user.stats({ from: '2026-04-01', to: '2026-05-31', by: 'month' });
  assert.deepEqual(stats.series.map(point => [point.month, point.replaced, point.added]), [
    ['2026-04', 1, 0],
    ['2026-05', 0, 0],
  ]);
  assert.deepEqual([stats.totals.learns, stats.previous.learns, stats.previous.added], [1, 1, 2]);
  assert.deepEqual(stats.notes, { total: 2, groups: { '': 2 } });
  assert.deepEqual(stats.changed.map(note => note.before), ['Не любит ужасы']);
  assert.equal(stats.totals.people, undefined);
});

test('the owner sees people and rates', async () => {
  const script = [adds('Loves westerns'), new Error('down')];
  const { memory, clock } = fixture({ script });
  const nothing = await memory.admin.stats({ from: '2026-05-10', to: '2026-05-11' });
  assert.deepEqual(nothing.rates, { withMemory: null, undone: null, failed: null });
  assert.deepEqual([nothing.totals.people, nothing.series.length], [0, 2]);

  const first = memory.forUser('first');
  const second = memory.forUser('second');
  const { changes } = await first.learn({ message: 'I love westerns' });
  await second.learn({ message: 'A book' });
  await first.recall({ message: 'Film' });
  await second.recall({ message: 'Film' });
  await first.undo(changes.map(change => change.n));
  clock.time += 86_400_000;
  await first.recall({ message: 'Film' });

  const stats = await memory.admin.stats({ from: '2026-05-10', to: '2026-05-11' });
  assert.deepEqual(stats.series.map(point => point.people), [2, 1]);
  assert.deepEqual(stats.series.map(point => point.failed_model), [1, 0]);
  assert.deepEqual([stats.totals.people, stats.previous.people], [2, 0]);
  assert.equal(stats.previous.failed_model, 0);
  assert.deepEqual(stats.rates, { withMemory: 1 / 3, undone: 1, failed: 1 / 5 });
  assert.equal(stats.notes, undefined);
});

test('a wrong period is an argument error that says why', async () => {
  const { user, memory } = fixture();
  const wrong = [
    [undefined, /empty/],
    [{ from: '', to: '2026-01-01' }, /empty/],
    [{ from: '2026-01-02', to: '2026-01-01' }, /after/],
    [{ from: '2026-02-30', to: '2026-03-01' }, /YYYY-MM-DD/],
    [{ from: '2026-1-1', to: '2026-03-01' }, /YYYY-MM-DD/],
    [{ from: '2026-01-01', to: '2026-01-02', by: 'week' }, /day.*month/],
    [{ from: '2025-01-01', to: '2026-02-05' }, /400 days/],
  ];
  for (const [options, why] of wrong) {
    await assert.rejects(user.stats(options), { code: 'input', message: why });
    await assert.rejects(memory.admin.stats(options), { code: 'input', message: why });
  }
  const longest = await user.stats({ from: '2025-01-01', to: '2026-02-04' });
  assert.equal(longest.series.length, 400);
  const byMonth = await user.stats({ from: '2025-01-01', to: '2026-02-05', by: 'month' });
  assert.equal(byMonth.series.length, 14);
});

test('statistics throw when the store does', async () => {
  const { user, store } = fixture();
  store.counts = async () => {
    throw new Error('down');
  };
  await assert.rejects(user.stats({ from: '2026-01-01', to: '2026-01-01' }), { code: 'store' });
});
