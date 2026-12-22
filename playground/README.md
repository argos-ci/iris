# Playground

See what the library makes of a change, on real pages:

```bash
pnpm build && pnpm playground
```

It opens on <http://localhost:4747>, or on the port in `PORT`. Edit a page, turn
options on and off, and see what the diff says and what each option costs. The
fixtures are there too, and any two images dropped on the page.

Pages are drawn by the Chrome installed on the machine, or by the one at
`CHROME_PATH`.

## Experiments

An experiment is an HTML file in [`experiments`](experiments) that holds both
sides of a change. The header comment is optional, and so is everything in it:

```html
<!--
title: Words replaced
note: What the reader should see.
width: 520
scale: 2
scheme: dark
-->
<p>Content that only moved is {{outlined|lined up side by side}}.</p>
```

`{{before|after}}` is what differs, and either side may be empty. A few styles
are added around it, unless it is a whole page with its own `<html>`. **Save**
writes the file.

## What the page shows

- **Mask** shows the diff as it is without `words`, **Words** what a viewer can
  do with them, and **Debug** everything the result holds. In Debug, what
  `words` hides from the mask without marking it anywhere is in orange: text
  that only moved belongs there, and nothing else does.
- **Time it** gives the median cost of each option that is on, for the pair in
  view.

To try a change to the Rust code, run `pnpm build` and click **Compare again**:
the new build is picked up without a restart.

## Text as a CI draws it

Text is not drawn alike on macOS and on the Linux machines of a CI. To see it as
CI does, run Chrome in a container and point the playground at it:

```bash
v=$(node -p 'require("playwright-core/package.json").version')
docker run --rm --init -p 127.0.0.1:3111:3000 \
  mcr.microsoft.com/playwright:v$v-noble \
  npx -y playwright@$v run-server --port 3000 --host 0.0.0.0
```

```bash
IRIS_BROWSER_WS=ws://127.0.0.1:3111/ pnpm playground
```
