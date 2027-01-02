// See what the library makes of a change: `pnpm build && pnpm playground`.
import { randomUUID } from "node:crypto";
import { readFile, readdir } from "node:fs/promises";
import {
  createServer,
  type IncomingMessage,
  type ServerResponse,
} from "node:http";
import { basename, join } from "node:path";
import { buffer, json } from "node:stream/consumers";

import type { DiffMask, DiffOptions } from "../index.js";
import { compare, time } from "./engine.mts";
import { listExperiments, parse, saveExperiment } from "./experiments.mts";
import { render } from "./render.mts";

const port = Number(process.env.PORT ?? 4747);
const here = import.meta.dirname;
const fixtures = join(here, "../fixtures");

/** The images last used, by id, the oldest first. */
const images = new Map<string, Buffer>();
const MOST_IMAGES = 30;

function keep(image: Buffer): string {
  const id = randomUUID();
  images.set(id, image);
  if (images.size > MOST_IMAGES) {
    const [oldest] = images.keys();
    images.delete(oldest!);
  }
  return id;
}

function image(id: string): Buffer {
  const found = images.get(id);
  if (!found) {
    throw new Error("This image is no longer held: open the pair again.");
  }
  images.delete(id);
  images.set(id, found);
  return found;
}

/** The fixtures, by group and name, with the files of each pair. */
async function listFixtures() {
  const words = (await readdir(join(fixtures, "words")))
    .filter((file) => file.endsWith(".base.png"))
    .map((file) => basename(file, ".base.png"))
    .map((name) => ({
      group: "words",
      name,
      title: name,
      files: [`words/${name}.base.png`, `words/${name}.head.png`],
    }));
  const pairs = (await readdir(join(fixtures, "pairs")))
    .filter((name) => !name.startsWith("."))
    .map((name) => ({
      group: "pairs",
      name,
      title: name,
      files: [`pairs/${name}/base.png`, `pairs/${name}/compare.png`],
    }));
  return [...words, ...pairs];
}

interface Pair {
  base: string;
  head: string;
  options: DiffOptions;
}

const withoutBytes = (mask: DiffMask | undefined) =>
  mask && { ...mask, data: undefined };

const api: Record<string, (input: never) => Promise<unknown>> = {
  list: async () => [
    ...(await listExperiments()).map((experiment) => ({
      group: "experiments",
      ...experiment,
    })),
    ...(await listFixtures()),
  ],
  render: async ({ source }: { source: string }) => {
    const experiment = parse("Untitled", source);
    const { base, head } = await render(source, experiment);
    const { title, note } = experiment;
    return { base: keep(base), head: keep(head), title, note };
  },
  fixture: async ({ group, name }: { group: string; name: string }) => {
    const found = (await listFixtures()).find(
      (fixture) => fixture.group === group && fixture.name === name,
    );
    if (!found) {
      throw new Error(`There is no fixture named ${group}/${name}.`);
    }
    const [base, head] = await Promise.all(
      found.files.map((file) => readFile(join(fixtures, file))),
    );
    return { base: keep(base!), head: keep(head!) };
  },
  diff: async ({ base, head, options }: Pair) => {
    const result = await compare(image(base), image(head), options);
    const { mask, shift } = result;
    const alignment = shift?.alignment;
    // The mask to draw is that of the two lined up, if they are.
    const data = (alignment?.mask ?? mask)?.data;
    return {
      mask: data && keep(data),
      result: {
        ...result,
        mask: withoutBytes(mask),
        shift: shift && {
          ...shift,
          alignment: alignment && {
            ...alignment,
            mask: withoutBytes(alignment.mask),
          },
        },
      },
    };
  },
  time: ({ base, head, options }: Pair) =>
    time(image(base), image(head), options),
  save: async ({ name, source }: { name: string; source: string }) => {
    await saveExperiment(name, source);
    return {};
  },
};

const assets: Record<string, [string, string]> = {
  "/": ["index.html", "text/html"],
  "/app.js": ["app.js", "text/javascript"],
  "/style.css": ["style.css", "text/css"],
};

async function answer(
  request: IncomingMessage,
  response: ServerResponse,
): Promise<void> {
  const send = (status: number, type: string, content: string | Buffer) => {
    response.writeHead(status, {
      "content-type": type,
      "cache-control": "no-store",
    });
    response.end(content);
  };
  const path = new URL(request.url ?? "/", "http://localhost").pathname;
  // Pages of other sites reach this port too. They cannot send these types
  // without asking first, and nothing here says yes.
  const type = request.headers["content-type"];
  const host = request.headers.host?.replace(/:\d+$/, "");
  if (host !== "localhost" && host !== "127.0.0.1") {
    return send(403, "text/plain", "Open the playground on localhost.");
  }

  if (request.method === "GET") {
    const asset = assets[path];
    if (asset) {
      const [file, mime] = asset;
      return send(
        200,
        `${mime}; charset=utf-8`,
        await readFile(join(here, "public", file)),
      );
    }
    const held = images.get(path.replace(/^\/images\//, ""));
    // JPEG and WebP go by this name too: browsers look at the bytes.
    return held
      ? send(200, "image/png", held)
      : send(404, "text/plain", "Not found");
  }

  try {
    if (path === "/images" && type === "application/octet-stream") {
      const id = keep(await buffer(request));
      return send(200, "application/json", JSON.stringify({ id }));
    }
    const call = api[path.replace(/^\/api\//, "")];
    if (!call || type !== "application/json") {
      return send(404, "application/json", '{"error":"Not found"}');
    }
    const value = await call((await json(request)) as never);
    send(200, "application/json", JSON.stringify(value));
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    send(400, "application/json", JSON.stringify({ error: message }));
  }
}

createServer((request, response) => {
  void answer(request, response).catch((error: unknown) => {
    console.error(error);
    response.destroy();
  });
}).listen(port, "127.0.0.1", () => {
  console.log(`Playground on http://localhost:${port}`);
});

// Leaving takes the worker and the browser along. Playwright listens to these
// signals too, and would close the browser alone.
for (const signal of ["SIGINT", "SIGTERM"] as const) {
  process.once(signal, () => process.exit());
}
