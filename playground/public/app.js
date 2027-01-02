const $ = (selector) => document.querySelector(selector);

// What can be drawn over the images. `on` says in which presets.
const LAYERS = [
  { key: "mask", label: "mask", on: ["mask", "words", "debug"] },
  { key: "removed", label: "removed", on: ["words", "debug"] },
  { key: "added", label: "added", on: ["words", "debug"] },
  { key: "cut", label: "cut", on: ["words", "debug"] },
  { key: "hidden", label: "lines hidden", on: ["debug"] },
  // Differences `words` takes out of the mask and marks nowhere. Text that
  // only moved, one hopes: look for anything else here.
  { key: "lost", label: "hidden, not marked", on: ["debug"] },
  { key: "moved", label: "moved blocks", on: ["debug"] },
];

const TEMPLATE = `<!--
title: New experiment
note: What the reader should see.
width: 520
scale: 1
scheme: light
-->
<p>
  Change {{a word|two words}} of this paragraph and what follows moves, some of
  it to the next line.
</p>
`;

const color = (name) =>
  getComputedStyle(document.documentElement).getPropertyValue(`--${name}`);

const state = {
  /** The experiments and the fixtures. Only the first have a source. */
  items: [],
  /** Ids of the two images, and the images themselves. */
  pair: undefined,
  images: undefined,
  result: undefined,
  mask: undefined,
};

async function call(name, input = {}) {
  const response = await fetch(`/api/${name}`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
  const value = await response.json();
  if (!response.ok) {
    throw new Error(value.error);
  }
  return value;
}

function load(id) {
  return new Promise((resolve, reject) => {
    const image = new Image();
    image.onload = () => resolve(image);
    image.onerror = () => reject(new Error("This image cannot be displayed."));
    image.src = `/images/${id}`;
  });
}

// One thing at a time: what was asked last wins, whatever comes back first.
let turn = 0;
async function attempt(work) {
  const mine = ++turn;
  const current = () => mine === turn;
  $("#stage").classList.add("busy");
  $("#error").hidden = true;
  try {
    await work(current);
  } catch (error) {
    if (current()) {
      $("#error").textContent = error.message;
      $("#error").hidden = false;
    }
  } finally {
    if (current()) {
      $("#stage").classList.remove("busy");
    }
  }
}

function options() {
  const form = $("#options");
  const boxes = form.querySelectorAll("[type=checkbox]");
  return {
    // Time it adds them one by one, in this order.
    ...Object.fromEntries(
      Array.from(boxes, ({ name, checked }) => [name, checked]),
    ),
    antialiasing:
      form.antialiasing.value === "false" ? false : form.antialiasing.value,
    threshold: Number(form.threshold.value),
  };
}

async function open(pair, current) {
  const [base, head] = await Promise.all([load(pair.base), load(pair.head)]);
  if (current()) {
    Object.assign(state, { pair, images: { base, head } });
    await compare(current);
  }
}

/** Whether the options changed since the last comparison was asked for. */
let stale = false;

async function compare(current) {
  do {
    stale = false;
    const asked = options();
    const answer = await call("diff", { ...state.pair, options: asked });
    const mask = answer.mask && current() && (await load(answer.mask));
    if (!current()) {
      return;
    }
    const { result } = answer;
    Object.assign(state, { result, mask });
    $("#cost").textContent =
      "The median of up to 15 comparisons for each option, decoding included.";
    $("#json").textContent = JSON.stringify(result, null, 2);
    facts(result, asked);
    draw();
  } while (stale);
}

/** Compare again, once what is under way is done if it is not yet. */
function recompare() {
  if ($("#stage").classList.contains("busy")) {
    stale = true;
  } else if (state.pair) {
    void attempt(compare);
  }
}

/** Rows of an image in the view: all of them, unless the two are lined up. */
function runs(side) {
  const alignment = state.result.shift?.alignment;
  const height = state.images[side].naturalHeight;
  return alignment ? alignment[side] : [{ sourceY: 0, y: 0, height }];
}

/** Where a rectangle of an image is in the view: cut, if the image is. */
function place(rect, side) {
  return runs(side).flatMap((run) => {
    const y0 = Math.max(rect.y, run.sourceY);
    const y1 = Math.min(rect.y + rect.height, run.sourceY + run.height);
    const y = y0 - run.sourceY + run.y;
    return y0 < y1 ? [{ ...rect, y, height: y1 - y0 }] : [];
  });
}

/** The mask in a color, without what is in `out`. */
function tint(name, out, onlyIn) {
  const { width, height } = $("#head");
  const canvas = new OffscreenCanvas(width, height);
  const context = canvas.getContext("2d");
  context.drawImage(state.mask, 0, 0);
  context.globalCompositeOperation = "source-in";
  context.fillStyle = color(name);
  context.fillRect(0, 0, width, height);
  if (onlyIn) {
    context.globalCompositeOperation = "destination-in";
    context.fillStyle = "#000";
    const areas = new Path2D();
    for (const { x, y, width, height } of onlyIn) {
      areas.rect(x, y, width, height);
    }
    context.fill(areas);
  }
  for (const { x, y, width, height } of out) {
    context.clearRect(x, y, width, height);
  }
  return canvas;
}

/** Every mark of the result, where it goes in the view. */
function marks() {
  const { words = [], shift } = state.result;
  const all = (key) => words.flatMap((change) => change[key]);
  const moved = (side) =>
    (shift?.segments ?? []).flatMap(({ x, dx, baseY, headY, width, height }) =>
      place(
        side === "base"
          ? { x: x - dx, y: baseY, width, height }
          : { x, y: headY, width, height },
        side,
      ),
    );
  return {
    removed: all("removed").flatMap((rect) => place(rect, "base")),
    added: all("added").flatMap((rect) => place(rect, "head")),
    cut: all("cut").flatMap((rect) => place(rect, "head")),
    // Already in the pixels of the mask in view.
    hidden: all("hidden"),
    // The mask of an alignment comes without what moved.
    shifted: shift && !shift.alignment ? shift.hidden : [],
    moved: { base: moved("base"), head: moved("head") },
  };
}

function draw() {
  const { images, result, mask } = state;
  if (!result) {
    return;
  }
  const layers = Object.fromEntries(
    Array.from($("#layers").querySelectorAll("input"), ({ name, checked }) => [
      name,
      checked,
    ]),
  );
  const height = result.shift?.alignment?.height ?? result.height;
  const contexts = {};
  for (const side of ["base", "head"]) {
    const canvas = $(`#${side}`);
    Object.assign(canvas, { width: result.width, height });
    const context = (contexts[side] = canvas.getContext("2d"));
    // Rows the other image is alone to have.
    context.fillStyle = "#8884";
    context.fillRect(0, 0, canvas.width, height);
    for (const { sourceY, y, height } of runs(side)) {
      const { naturalWidth: width } = images[side];
      context.clearRect(0, y, width, height);
      context.drawImage(
        images[side],
        ...[0, sourceY, width, height],
        ...[0, y, width, height],
      );
    }
  }

  const found = marks();
  const fill = (side, rects, name, alpha) => {
    contexts[side].fillStyle = color(name);
    contexts[side].globalAlpha = alpha;
    for (const { x, y, width, height } of rects) {
      contexts[side].fillRect(x, y, width, height);
    }
    contexts[side].globalAlpha = 1;
  };
  const outline = (side, rects, name) => {
    contexts[side].strokeStyle = color(name);
    for (const { x, y, width, height } of rects) {
      contexts[side].strokeRect(x + 0.5, y + 0.5, width - 1, height - 1);
    }
  };

  if (mask) {
    // The preset that shows words is what a viewer would do with them: out of
    // the mask go the lines they are on.
    const out = layers.added || layers.removed ? found.hidden : [];
    if (layers.mask) {
      contexts.head.globalAlpha = 0.75;
      contexts.head.drawImage(tint("mask", [...found.shifted, ...out]), 0, 0);
      contexts.head.globalAlpha = 1;
    }
    if (layers.lost && found.hidden.length > 0) {
      const marked = [...found.added, ...found.cut, ...found.shifted];
      contexts.head.drawImage(tint("lost", marked, found.hidden), 0, 0);
    }
  }
  if (layers.moved) {
    outline("base", found.moved.base, "moved");
    outline("head", found.moved.head, "moved");
  }
  if (layers.hidden) {
    outline("head", found.hidden, "hidden");
  }
  if (layers.removed) {
    fill("base", found.removed, "removed", 0.3);
  }
  if (layers.added) {
    fill("head", found.added, "added", 0.3);
  }
  if (layers.cut) {
    fill("head", found.cut, "cut", 0.6);
  }
  resize();
}

function resize() {
  const zoom = $("#zoom").value;
  for (const side of ["base", "head"]) {
    const canvas = $(`#${side}`);
    const fit = zoom === "fit";
    canvas.style.width = fit ? "" : `${canvas.width * Number(zoom)}px`;
    canvas.style.maxWidth = fit ? "100%" : "none";
    canvas.classList.toggle("pixels", Number(zoom) > 1);
  }
}

function facts(result, asked) {
  const { words, shift } = result;
  const count = (value) => value.toLocaleString("en");
  const rows = {
    canvas: `${result.width} × ${result.height}`,
    score: `${(result.score * 100).toFixed(2)}%, ${count(result.diffPixels)} pixels`,
    moved: shift
      ? `${count(shift.segments.length)} blocks, ${
          shift.alignment ? "lined up" : "not lined up"
        }`
      : "nothing",
    words: words
      ? `${count(words.length)} ${words.length === 1 ? "text" : "texts"}: ${[
          "removed",
          "added",
          "cut",
        ]
          .map(
            (key) =>
              `${count(words.flatMap((text) => text[key]).length)} ${key}`,
          )
          .join(", ")}`
      : asked.words
        ? "the images are the same"
        : "not asked for",
    fingerprint: result.fingerprint ?? "none",
  };
  $("#facts").replaceChildren(
    ...Object.entries(rows).flatMap(([name, value]) => {
      const [term, description] = ["dt", "dd"].map((tag) =>
        document.createElement(tag),
      );
      term.textContent = name;
      description.textContent = value;
      return [term, description];
    }),
  );
}

async function measure() {
  const button = $("#time");
  const { pair } = state;
  if (!pair) {
    return;
  }
  button.disabled = true;
  $("#cost").textContent = "Timing…";
  try {
    const steps = await call("time", { ...pair, options: options() });
    if (pair !== state.pair) {
      return;
    }
    const most = Math.max(...steps.map(({ added }) => added));
    const table = document.createElement("table");
    for (const { name, total, added } of steps) {
      const row = table.insertRow();
      row.insertCell().textContent = name;
      const sign = table.rows.length > 1 && added >= 0 ? "+" : "";
      row.insertCell().textContent = `${sign}${added.toFixed(2)} ms`;
      const bar = document.createElement("i");
      bar.style.width = `${Math.max(0, (100 * added) / most)}%`;
      bar.title = `${total.toFixed(2)} ms up to here`;
      row.insertCell().append(bar);
    }
    const total = table.insertRow();
    total.insertCell().textContent = "total";
    total.insertCell().textContent = `${steps.at(-1).total.toFixed(2)} ms`;
    total.insertCell();
    $("#cost").replaceChildren(table);
  } catch (error) {
    $("#cost").textContent = error.message;
  } finally {
    button.disabled = false;
  }
}

function setLayers(preset) {
  for (const { key, on } of LAYERS) {
    $(`#layers [name=${key}]`).checked = on.includes(preset);
  }
  for (const button of $("#presets").children) {
    button.setAttribute(
      "aria-pressed",
      String(button.dataset.preset === preset),
    );
  }
  draw();
}

function describe(title, note) {
  $("#title").textContent = title;
  $("#note").textContent = note;
  document.title = `${title} · iris playground`;
}

async function renderSource(current) {
  const source = $("#source").value;
  const { title, note, ...pair } = await call("render", { source });
  if (current()) {
    describe(title, note);
    await open(pair, current);
  }
}

/** The wait for a pause in the typing. */
let typing;

/** Say in the address what is open, and show which item it is, if any. */
function setAddress(hash) {
  $("#saved").textContent = "";
  history.replaceState(null, "", hash);
  for (const link of document.querySelectorAll("nav a")) {
    link.setAttribute("aria-current", String(link.hash === hash));
  }
}

function edit(name, source) {
  $("#editor").hidden = false;
  $("#save").name.value = name;
  $("#source").value = source;
  void attempt(renderSource);
}

/** Open what the address says: `#new`, `#experiments/NAME`, `#pairs/NAME`… */
function navigate() {
  clearTimeout(typing);
  if (location.hash === "#new") {
    setAddress("#new");
    edit("", TEMPLATE);
    return;
  }
  const item =
    state.items.find(
      ({ group, name }) => location.hash === `#${group}/${name}`,
    ) ?? state.items[0];
  const { group, name, title, note, source } = item;
  setAddress(`#${group}/${name}`);
  describe(title, note ?? `fixtures/${group}`);
  if (source !== undefined) {
    edit(name, source);
    return;
  }
  $("#editor").hidden = true;
  void attempt(async (current) =>
    open(await call("fixture", { group, name }), current),
  );
}

async function refresh() {
  state.items = await call("list");
  for (const list of document.querySelectorAll("nav ul")) {
    const items = state.items.filter(({ group }) => group === list.id);
    list.replaceChildren(
      ...items.map(({ group, name, title }) => {
        const item = document.createElement("li");
        const link = document.createElement("a");
        link.textContent = title;
        link.href = `#${group}/${name}`;
        item.append(link);
        return item;
      }),
    );
  }
}

function openFiles(files) {
  const [base, head] = [...files].sort((a, b) => a.name.localeCompare(b.name));
  void attempt(async (current) => {
    if (!head) {
      throw new Error("Two images are needed, the base and the head.");
    }
    clearTimeout(typing);
    setAddress("#files");
    $("#editor").hidden = true;
    describe(`${base.name} → ${head.name}`, "");
    const send = async (file) => {
      const response = await fetch("/images", {
        method: "POST",
        headers: { "content-type": "application/octet-stream" },
        body: file,
      });
      return (await response.json()).id;
    };
    await open({ base: await send(base), head: await send(head) }, current);
  });
}

for (const { key, label } of LAYERS) {
  const item = document.createElement("label");
  const [input, swatch] = [
    document.createElement("input"),
    document.createElement("i"),
  ];
  Object.assign(input, { type: "checkbox", name: key });
  swatch.style.background = `var(--${key})`;
  input.onchange = draw;
  item.append(input, swatch, label);
  $("#layers").append(item);
}

$("#presets").onclick = ({ target }) => {
  if (target.dataset.preset) {
    setLayers(target.dataset.preset);
  }
};
$("#zoom").onchange = resize;
$("#time").onclick = () => void measure();
$("#options").oninput = () => {
  $("#sensitivity").textContent = $("#options").threshold.value;
  recompare();
};
$("#again").onclick = recompare;

$("#source").oninput = () => {
  $("#saved").textContent = "";
  clearTimeout(typing);
  typing = setTimeout(() => void attempt(renderSource), 400);
};
$("#new").onclick = () => {
  setAddress("#new");
  navigate();
  $("#source").focus();
};
$("#save").onsubmit = async (event) => {
  event.preventDefault();
  const name = $("#save").name.value;
  try {
    await call("save", { name, source: $("#source").value });
    await refresh();
    setAddress(`#experiments/${name}`);
    $("#saved").textContent = `Saved to playground/experiments/${name}.html`;
  } catch (error) {
    $("#saved").textContent = error.message;
  }
};

$("#files").onchange = ({ target }) => openFiles(target.files);
document.ondragover = (event) => {
  event.preventDefault();
  document.body.classList.add("dropping");
};
document.ondragleave = (event) => {
  if (!event.relatedTarget) {
    document.body.classList.remove("dropping");
  }
};
document.ondrop = (event) => {
  event.preventDefault();
  document.body.classList.remove("dropping");
  openFiles(event.dataTransfer.files);
};
document.onkeydown = ({ key, target, metaKey, ctrlKey, altKey }) => {
  const typingText = target.matches("textarea, input[name='name']");
  const preset = $("#presets").children[Number(key) - 1];
  if (preset && !typingText && !metaKey && !ctrlKey && !altKey) {
    setLayers(preset.dataset.preset);
  }
};
window.onhashchange = navigate;

setLayers("words");
await refresh();
navigate();
