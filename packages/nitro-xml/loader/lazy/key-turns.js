// SPDX-License-Identifier: MIT
/**
 * Keys keep the order they were pressed in while one of them has something to finish first: a selection replace, or a
 * caret move that reads the page the earlier keys paint. Such a key opens a hold, and every key pressed after it waits.
 * A key pressed before it does not, also when the hold opens later: the hold may be waiting for that very key.
 */
export function keyTurns() {
  let last = 0;
  const holds = [];
  return {
    /** The turn of a key pressed now. */
    next: () => ++last,
    /**
     * What the key of `turn` still waits for, or null. Ask again after each wait, with nothing else awaited between the
     * last answer and the key's own work: a key that waited beside this one may have opened a hold of its own.
     */
    ahead: (turn) => holds.find((h) => h.turn < turn)?.over || null,
    /** Keys after `turn` wait until the returned function is called. */
    hold(turn) {
      let open;
      const h = { turn, over: new Promise((r) => (open = r)) };
      holds.push(h);
      return () => {
        const i = holds.indexOf(h);
        if (i >= 0) holds.splice(i, 1);
        open();
      };
    },
  };
}
