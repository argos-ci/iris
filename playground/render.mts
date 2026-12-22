// Screenshots of the two sides of an experiment, taken the way the Argos SDKs
// take them: by Playwright, full page, animations off.
import { chromium, type Browser } from "playwright-core";

import { side, type Settings } from "./experiments.mts";

let browser: Promise<Browser> | undefined;

function launch(): Promise<Browser> {
  // Chrome in a Linux container, to see text as CI draws it: see the README.
  const remote = process.env.IRIS_BROWSER_WS;
  if (remote) {
    return chromium.connect(remote);
  }
  const executablePath = process.env.CHROME_PATH;
  return chromium.launch(
    executablePath ? { executablePath } : { channel: "chrome" },
  );
}

function open(): Promise<Browser> {
  const forget = () => {
    browser = undefined;
  };
  // Closed or not found, look for one again next time.
  browser ??= launch().then(
    (opened) => opened.once("disconnected", forget),
    (error: unknown) => {
      forget();
      throw error;
    },
  );
  return browser;
}

/** What an experiment gets for free, so that it only holds what it shows. */
const page = (body: string) =>
  /<html[\s>]/i.test(body)
    ? body
    : `<!doctype html>
<meta charset="utf-8" />
<style>
  :root { color-scheme: light dark; }
  body {
    margin: 0;
    padding: 24px;
    background: light-dark(#fff, #16181d);
    color: light-dark(#1f2328, #e6e8eb);
    font: 14px/20px Inter, "Liberation Sans", Arial, sans-serif;
  }
  p { margin: 0 0 12px; }
</style>
${body}`;

export async function render(
  source: string,
  { width, scale, scheme }: Settings,
): Promise<{ base: Buffer; head: Buffer }> {
  const context = await (
    await open()
  ).newContext({
    viewport: { width, height: 200 },
    deviceScaleFactor: scale,
    colorScheme: scheme,
  });
  try {
    const shoot = async (which: "base" | "head") => {
      const tab = await context.newPage();
      await tab.setContent(page(side(source, which)));
      return tab.screenshot({ fullPage: true, animations: "disabled" });
    };
    const [base, head] = await Promise.all([shoot("base"), shoot("head")]);
    return { base, head };
  } finally {
    await context.close();
  }
}
