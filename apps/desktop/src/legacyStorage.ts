// The old pathfinder names live here on purpose: they are what older installs wrote.
//
// Web storage under the names from before Commonshell was renamed. Saved
// settings, drafts, tabs and the phone web app's device key and paired Macs
// were kept under `pf.*`; they are now under `cs.*`. Imported first by each
// entry point, so the copy is made before anything reads storage.

/** The key prefix storage had before the rename. */
export const OLD_PREFIX = "pf.";
const PREFIX = "cs.";
/** Set once the old keys have been copied, so they are copied only once. */
const DONE = "cs.storage.carried-over";

/**
 * Copy every `pf.*` key in `storage` to its `cs.*` name, once, never over a
 * `cs.*` key that is already there. The old keys stay, so a version from
 * before the rename (kept for one release) still finds them. Returns how many
 * keys were copied.
 */
export function carryOver(storage: Storage): number {
  if (storage.getItem(DONE)) return 0;
  const old: string[] = [];
  for (let i = 0; i < storage.length; i++) {
    const k = storage.key(i);
    if (k?.startsWith(OLD_PREFIX)) old.push(k);
  }
  let copied = 0;
  for (const k of old) {
    const name = PREFIX + k.slice(OLD_PREFIX.length);
    const v = storage.getItem(k);
    if (v !== null && storage.getItem(name) === null) {
      storage.setItem(name, v);
      copied++;
    }
  }
  storage.setItem(DONE, "1");
  return copied;
}

/** The pairing code's prefix from before the rename (`pf1.<code>`). */
const OLD_PAIR_PREFIX = "pf1.";

/**
 * A pairing code as the Mac reads it: `cs1.<code>`. A code may come bare (a
 * link's `#pair=`), or with either prefix: a Mac from before the rename shows
 * `pf1.` codes, which pair the same way.
 */
export function pairCode(code: string): string {
  const bare = code.startsWith(OLD_PAIR_PREFIX) ? code.slice(OLD_PAIR_PREFIX.length) : code.replace(/^cs1\./, "");
  return `cs1.${bare}`;
}

for (const storage of [() => localStorage, () => sessionStorage]) {
  try {
    carryOver(storage());
  } catch {
    /* storage unavailable (private mode) */
  }
}
