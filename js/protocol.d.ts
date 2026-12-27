// Types shared between the modules of the wrapper. Not part of the public API.
import type {
  Asked, Change, CoreVersion, Limits, Model, Refusal, Rules, State, Store, UndoRefusal, UsedNote,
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
  prepare: { system: string; user: string; asked: Asked | null };
  apply: ChangeReply & { refused: Refusal[]; asked: Asked | null };
  recall: { block: string; used: UsedNote[]; total: number; stale: boolean };
  sort: { system: string; user: string };
  add: ChangeReply;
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
  call(request: CoreRequest | { do: 'version' }): object | Promise<object>;
}

export interface Invoke {
  <K extends Operation>(
    operation: K,
    state: State | null,
    args?: Record<string, unknown>,
  ): Promise<CoreReplies[K]>;
  version(): Promise<CoreVersion>;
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
