import { readFileSync } from "node:fs";

/** The agent skill as one Markdown file, its references inlined. */
export function bundledSkill() {
  const skillDir = new URL("../docs/skills/super-md/", import.meta.url);
  return readFileSync(new URL("SKILL.md", skillDir), "utf8")
    .trimEnd()
    .replaceAll("(references/study-notes.md)", "(#exam-ready-study-notes)")
    .replaceAll("(references/visual-authoring.md)", "(#diagram-and-interaction-guide)")
    .replaceAll("(references/agent-connection.md)", "(#agent-connection)")
    + "\n\n" + readFileSync(new URL("references/study-notes.md", skillDir), "utf8").trim()
    + "\n\n" + readFileSync(new URL("references/visual-authoring.md", skillDir), "utf8").trim()
    + "\n\n# Agent connection\n\n" + readFileSync(new URL("references/agent-connection.md", skillDir), "utf8").trim()
    + "\n";
}
