import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { labelsFor } from "./labels.mjs";

const cases = [
  ["feat: Save without a computer (network folders) for the iX2500", [], ["scanner-support", "enhancement"]],
  ["Testing of iX2500", [], ["scanner-support", "scanner-report"]],
  ["ScanSnap iX500 (firmware 0U00): works with the Docker service", [], ["scanner-support", "scanner-report"]],
  ["S1500", ["scanner-support"], []],
  ["Front flat feeder not recognised", [], ["bug"]],
  ["Paperless date field", ["enhancement"], ["paperless"]],
  ["Paperless upload error", ["enhancement"], ["paperless"]],
  ["Carrier Sheet detection logic", [], []],
  ["The app crashes on Windows", [], ["bug"]],
];

test("labels from the title", () => {
  for (const [title, has, want] of cases) assert.deepEqual(labelsFor(title, has), want, title);
});

test("the workflow never puts a title into a command", () => {
  const dir = new URL("./workflows/", import.meta.url);
  for (const f of readdirSync(dir)) {
    const text = readFileSync(new URL(f, dir), "utf8");
    assert.doesNotMatch(text, /\$\{\{[^}]*\.(title|body)\s*\}\}/, f);
  }
});
