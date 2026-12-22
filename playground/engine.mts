// The addon, from the outside: starts the worker, and starts a new one when
// the addon was built again, or when a crash took it down.
import { fork, type ChildProcess } from "node:child_process";
import { readdir, stat } from "node:fs/promises";
import { join } from "node:path";

import type { DiffOptions, DiffResult } from "../index.js";
import type { Job, Step } from "./worker.mts";

const root = join(import.meta.dirname, "..");

interface Worker {
  process: ChildProcess;
  /** The build of the addon it holds. */
  build: number;
  /** The jobs it has not answered yet. */
  pending: Map<
    number,
    { resolve: (value: never) => void; reject: (error: Error) => void }
  >;
}

/** The one that takes new jobs. */
let worker: Worker | undefined;
let lastId = 0;

/** When the addon was last built. */
async function lastBuild(): Promise<number> {
  const addons = (await readdir(root)).filter((file) => file.endsWith(".node"));
  if (addons.length === 0) {
    throw new Error("The addon is not built: run `pnpm build`.");
  }
  const times = await Promise.all(
    addons.map(async (file) => (await stat(join(root, file))).mtimeMs),
  );
  return Math.max(...times);
}

/** Stop a worker that takes no new job, once it has answered the others. */
function retire(old: Worker): void {
  if (old !== worker && old.pending.size === 0) {
    old.process.kill();
  }
}

function start(build: number): Worker {
  const child = fork(join(import.meta.dirname, "worker.mts"), {
    serialization: "advanced",
  });
  const started: Worker = { process: child, build, pending: new Map() };
  const { pending } = started;
  child.on(
    "message",
    (answer: { id: number; value: never; error?: string }) => {
      const job = pending.get(answer.id);
      pending.delete(answer.id);
      if (answer.error === undefined) {
        job?.resolve(answer.value);
      } else {
        job?.reject(new Error(answer.error));
      }
      retire(started);
    },
  );
  child.on("exit", (code, signal) => {
    if (worker === started) {
      worker = undefined;
    }
    for (const { reject } of pending.values()) {
      reject(new Error(`The comparison crashed (${signal ?? code}).`));
    }
    pending.clear();
  });
  return started;
}

async function run<T>(job: Omit<Job, "id">): Promise<T> {
  const build = await lastBuild();
  if (worker?.build !== build) {
    const old = worker;
    worker = start(build);
    if (old) {
      retire(old);
    }
  }
  const { process: child, pending } = worker;
  const id = ++lastId;
  return new Promise<T>((resolve, reject) => {
    pending.set(id, { resolve, reject });
    child.send({ ...job, id } satisfies Job);
  });
}

export function compare(
  base: Buffer,
  head: Buffer,
  options: DiffOptions,
): Promise<DiffResult> {
  return run({ base, head, options, time: false });
}

/** What each option that is on costs, on top of those before it. */
export function time(
  base: Buffer,
  head: Buffer,
  options: DiffOptions,
): Promise<Step[]> {
  return run({ base, head, options, time: true });
}
