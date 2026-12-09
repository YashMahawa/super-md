// The Android app is fully native: it ships only static files it reads
// itself (theme presets, the theme guide, the agent skill and licenses).
import { cpSync, mkdirSync, rmSync, writeFileSync, readFileSync, copyFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { bundledSkill } from "./bundled-skill.mjs";
import "./package-skill.mjs";

const out = new URL("../android/app/src/main/assets/bundled/", import.meta.url);
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
cpSync(new URL("../public/themes/", import.meta.url), new URL("themes/", out), { recursive: true });
cpSync(new URL("../public/palettes/", import.meta.url), new URL("palettes/", out), { recursive: true });
cpSync(new URL("../public/licenses/", import.meta.url), new URL("licenses/", out), { recursive: true });
copyFileSync(new URL("../LICENSE", import.meta.url), new URL("LICENSE.txt", out));
copyFileSync(new URL("../docs/THEMING.md", import.meta.url), new URL("THEMING.md", out));
copyFileSync(new URL("../dist/super-md-skill.zip", import.meta.url), new URL("super-md-skill.zip", out));
// The same bundled skill in dist/, where the Android unit tests check the
// setup guide against it (the native app no longer runs the web build).
const skill = bundledSkill();
writeFileSync(new URL("super-md-agent-SKILL.md", out), skill);
writeFileSync(new URL("../dist/super-md-agent-SKILL.md", import.meta.url), skill);
const git = (...args) => execFileSync("git", args, { encoding: "utf8" }).trim();
writeFileSync(new URL("build-info.json", out), JSON.stringify({
  version: JSON.parse(readFileSync(new URL("../package.json", import.meta.url))).version,
  commit: git("rev-parse", "HEAD"), dirty: git("status", "--porcelain").length > 0,
}));
