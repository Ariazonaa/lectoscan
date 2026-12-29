// The labels a new issue or pull request gets from its title (workflow labels.yml). The body is not
// looked at: every form names a scanner and a system there. `linux` and `windows` mean "only
// there", which a title cannot tell, so they stay a decision of the maintainer.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const RULES = [
  ["scanner-support", /\b(ix\d{3,4}|s1[135]00i?|s510|sv600)\b/i],
  ["scanner-report", /^(tested|testing|works|getestet)\b|\bworks (with|on)\b/i],
  ["paperless", /paperless/i],
  ["translation", /translat|übersetz/i],
  ["accessibility", /accessib|screen ?reader|barrierefrei/i],
];
// one of these at most, and only when the form did not say it
const KINDS = [
  ["enhancement", /^(feat|feature)\b|feature request|funktionswunsch/i],
  ["bug", /^(fix|bug)\b|crash|error|fehler|stürzt|\b(not|never|doesn['’]?t|can['’]?t|cannot|won['’]?t) (work|recogni|found|find|scan|save|start|open|connect|pair)/i],
  ["documentation", /^docs?\b|readme|documentation/i],
];

export function labelsFor(title, has = []) {
  const add = RULES.filter(([, re]) => re.test(title)).map(([name]) => name);
  if (!KINDS.some(([name]) => has.includes(name))) {
    const kind = KINDS.find(([, re]) => re.test(title));
    if (kind) add.push(kind[0]);
  }
  return add.filter((name) => !has.includes(name));
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const event = JSON.parse(readFileSync(process.env.GITHUB_EVENT_PATH, "utf8"));
  const item = event.issue ?? event.pull_request;
  const add = labelsFor(item.title, item.labels.map((l) => l.name));
  console.log(add.length ? `adding: ${add.join(", ")}` : "nothing to add");
  if (add.length) {
    // pull requests are issues here too
    const fields = add.flatMap((name) => ["-f", `labels[]=${name}`]);
    execFileSync("gh", ["api", "--silent", `repos/${process.env.GITHUB_REPOSITORY}/issues/${item.number}/labels`, ...fields], { stdio: "inherit" });
  }
}
