import type { Model, ModelReply, ModelRequest, Store } from './index.js';

/** A string is the text of the answer; an Error is thrown by the model. */
export type Reply = string | ModelReply | Error;

export type Script = Reply[] | ((request: ModelRequest) => Reply | Promise<Reply>);

export type ScriptedModel = Model & {
  /** Every request the model got, in order. */
  requests: ModelRequest[];
};

export function memoryStore(): Store;
export function scriptedModel(script?: Script): ScriptedModel;
