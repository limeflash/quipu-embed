/** Why one change was not made; `date` only of an imported note. */
export type RefusalCode =
  | 'quote' | 'id' | 'text' | 'long' | 'secret' | 'known' | 'forgotten' | 'full' | 'shape' | 'stale'
  | 'date';

/** Why one change was not undone. `full`: there is no room to bring a removed note back. */
export type UndoRefusalCode = 'changed' | 'gone' | 'full';

/**
 * Why an operation failed. `input` is a wrong argument. `state`: the stored record is damaged.
 * `newer`: it was written by a newer core; leave it as it is and take a core that fits.
 * `contract`: this wrapper does not work with this core. `unsupported`: the core is too old for
 * this call; nothing was changed.
 */
export type ErrorCode =
  | 'state' | 'newer' | 'contract' | 'answer' | 'timeout' | 'aborted' | 'conflict' | 'store' | 'model'
  | 'core' | 'input' | 'unsupported';

/** A change the person makes by hand throws with the reason it was refused. */
export type MemoryErrorCode = ErrorCode | RefusalCode;

export class MemoryError extends Error {
  constructor(code: MemoryErrorCode, detail?: string);
  readonly code: MemoryErrorCode;
}

export type Asked = 'remember' | 'forget';

export interface Note {
  id: number;
  text: string;
  group: string;
  person: string;
  source: 'model' | 'user';
  from: string;
  quote: string;
  /** The text before the model replaced it; an edit by hand sets none. */
  before: string | null;
  /** The conversation that `before` came from. */
  beforeFrom: string;
  /** The fingerprint of the message the note came from. */
  message: string;
  created: number;
  changed: number;
}

export interface Change {
  n: number;
  do: 'add' | 'replace' | 'remove';
  id: number;
  /** For `remove`, the text that was removed. */
  text: string;
  group: string;
  before: string | null;
  by: 'model' | 'user';
}

export interface LogEntry {
  n: number;
  do: Change['do'];
  id: number;
  at: number;
  message: string;
  prev: Note | null;
}

/** The record of one person, as `notes.export()` gives it. */
export interface State {
  /** The record format; see `CoreVersion`. */
  v: number;
  on: boolean;
  epoch: number;
  next: number;
  /** The number of the next change. */
  nextChange: number;
  notes: Note[];
  log: LogEntry[];
  forgotten: string[];
}

export interface Refusal {
  /** The position of the refused change in the model's answer. */
  index: number;
  reason: RefusalCode;
}

export interface UndoRefusal {
  n: number;
  reason: UndoRefusalCode;
}

export interface UsedNote {
  id: number;
  text: string;
}

export interface Person {
  id: string;
  name: string;
}

/** A note the app already has, for `notes.import`. */
export interface ImportNote {
  text: string;
  group?: string | null;
  person?: string | null;
  /**
   * When it was made, in milliseconds since 1970. Without it, or with 0, the date is not known and
   * is now, as is a later one. Anything but a whole number from 0 is refused as `date`.
   */
  created?: number | null;
}

/** What became of one note of an import. */
export interface ImportResult {
  /** The new note, or the one that is there when the reason is `known`; else null. */
  id: number | null;
  /** Null for a note that was taken. */
  reason: RefusalCode | null;
}

export interface Rules {
  remember?: string;
  skip?: string;
  wording?: string;
  groups?: { id: string; about: string }[];
  /** The group of a note with an unknown or missing group. */
  fallback?: string;
}

export interface Limits {
  notes: number;
  text: number;
  block: number;
  learnMs: number;
  recallMs: number;
}

/** One row of counters: a person, a day and numbers. */
export interface CounterRow {
  user: string;
  day: string;
  [counter: string]: string | number;
}

export interface Store {
  /** Null only when there is no record. A record that cannot be read or decrypted throws. */
  load(user: string): Promise<{ data: string; rev: unknown } | null>;
  /**
   * False when someone else wrote first. `rev` is null for a new record, and then a record that is
   * there must stay as it is. Every save makes another `rev`, and a record made again after `forget`
   * never gets one that an earlier record had: a random number will do, a counter that starts again
   * at 1 will not. Without that, notes can come back after `forget`.
   */
  save(user: string, data: string, rev: unknown, purgeAt: number | null): Promise<boolean>;
  /** The people whose `purgeAt` has come. */
  due(now: number, limit: number): Promise<string[]>;
  /** Adds to the counters of a person's day. */
  count(user: string, day: string, counters: Record<string, number>): Promise<void>;
  /** Rows of one person, or of everybody without `user`; `from` and `to` are included. */
  counts(query: { user?: string; from: string; to: string }): Promise<CounterRow[]>;
  /** Removes the record and the counters. */
  forget(user: string): Promise<void>;
}

export interface ModelRequest {
  system: string;
  user: string;
  /**
   * A JSON schema of the reply as text, for a model that can be held to one; undefined with a core
   * before 0.4.0. `JSON.parse` keeps the order of its fields, which matters.
   */
  schema?: string;
  signal: AbortSignal;
}

export interface ModelReply {
  text: string;
  tokensIn?: number;
  tokensOut?: number;
}

export type Model = (request: ModelRequest) => Promise<ModelReply>;

export type Wasm = WebAssembly.Module | BufferSource;

export interface Options {
  wasm?: Wasm | Promise<Wasm>;
  store: Store;
  model: Model;
  rules?: Rules | ((user: string) => Rules);
  limits?: Partial<Limits>;
  timeZone?: string;
  now?: () => number;
  waitUntil?: (promise: Promise<void>) => void;
}

export interface RecallResult {
  block: string;
  used: UsedNote[];
  total: number;
  error: ErrorCode | null;
}

export interface LearnOptions {
  message: string;
  /** The assistant's previous reply, whole: the core uses its last 2000 characters. */
  before?: string;
  /** The app's id of the conversation. */
  from?: string;
  people?: Person[];
  signal?: AbortSignal;
}

export interface LearnResult {
  changes: Change[];
  refused: Refusal[];
  asked: Asked | null;
  error: ErrorCode | null;
}

export interface StatsOptions {
  from: string;
  to: string;
  by?: 'day' | 'month';
}

export interface Totals {
  answers: number;
  withMemory: number;
  added: number;
  replaced: number;
  removed: number;
  undone: number;
  edited: number;
  tokensIn: number;
  tokensOut: number;
  recallMs: number;
  learnMs: number;
  learns: number;
  turnedOn: number;
  turnedOff: number;
  [failed: `failed_${string}`]: number;
}

export type OwnerTotals = Totals & { people: number };

export type Point<T> = T & { day?: string; month?: string };

export interface Summary<T extends Totals> {
  from: string;
  to: string;
  by: 'day' | 'month';
  totals: T;
  previous: T;
  series: Point<T>[];
}

export interface PersonStats extends Summary<Totals> {
  notes: { total: number; groups: Record<string, number> };
  /** The latest ten notes that have a `before`. */
  changed: Note[];
}

export interface OwnerStats extends Summary<OwnerTotals> {
  rates: { withMemory: number | null; undone: number | null; failed: number | null };
}

export interface UserMemory {
  recall(options: { message: string; signal?: AbortSignal }): Promise<RecallResult>;
  learn(options: LearnOptions): Promise<LearnResult>;
  undo(numbers: number[]): Promise<{ undone: Change[]; refused: UndoRefusal[] }>;
  notes: {
    list(): Promise<Note[]>;
    /** Null without a record. A person from whom nothing was learned may have an empty one. */
    export(): Promise<State | null>;
    /**
     * Writes a note by hand. The text of a removed note brings it back, as a new note. The error
     * `stale`: notes were cleared, a conversation dropped or memory switched while the model was
     * asked for the group. The note was not written; the call may be repeated.
     */
    add(text: string, options?: { people?: Person[] }): Promise<{ changes: Change[] }>;
    /**
     * Moves in up to 200 notes the app already has, in one save and without the model. The results
     * are in the order of the notes; a refused one does not stop the others. It may be repeated.
     */
    import(list: ImportNote[], options?: { people?: Person[] }): Promise<{ results: ImportResult[] }>;
    edit(id: number, text: string, group?: string): Promise<{ changes: Change[] }>;
    remove(id: number): Promise<{ changes: Change[] }>;
    clear(): Promise<void>;
  };
  drop(from: string[]): Promise<{ changes: Change[] }>;
  enabled(): Promise<boolean>;
  setEnabled(on: boolean, options?: { clear?: boolean }): Promise<void>;
  stats(options: StatsOptions): Promise<PersonStats>;
  /**
   * Removes the record and the counters of the person. What began before it writes no note after it:
   * a `learn` gives an empty result, a change by hand the error `stale`. docs/DESIGN.md, "Forget",
   * says what remains between processes.
   */
  forget(): Promise<void>;
}

/**
 * What the core is. It may take over from another one, or come back, when `reads` has every
 * record format saved so far.
 */
export interface CoreVersion {
  /** Null for a core from before 0.2.0, which has contract 0. */
  version: string | null;
  contract: number;
  /** The record formats it reads. */
  reads: number[];
  /** The record format it writes. */
  writes: number;
}

export interface Memory {
  /** Throws `contract` when this wrapper does not work with the core. */
  version(): Promise<CoreVersion>;
  forUser(userId: string): UserMemory;
  /** Whether the person directly asks to remember or to forget; no model and no store. */
  asks(message: string): Promise<Asked | null>;
  purge(options?: { limit?: number }): Promise<{ cleaned: number; failed: number; more: boolean }>;
  admin: { stats(options: StatsOptions): Promise<OwnerStats> };
}

export function createMemory(options: Options): Memory;
