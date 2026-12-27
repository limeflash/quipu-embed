// A stand-in core for tests of the wrapper: just enough of the calls in docs/DESIGN.md to see what
// the wrapper does with them. The rules about notes are the real core's job and are not copied here.

const DAY = 86_400_000;

const empty = () => ({
  v: 1, on: true, epoch: 1, next: 1, nextChange: 1, notes: [], log: [], forgotten: [],
});

const asked = message => (/^(запомни|remember)/i.test(message) ? 'remember' : null);

function record(state, kind, note, prev, by, now) {
  const n = state.nextChange;
  state.nextChange += 1;
  state.log.push({ n, do: kind, id: note.id, at: now, message: '', prev, by });
  return { n, do: kind, id: note.id, text: note.text, group: note.group, before: note.before, by };
}

function perform(state, proposal, by, now) {
  const { do: kind, id, text, group = '' } = proposal;
  if (kind === 'add') {
    const note = { id: state.next, text, group, before: null, changed: now };
    state.next += 1;
    state.notes.push(note);
    return record(state, kind, note, null, by, now);
  }
  const index = state.notes.findIndex(note => note.id === id);
  const prev = state.notes[index];
  if (kind === 'remove') {
    state.notes.splice(index, 1);
    return record(state, kind, prev, prev, by, now);
  }
  // Only what the model replaced is remembered as `before`; an edit by hand is a correction.
  const before = by === 'model' ? prev.text : null;
  state.notes[index] = { ...prev, text, before, changed: now };
  return record(state, kind, state.notes[index], prev, by, now);
}

function byHand(state, proposal, now) {
  if (proposal.do !== 'add' && !state.notes.some(note => note.id === proposal.id)) {
    return { error: 'id' };
  }
  return { state, changes: [perform(state, proposal, 'user', now)] };
}

function wipe(state) {
  Object.assign(state, { notes: [], log: [], epoch: state.epoch + 1 });
  return { state };
}

const operations = {
  prepare: (state, { message }) => ({ system: 'stand-in', user: message, asked: asked(message) }),
  version: () => ({ version: '0.0.0', contract: 1, reads: [1], writes: 1 }),
  asks: (state, { message }) => ({ asked: asked(message) }),
  sort: (state, { text }) => ({ system: 'stand-in', user: text }),
  prune: (state, input, stale) => ({ state, changed: stale }),

  recall(state, input, stale) {
    const used = state.on ? state.notes.map(({ id, text }) => ({ id, text })) : [];
    const block = used.map(note => `[${note.id}] ${note.text}`).join('\n');
    return { block, used, total: state.notes.length, stale };
  },

  apply(state, { message, answer, seen, now }) {
    let proposals;
    try {
      proposals = JSON.parse(answer).changes;
    } catch {
      return { error: 'answer' };
    }
    const old = (seen?.epoch ?? 1) !== state.epoch;
    const refused = old ? proposals.map((_, index) => ({ index, reason: 'stale' })) : [];
    const accepted = old || !state.on ? [] : proposals;
    const changes = accepted.map(proposal => perform(state, proposal, 'model', now));
    return { state, changes, refused, asked: asked(message) };
  },

  add(state, { text, group, answer, now }) {
    if (text.includes('password')) {
      return { error: 'secret' };
    }
    const sorted = answer === undefined ? group : JSON.parse(answer).group;
    return byHand(state, { do: 'add', text, group: sorted }, now);
  },

  edit: (state, { id, text, now }) => byHand(state, { do: 'replace', id, text }, now),
  remove: (state, { id, now }) => byHand(state, { do: 'remove', id }, now),

  drop(state, { from, now }) {
    state.epoch += 1;
    const gone = state.notes.filter(note => from.includes(note.from));
    return { state, changes: gone.map(note => perform(state, { do: 'remove', id: note.id }, 'user', now)) };
  },

  clear: wipe,

  switch(state, { on }) {
    Object.assign(state, { on, epoch: state.epoch + 1 });
    return { state };
  },

  undo(state, { n: numbers }) {
    const undone = [];
    const refused = [];
    for (const n of numbers) {
      const entry = state.log.find(found => found.n === n);
      if (!entry) {
        refused.push({ n, reason: 'gone' });
        continue;
      }
      const current = state.notes.find(note => note.id === entry.id);
      state.notes = state.notes.filter(note => note.id !== entry.id);
      if (entry.prev) {
        state.notes.push(entry.prev);
      }
      state.log = state.log.filter(found => found !== entry);
      const note = current ?? entry.prev;
      undone.push({ n, do: entry.do, id: entry.id, text: note.text, group: note.group, by: entry.by });
    }
    return { state, undone, refused };
  },
};

export function fakeCore() {
  return {
    call(request) {
      // Through JSON, as with the real one: nothing is shared with the caller.
      const input = JSON.parse(JSON.stringify(request));
      const state = input.state ?? empty();
      const kept = state.log.filter(entry => input.now - entry.at <= DAY);
      const stale = kept.length !== state.log.length;
      state.log = kept;
      const result = operations[input.do](state, input, stale);
      if (result.error) {
        return { ok: false, error: result.error };
      }
      if (result.state) {
        const oldest = Math.min(...result.state.log.map(entry => entry.at));
        result.purgeAt = result.state.log.length > 0 ? oldest + DAY : null;
      }
      return { ok: true, ...result };
    },
  };
}
