// An experiment is one HTML file holding both sides of a change:
//
//   <!--
//   title: Words replaced in a paragraph
//   note: What the reader should see, and why it matters.
//   width: 640
//   scale: 2
//   scheme: dark
//   -->
//   <p>What only moved is {{outlined apart|lined up side by side}}.</p>
//
// `{{before|after}}` is what differs: the base image is rendered with the
// first half, the head image with the second. Either may be empty.
import { readFile, readdir, writeFile } from "node:fs/promises";
import { basename, join } from "node:path";

export interface Settings {
  /** Width of the viewport, in CSS pixels. */
  width: number;
  /** Device pixels per CSS pixel. */
  scale: number;
  scheme: "light" | "dark";
}

export interface Experiment extends Settings {
  name: string;
  title: string;
  note: string;
  source: string;
}

const directory = join(import.meta.dirname, "experiments");
const VARIANT = /\{\{((?:(?!\}\}|\|).)*)\|(.*?)\}\}/gs;

/** The HTML of one side. */
export function side(source: string, which: "base" | "head"): string {
  return source.replace(VARIANT, (_, before: string, after: string) =>
    which === "base" ? before : after,
  );
}

function number(
  value: string | undefined,
  fallback: number,
  most: number,
): number {
  const parsed = Number(value);
  return parsed > 0 ? Math.min(parsed, most) : fallback;
}

export function parse(name: string, source: string): Experiment {
  const header = /^\s*<!--([\s\S]*?)-->/.exec(source)?.[1] ?? "";
  const fields: Record<string, string> = {};
  let last = "";
  for (const line of header.split("\n")) {
    const field = /^(\w+):\s*(.*)$/.exec(line.trim());
    if (field) {
      last = field[1]!;
      fields[last] = field[2]!;
    } else if (last && line.trim()) {
      // A note may run over several lines.
      fields[last] += ` ${line.trim()}`;
    }
  }
  return {
    name,
    title: fields.title || name,
    note: fields.note ?? "",
    width: number(fields.width, 640, 4000),
    scale: number(fields.scale, 1, 4),
    scheme: fields.scheme === "dark" ? "dark" : "light",
    source,
  };
}

export async function listExperiments(): Promise<Experiment[]> {
  const files = (await readdir(directory)).filter((file) =>
    file.endsWith(".html"),
  );
  return Promise.all(
    files
      .sort()
      .map(async (file) =>
        parse(
          basename(file, ".html"),
          await readFile(join(directory, file), "utf8"),
        ),
      ),
  );
}

export async function saveExperiment(
  name: string,
  source: string,
): Promise<void> {
  if (!/^[a-z0-9][a-z0-9-]*$/.test(name)) {
    throw new Error("Name it with lowercase letters, digits and dashes.");
  }
  await writeFile(join(directory, `${name}.html`), source);
}
