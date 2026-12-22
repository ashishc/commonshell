// Runs Selenium IDE .side files against an Unreal game. The commands are in
// SPEC.md; `game` is the editor as server.mjs reaches it (see makeGame there).

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** `actor=Door@bIsOpen` -> the actor's label in the level, and one of its properties. */
export function parseLocator(target) {
  const m = /^actor=([^@]+)(?:@(.+))?$/.exec(target ?? "");
  if (!m) throw new Error(`"${target}": a locator is actor=<label>, or actor=<label>@<property>`);
  return { label: m[1], property: m[2] };
}

const text = (v) => (typeof v === "string" ? v : JSON.stringify(v ?? null));

function commands(game, { implicitMs, pollMs }, state) {
  // Tries until `check` returns nothing; then its last complaint is the error.
  const until = async (ms, check) => {
    const end = Date.now() + ms;
    for (;;) {
      const wrong = await check();
      if (!wrong) return;
      if (Date.now() >= end) throw new Error(`${wrong} (after ${ms} ms)`);
      await sleep(pollMs);
    }
  };
  const ms = (value) => (value ? Number(value) : 15_000);
  const present = (want) => (target, limit) => until(limit, async () => {
    const { label } = parseLocator(target);
    return (await game.actorExists(label)) === want ? "" : `${label} is ${want ? "not in the level" : "still in the level"}`;
  });
  const isText = (target, want, limit) => until(limit, async () => {
    const { label, property } = parseLocator(target);
    if (!property) throw new Error(`"${target}": add @<property> to say what to read`);
    if (!(await game.actorExists(label))) return `${label} is not in the level`;
    const got = text(await game.property(label, property));
    return got === want ? "" : `expected "${want}", got "${got}"`;
  });
  const isPlaying = (want) => until(30_000, async () => ((await game.status()).playing === want ? "" : `the game did not ${want ? "start" : "stop"}`));

  return {
    open: async (path) => {
      if ((await game.status()).playing) { await game.play("stop"); await isPlaying(false); }
      await game.openLevel(path);
    },
    play: async () => {
      if ((await game.status()).playing) return;
      state.started = true;
      await game.play("start");
      await isPlaying(true);
    },
    stop: async () => { await game.play("stop"); await isPlaying(false); state.started = false; },
    console: (cmd) => game.console(cmd),
    pause: (t, v) => sleep(Number(t || v)),
    waitForElementPresent: (t, v) => present(true)(t, ms(v)),
    waitForElementNotPresent: (t, v) => present(false)(t, ms(v)),
    assertElementPresent: (t) => present(true)(t, implicitMs),
    assertElementNotPresent: (t) => present(false)(t, implicitMs),
    assertText: (t, v) => isText(t, v, implicitMs),
    waitForText: (t, v) => isText(t, v, 15_000),
    assertLogPresent: (t) => until(implicitMs, async () => ((await game.logSince(state.mark)).includes(t) ? "" : `the log does not have "${t}"`)),
    assertLogNotPresent: async (t) => { if ((await game.logSince(state.mark)).includes(t)) throw new Error(`the log has "${t}"`); },
    captureScreenshot: async (name) => ({ file: await game.screenshot(name || "screenshot") }),
  };
}

export async function runSide(side, game, { only, implicitMs = 5000, pollMs = 200 } = {}) {
  const all = side.tests ?? [];
  if (!all.length) throw new Error("the .side file has no tests");
  const chosen = only ? all.filter((t) => t.name === only) : all;
  const empty = chosen.find((t) => !t.commands?.length);
  if (empty) throw new Error(`the test "${empty.name}" has no steps`);
  if (!chosen.length) throw new Error(`no test called "${only}"; the file has: ${all.map((t) => t.name).join(", ")}`);

  const tests = [];
  for (const t of chosen) {
    const state = { started: false, mark: await game.logMark() };
    const known = commands(game, { implicitMs, pollMs }, state);
    const steps = [];
    let failed = false;
    try {
      for (const { command, target = "", value = "" } of t.commands) {
        const step = { command, target, value };
        steps.push(step);
        if (failed || command.startsWith("//")) { step.status = "skipped"; continue; }
        try {
          if (!Object.hasOwn(known, command)) throw new Error(`unknown command ${command}; known: ${Object.keys(known).join(", ")}`);
          Object.assign(step, await known[command](target, value));
          step.status = "passed";
        } catch (e) {
          step.status = "failed";
          step.error = e.message;
          failed = true;
        }
      }
    } finally {
      if (state.started) await known.stop().catch(() => {}); // the step's own error matters more
    }
    tests.push({ name: t.name, passed: !failed, steps });
  }
  const passed = tests.every((t) => t.passed);
  const failures = tests.flatMap((t) => t.steps.filter((s) => s.status === "failed").map((s) => `${t.name}: ${`${s.command} ${s.target}`.trim()}: ${s.error}`));
  return {
    passed, tests,
    ...(passed ? {} : { learning: `Once you know the cause, record it (memory_record, kind failed, with why and instead). What failed: ${failures.join("; ")}` }),
  };
}
