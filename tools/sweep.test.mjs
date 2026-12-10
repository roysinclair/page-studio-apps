// Tests for the Page Sweep screen logic (sweep/src/logic.js): presets, custom dates, default selection.
// Run with: node tools/sweep.test.mjs
// Uses node:test (no packages). Expected times are built with the local-time Date constructor, so the
// tests pass in any time zone. Nothing here reads the clock: "now" and the boot time are passed in.

import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const L = require("../sweep/src/logic.js");
const { DAY, HOUR } = L;

// Local midnight-based helper: local(2026, 12, 5) is 00:00 on 5 December in the computer's zone.
const local = (y, m, d, h = 0, mi = 0, s = 0, ms = 0) => new Date(y, m - 1, d, h, mi, s, ms).getTime();

const NOW = local(2026, 12, 10, 10, 0);
const BOOT = local(2026, 12, 7, 22, 40, 25); // Mac booted at this time (sysctl kern.boottime)

/** An item as sweep_scan returns it (camelCase), with sensible defaults. */
const item = (over = {}) => ({
  id: "a", source: "job", path: "/x", label: "x", bytes: 1000, files: 1, lastWrite: local(2026, 12, 5, 12),
  partial: false, owner: { kind: "unknown", live: false }, inUseBy: [], severity: "low",
  what: "", lose: "", knockOn: "", fingerprint: "f", ...over,
});

/* ---------------- days ---------------- */

test("clampDays keeps whole days from 1 to 3650 and rejects the rest", () => {
  assert.equal(L.clampDays("5"), 5);
  assert.equal(L.clampDays(2.9), 2);
  assert.equal(L.clampDays(5000), 3650);
  for (const bad of ["", "   ", null, undefined, 0, -2, "abc", NaN]) {
    assert.equal(L.clampDays(bad), null, `clampDays(${JSON.stringify(bad)})`);
  }
});

test("parseDay reads YYYY-MM-DD as local midnight and rejects impossible dates", () => {
  assert.equal(L.parseDay("2026-12-05"), local(2026, 12, 5));
  assert.equal(L.parseDay("2026-02-30"), null);
  assert.equal(L.parseDay("2026-13-01"), null);
  assert.equal(L.parseDay("5 Dec 2026"), null);
  assert.equal(L.parseDay(""), null);
});

test("dayString round-trips with parseDay", () => {
  assert.equal(L.dayString(local(2026, 12, 5, 23, 59)), "2026-12-05");
  assert.equal(L.dayString(L.parseDay("2026-01-09")), "2026-01-09");
  assert.equal(L.dayString(null), "");
});

/* ---------------- presets ---------------- */

test("'Oldest N days of uptime' cuts off at boot + N days and includes everything from before the boot", () => {
  const r = L.presetRange("uptime", 5, { now: NOW, bootTime: BOOT });
  assert.equal(r.from, null, "no lower bound: pre-boot items count");
  assert.equal(r.to, BOOT + 5 * DAY);
  assert.equal(r.kind, "uptime");
  assert.equal(r.n, 5);

  assert.equal(L.inRange(BOOT - 10 * DAY, r), true, "a week and a half before the boot is included");
  assert.equal(L.inRange(BOOT, r), true, "written at the boot");
  assert.equal(L.inRange(BOOT + 5 * DAY - 1, r), true, "one millisecond before the cut-off");
  assert.equal(L.inRange(BOOT + 5 * DAY, r), false, "the cut-off itself is out (to is exclusive)");
  assert.equal(L.inRange(NOW, r), true, "written 3 days after the boot, so inside the first 5 days");
  assert.equal(L.inRange(BOOT + 6 * DAY, r), false, "written after the first 5 days of uptime is out");
});

test("'Oldest N days of uptime' needs a usable boot time", () => {
  assert.equal(L.presetRange("uptime", 5, { now: NOW, bootTime: 0 }), null);
  assert.equal(L.presetRange("uptime", 5, { now: NOW, bootTime: null }), null);
  assert.equal(L.presetRange("uptime", 5, { now: NOW }), null);
});

test("'Older than N days' keeps items last written more than N days ago", () => {
  const r = L.presetRange("older", 7, { now: NOW });
  assert.equal(r.from, null);
  assert.equal(r.to, NOW - 7 * DAY);
  assert.equal(L.inRange(NOW - 7 * DAY - 1, r), true, "older than 7 days");
  assert.equal(L.inRange(NOW - 7 * DAY, r), false, "exactly 7 days old is not older than 7 days");
  assert.equal(L.inRange(NOW - 6 * DAY, r), false, "6 days old");
  assert.equal(L.inRange(NOW - 400 * DAY, r), true, "a year old");
});

test("'Newest N days' keeps items written since N days ago", () => {
  const r = L.presetRange("newest", 3, { now: NOW });
  assert.equal(r.to, null);
  assert.equal(r.from, NOW - 3 * DAY);
  assert.equal(L.inRange(NOW - 3 * DAY, r), true, "exactly 3 days old is included (from is inclusive)");
  assert.equal(L.inRange(NOW - 3 * DAY - 1, r), false, "one millisecond older is out");
  assert.equal(L.inRange(NOW + HOUR, r), true, "in the future still counts as newest");
});

test("presets refuse an unusable N and an unknown kind, and cap N at 3650", () => {
  for (const bad of ["0", "", "abc", -2, null]) {
    assert.equal(L.presetRange("older", bad, { now: NOW }), null, `N=${JSON.stringify(bad)}`);
  }
  assert.equal(L.presetRange("sometime", 5, { now: NOW, bootTime: BOOT }), null);
  assert.equal(L.presetRange("newest", 5000, { now: NOW }).n, 3650);
});

test("a preset's cut-off reads back as a plain date", () => {
  const r = L.presetRange("uptime", 2, { now: NOW, bootTime: BOOT });
  assert.equal(L.dayString(r.to), L.dayString(BOOT + 2 * DAY));
});

/* ---------------- custom From / To ---------------- */

test("From and To are both inclusive days: a single day covers all of it", () => {
  const r = L.rangeFromDates("2026-12-05", "2026-12-05");
  assert.equal(r.from, local(2026, 12, 5, 0, 0, 0, 0), "From is the start of its day");
  assert.equal(r.to, local(2026, 12, 6, 0, 0, 0, 0), "To is the start of the next day, so the whole To day is in");
  assert.equal(L.inRange(local(2026, 12, 5, 0, 0, 0, 0), r), true, "00:00 on the From day");
  assert.equal(L.inRange(local(2026, 12, 5, 23, 59, 59, 999), r), true, "last millisecond of the To day");
  assert.equal(L.inRange(local(2026, 12, 6, 0, 0, 0, 0), r), false, "midnight starting the next day");
  assert.equal(L.inRange(local(2026, 12, 4, 23, 59, 59, 999), r), false, "last millisecond before the From day");
});

test("a From and To over several days include both end days", () => {
  const r = L.rangeFromDates("2026-12-03", "2026-12-05");
  assert.equal(L.inRange(local(2026, 12, 3, 0, 0), r), true);
  assert.equal(L.inRange(local(2026, 12, 5, 18, 0), r), true);
  assert.equal(L.inRange(local(2026, 12, 6, 0, 0), r), false);
  assert.equal(L.inRange(local(2026, 12, 2, 23, 59), r), false);
});

test("an empty or invalid box is no bound", () => {
  assert.deepEqual(L.rangeFromDates("", "2026-12-09"), { from: null, to: local(2026, 12, 10) });
  assert.deepEqual(L.rangeFromDates("2026-12-01", ""), { from: local(2026, 12, 1), to: null });
  assert.deepEqual(L.rangeFromDates("2026-02-30", "nope"), { from: null, to: null });
  assert.equal(L.isOpenRange(L.rangeFromDates("", "")), true);
});

test("From after To is reported and matches nothing", () => {
  const r = L.rangeFromDates("2026-12-10", "2026-12-05");
  assert.notEqual(L.rangeError(r), "");
  assert.equal(L.inRange(local(2026, 12, 7), r), false);
  assert.equal(L.rangeError(L.rangeFromDates("2026-12-05", "2026-12-10")), "", "a normal range has no error");
  assert.equal(L.rangeError(L.anyTime()), "");
});

test("an item with no usable date matches only 'any time'", () => {
  assert.equal(L.inRange(null, L.anyTime()), true);
  assert.equal(L.inRange(undefined, L.presetRange("newest", 3, { now: NOW })), false);
  assert.equal(L.inRange("not a time", L.presetRange("older", 3, { now: NOW })), false);
});

test("describeRange says what the window is", () => {
  assert.equal(L.describeRange(L.anyTime(), NOW), "Any time");
  assert.match(L.describeRange(L.rangeFromDates("2026-12-05", "2026-12-05"), NOW), /^Last written from .+ to .+/);
});

/* ---------------- severity and default selection ---------------- */

test("in-use items are never selected, by default or by hand", () => {
  const busy = item({ severity: "high", inUseBy: [{ pid: 7, command: "node" }] });
  const busyLow = item({ severity: "low", inUseBy: [{ pid: 7, command: "node" }] });
  const explicit = item({ severity: "in-use" });
  for (const it of [busy, busyLow, explicit]) {
    assert.equal(L.severityOf(it), "in-use");
    assert.equal(L.selectable(it), false);
    assert.equal(L.defaultChecked(it, L.anyTime()), false);
    assert.equal(L.isChecked(it, L.anyTime(), { [it.id]: true }), false, "a hand tick does not select an in-use item");
  }
});

test("by default Low and Medium inside the range are ticked, High never is", () => {
  const any = L.anyTime();
  assert.equal(L.isChecked(item({ severity: "low" }), any, {}), true);
  assert.equal(L.isChecked(item({ severity: "medium" }), any, {}), true);
  assert.equal(L.isChecked(item({ severity: "high" }), any, {}), false);
});

test("Low and Medium are only ticked for you when they fall inside the range", () => {
  const range = L.rangeFromDates("2026-12-01", "2026-12-06");
  const inside = local(2026, 12, 3);
  const outside = local(2026, 12, 9);
  assert.equal(L.defaultChecked(item({ severity: "medium", lastWrite: inside }), range), true);
  assert.equal(L.defaultChecked(item({ severity: "low", lastWrite: inside }), range), true);
  assert.equal(L.defaultChecked(item({ severity: "medium", lastWrite: outside }), range), false);
  assert.equal(L.defaultChecked(item({ severity: "low", lastWrite: outside }), range), false);
});

test("High inside the range is still not ticked by default", () => {
  const range = L.rangeFromDates("2026-12-01", "2026-12-06");
  assert.equal(L.defaultChecked(item({ severity: "high", lastWrite: local(2026, 12, 3) }), range), false);
});

test("an unknown severity is treated as High", () => {
  assert.equal(L.severityOf(item({ severity: "bogus" })), "high");
  assert.equal(L.isChecked(item({ severity: "bogus" }), L.anyTime(), {}), false);
});

test("a hand choice overrides the default both ways, except for in-use", () => {
  const high = item({ id: "h", severity: "high" });
  const low = item({ id: "l", severity: "low" });
  const manual = L.setOverride(new Map(), "h", true);
  assert.equal(L.isChecked(high, L.anyTime(), manual), true, "High ticked by hand");
  L.setOverride(manual, "l", false);
  assert.equal(L.isChecked(low, L.anyTime(), manual), false, "Low unticked by hand");
  // The same choices work with a plain object as the manual map.
  assert.equal(L.isChecked(high, L.anyTime(), { h: true }), true);
  assert.equal(L.isChecked(low, L.anyTime(), { l: false }), false);
  // Without a choice the default applies again.
  assert.equal(L.isChecked(low, L.anyTime(), {}), true);
});

test("selectedItems returns exactly what the default and hand choices tick", () => {
  const range = L.rangeFromDates("2026-12-01", "2026-12-06");
  const items = [
    item({ id: "lowIn", severity: "low", lastWrite: local(2026, 12, 2) }),
    item({ id: "medIn", severity: "medium", lastWrite: local(2026, 12, 4) }),
    item({ id: "medOut", severity: "medium", lastWrite: local(2026, 12, 9) }),
    item({ id: "highIn", severity: "high", lastWrite: local(2026, 12, 2) }),
    item({ id: "busy", severity: "low", lastWrite: local(2026, 12, 2), inUseBy: [{ pid: 1, command: "vim" }] }),
    item({ id: "highHand", severity: "high", lastWrite: local(2026, 12, 9) }),
  ];
  const manual = { highHand: true, busy: true };
  const picked = L.selectedItems(items, range, manual).map((i) => i.id).sort();
  assert.deepEqual(picked, ["highHand", "lowIn", "medIn"]);
});

test("visibleItems shows the range plus anything ticked by hand, and 'all' shows everything", () => {
  const range = L.rangeFromDates("2026-12-01", "2026-12-06");
  const items = [
    item({ id: "in", lastWrite: local(2026, 12, 2) }),
    item({ id: "out", lastWrite: local(2026, 11, 1) }),
    item({ id: "outTicked", lastWrite: local(2026, 11, 1), severity: "low" }),
  ];
  const ids = (list) => list.map((i) => i.id).sort();
  assert.deepEqual(ids(L.visibleItems(items, range, { outTicked: true }, "range")), ["in", "outTicked"]);
  assert.deepEqual(ids(L.visibleItems(items, range, {}, "all")), ["in", "out", "outTicked"]);
});

/* ---------------- confirmation and results ---------------- */

test("confirmSummary counts the selection and asks for an acknowledgement only when High or Medium is in it", () => {
  const low = [item({ id: "l1", severity: "low", bytes: 10, files: 2 }), item({ id: "l2", severity: "low", bytes: 5, files: 1 })];
  const quiet = L.confirmSummary(low);
  assert.equal(quiet.count, 2);
  assert.equal(quiet.bytes, 15);
  assert.equal(quiet.files, 3);
  assert.equal(quiet.low, 2);
  assert.equal(quiet.needsAck, false);

  const mixed = [...low, item({ id: "m", severity: "medium", bytes: 500 }), item({ id: "h", severity: "high", bytes: 900, partial: true })];
  const s = L.confirmSummary(mixed);
  assert.equal(s.needsAck, true);
  assert.deepEqual(s.high.map((x) => x.id), ["h"]);
  assert.deepEqual(s.medium.map((x) => x.id), ["m"]);
  assert.equal(s.partial, 1);
});

test("summariseResults separates deleted from skipped and keeps the reason", () => {
  const items = [item({ id: "a", label: "Scratch A", severity: "low" }), item({ id: "b", label: "Scratch B", severity: "medium" })];
  const res = L.summariseResults(
    [{ id: "a", ok: true, bytes: 4096 }, { id: "b", ok: false, bytes: 0, reason: "It changed since the page scanned it. Scan again." }],
    items,
  );
  assert.equal(res.deleted, 1);
  assert.equal(res.skipped, 1);
  assert.equal(res.bytes, 4096);
  assert.equal(res.rows[1].label, "Scratch B");
  assert.match(res.rows[1].reason, /changed/);
  assert.equal(res.rows[0].reason, "");
});

test("a partial item is never ticked by default, but can still be ticked by hand", () => {
  const big = item({ id: "p", severity: "low", partial: true });
  assert.equal(L.defaultChecked(big, L.anyTime()), false);
  assert.equal(L.isChecked(big, L.anyTime(), new Map()), false);
  assert.equal(L.isChecked(big, L.anyTime(), new Map([["p", true]])), true);
  assert.equal(L.defaultChecked(item({ severity: "low" }), L.anyTime()), true);
});

test("resultText never says nothing was freed when items were deleted", () => {
  const sum = { deleted: 2, skipped: 1, bytes: 3 * 1024 * 1024 * 1024 };
  const lost = L.resultText({ freedBytes: 0, diskFree: 10 }, sum);
  assert.equal(lost.heading, "Deleted 2 items");
  assert.match(lost.lead, /by size/);
  assert.match(lost.lead, /1 item skipped/);
  assert.doesNotMatch(lost.heading + lost.lead, /Nothing was freed/);
  const gained = L.resultText({ freedBytes: 2 * 1024 * 1024 * 1024, diskFree: 10 }, sum);
  assert.match(gained.heading, /^Freed /);
  assert.doesNotMatch(gained.lead, /by size/);
  assert.equal(L.resultText({ freedBytes: 0 }, { deleted: 0, skipped: 2, bytes: 0 }).heading, "Nothing was deleted");
});
