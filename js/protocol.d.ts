// Types shared between the modules of the wrapper. Not part of the public API.
import type {
  Asked, Change, CoreVersion, ImportResult, Limits, Model, Refusal, Rules, State, Store, UndoRefusal,
  UsedNote,
} from './index.js';

interface StateReply {
  state: State;
  purgeAt: number | null;
}

interface ChangeReply extends StateReply {
  changes: Change[];
}

/** What each operation of the core gives, by its `do`. */
export interface CoreReplies {
  prepare: { system: string; user: string; schema?: string; asked: Asked | null };
  apply: ChangeReply & { refused: Refusal[]; asked: Asked | null };
  recall: { block: string; used: UsedNote[]; total: number; stale: boolean };
  sort: { system: string; user: string; schema?: string };
  add: ChangeReply;
  import: StateReply & { results: ImportResult[] };
  edit: ChangeReply;
  remove: ChangeReply;
  drop: ChangeReply;
  clear: StateReply;
  switch: StateReply;
  undo: StateReply & { undone: Change[]; refused: UndoRefusal[] };
  prune: StateReply & { changed: boolean };
  asks: { asked: Asked | null };
}

export type Operation = keyof CoreReplies;

export interface CoreRequest {
  do: Operation;
  state: State | null;
  now: number;
  limits: Pick<Limits, 'notes' | 'text' | 'block'>;
  [argument: string]: unknown;
}

export interface Core {
  /** The last two are the requests without the common input: what the core is and what it knows. */
  call(
    request: CoreRequest | { do: 'version' } | { do: 'import'; notes: [] },
  ): object | Promise<object>;
}

export interface Invoke {
  <K extends Operation>(
    operation: K,
    state: State | null,
    args?: Record<string, unknown>,
  ): Promise<CoreReplies[K]>;
  version(): Promise<CoreVersion>;
  /** Whether the core knows `import`, a call that an older core of the same contract lacks. */
  canImport(): Promise<boolean>;
}

export interface Loaded {
  rev: unknown;
  state: State;
}

export interface Step<T> {
  value: T;
  /** What to save; nothing is saved without it. */
  write?: StateReply;
}

export interface Records {
  load(user: string): Promise<Loaded | null>;
  read(user: string): Promise<State | null>;
  update<T>(
    user: string,
    step: (record: Loaded | null) => Promise<Step<T>>,
    signal?: AbortSignal,
  ): Promise<T>;
  clean(user: string, always: boolean): Promise<boolean>;
}

export type Increments = Record<string, number>;

export interface Counters {
  /** Writes one row of counters. Never rejects. */
  count(user: string, increments: Increments): Promise<void>;
  /** Hands a job that never rejects to `waitUntil`, or waits for it. */
  defer(job: Promise<unknown>): Promise<void>;
}

export interface Context {
  store: Store;
  model: Model;
  now: () => number;
  limits: Limits;
  rulesFor: (user: string) => Rules;
  invoke: Invoke;
  records: Records;
  counters: Counters;
}
