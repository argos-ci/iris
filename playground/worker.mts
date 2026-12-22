// Runs the addon in a process of its own: Node.js cannot unload one, so this
// process is replaced when a new build shows up.
import { performance } from "node:perf_hooks";

import { diff, type DiffOptions } from "../index.js";

export interface Job {
  id: number;
  base: Buffer;
  head: Buffer;
  options: DiffOptions;
  /** Tell what each option costs, not what the comparison finds. */
  time: boolean;
}

export interface Step {
  name: string;
  /** Median of the comparison with this step and those before, in ms. */
  total: number;
  /** What this step adds to those before. */
  added: number;
}

const MOST_ROUNDS = 15;
/** Past this time, large images do with fewer rounds. In ms. */
const LONG = 3000;
const LEAST_ROUNDS = 5;

/** The options asked for, with one more of those that are on at each step. */
function steps(options: DiffOptions): [string, DiffOptions][] {
  const on = Object.entries(options)
    .filter(([, value]) => value === true)
    .map(([name]) => name);
  let current: DiffOptions = {
    ...options,
    ...Object.fromEntries(on.map((name) => [name, false])),
  };
  const list: [string, DiffOptions][] = [["decode + scan", current]];
  for (const name of on) {
    current = { ...current, [name]: true };
    list.push([name, current]);
  }
  return list;
}

async function bench({ base, head, options }: Job): Promise<Step[]> {
  const list = steps(options).map(([name, options]) => ({
    name,
    options,
    times: [] as number[],
  }));
  const began = performance.now();
  // In turns, so that whatever else the machine does falls on every step.
  // The first round warms up and does not count.
  for (let round = 0; round <= MOST_ROUNDS; round++) {
    if (round > LEAST_ROUNDS && performance.now() - began > LONG) {
      break;
    }
    for (const step of list) {
      const start = performance.now();
      await diff(base, head, step.options);
      if (round > 0) {
        step.times.push(performance.now() - start);
      }
    }
  }
  let before = 0;
  return list.map(({ name, times }) => {
    times.sort((a, b) => a - b);
    const total = times[times.length >> 1]!;
    const added = total - before;
    before = total;
    return { name, total, added };
  });
}

process.on("message", async (job: Job) => {
  try {
    const value = job.time
      ? await bench(job)
      : await diff(job.base, job.head, job.options);
    process.send!({ id: job.id, value });
  } catch (error) {
    process.send!({ id: job.id, error: String(error) });
  }
});
process.on("disconnect", () => process.exit());
