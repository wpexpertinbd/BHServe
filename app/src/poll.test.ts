import test from "node:test";
import assert from "node:assert/strict";
import { askNow } from "./poll.ts";

const idle = { hidden: false, busy: false, asking: false, answered: true };

test("a page nobody sees rests, but not before its first answer", () => {
  assert.equal(askNow(idle), true);
  assert.equal(askNow({ ...idle, hidden: true }), false);
  assert.equal(askNow({ ...idle, hidden: true, answered: false }), true);
});

test("one question at a time, and none during an action", () => {
  for (const hidden of [false, true]) for (const answered of [false, true]) {
    assert.equal(askNow({ hidden, answered, busy: true, asking: false }), false);
    assert.equal(askNow({ hidden, answered, busy: false, asking: true }), false);
  }
});
