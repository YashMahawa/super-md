import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { strict as assert } from "node:assert";
import { fileURLToPath } from "node:url";
import {
  validateAssets,
  validateReadmeReleaseLinks,
  validateVersions,
  versionFromTag,
} from "./release-guards.mjs";
const guardScript = fileURLToPath(new URL("./release-guards.mjs", import.meta.url));
const linuxNames = (v, rpm = v.replace("-", "."), pacman = v.replace("-", "")) => [
  `Reze-${v}-x86_64.AppImage`, `reze_${v}_amd64.deb`, `reze-${rpm}-1.fc42.x86_64.rpm`,
  `reze-${pacman}-1-x86_64.pkg.tar.zst`, `reze-${v}-x86_64.tar.gz`, "SHA256SUMS-linux", "SHA256SUMS-linux.sig",
];
const uploaded = (names) => names.map((name) => ({ name, size: 100_000, state: "uploaded" }));
test("stable and dotted pre-release tags are accepted; malformed ones are not", () => {
  assert.equal(validateVersions("v0.3.0", { android: "0.3.0", linux: "0.3.0" }), "0.3.0");
  assert.equal(versionFromTag("v0.7.0-beta.3"), "0.7.0-beta.3");
  assert.equal(validateVersions("v0.7.0-rc.1", { android: "0.7.0-rc.1" }), "0.7.0-rc.1");
  for (const tag of ["main", "v0.3.0;evil", "v0.3.0-rc1", "v0.3.0-beta", "v0.3.0-beta.1;evil", "v0.3.0-dev.1", "../v0.3.0"]) {
    assert.throws(() => versionFromTag(tag), undefined, tag);
  }
  assert.throws(() => validateVersions("v0.3.0", { android: "0.2.0" }));
});
test("versions CLI checks package.json, smd-core, smd-document, smd-portable, Linux, macOS and Android", () => {
  const fixture = mkdtempSync(path.join(os.tmpdir(), "supermd-release-guards-"));
  try {
    for (const dir of ["smd-core/document", "smd-core/portable", "desktop/linux-gtk", "desktop/windows-native", "desktop/macos-native", "android/app"]) mkdirSync(path.join(fixture, dir), { recursive: true });
    const version = "0.7.0-beta.3";
    const writeManifests = (overrides = {}) => {
      const v = (name) => overrides[name] ?? version;
      const cargo = (name) => `[package]\nname = "${name}"\nversion = "${v(name)}"\n`;
      writeFileSync(path.join(fixture, "package.json"), JSON.stringify({ version: v("package") }));
      writeFileSync(path.join(fixture, "smd-core/Cargo.toml"), cargo("smd-core"));
      writeFileSync(path.join(fixture, "smd-core/document/Cargo.toml"), cargo("smd-document"));
      writeFileSync(path.join(fixture, "smd-core/portable/Cargo.toml"), cargo("smd-portable"));
      writeFileSync(path.join(fixture, "desktop/linux-gtk/Cargo.toml"), `[package]\nname = "supermd-linux"\nversion = "${v("linux")}"\n`);
      writeFileSync(path.join(fixture, "desktop/windows-native/Cargo.toml"), `[package]\nname = "supermd-windows"\nversion = "${v("windows")}"\n`);
      writeFileSync(path.join(fixture, "desktop/macos-native/Cargo.toml"), `[package]\nname = "reze-macos"\nversion = "${v("macos")}"\n`);
      writeFileSync(path.join(fixture, "android/app/build.gradle.kts"), `defaultConfig { versionCode = 1060; versionName = "${v("android")}" }\n`);
    };
    writeManifests();
    writeFileSync(path.join(fixture, "README.md"), readFileSync(new URL("../README.md", import.meta.url), "utf8"));
    const run = (tag) => execFileSync(process.execPath, [guardScript, "versions", tag], { cwd: fixture, encoding: "utf8", stdio: "pipe" }).trim();
    assert.equal(run(`v${version}`), version);
    assert.throws(() => run("v0.0.0"), /does not match v0\.0\.0/);
    for (const name of ["package", "smd-core", "smd-document", "smd-portable", "linux", "macos", "android"]) {
      writeManifests({ [name]: "0.1.0" });
      assert.throws(() => run(`v${version}`), new RegExp(`${name} version 0\\.1\\.0 does not match`));
    }
  } finally {
    rmSync(fixture, { recursive: true, force: true });
  }
});
test("a release needs every Linux package and, when asked, the Android release APK", () => {
  for (const version of ["0.7.0", "0.7.0-beta.3"]) {
    const tag = `v${version}`;
    const linux = uploaded(linuxNames(version));
    assert.equal(validateAssets(tag, linux), true);
    // GitHub may keep the rpm's "~" or turn it into ".".
    assert.equal(validateAssets(tag, uploaded(linuxNames(version, version.replace("-", "~")))), true);
    for (let i = 0; i < linux.length; i++) assert.throws(() => validateAssets(tag, linux.filter((_, index) => index !== i)));
    assert.throws(() => validateAssets(tag, [...linux, linux[0]]), /ambiguous/);
    assert.throws(() => validateAssets(tag, [{ ...linux[0], state: "new" }, ...linux.slice(1)]));
    assert.throws(() => validateAssets(tag, [{ ...linux[0], size: 0 }, ...linux.slice(1)]));
    assert.throws(() => validateAssets(tag, linux, { android: true }), /Android/);
    const apk = { name: `Reze-${version}-arm64-release.apk`, size: 30_000_000, state: "uploaded" };
    assert.equal(validateAssets(tag, [...linux, apk], { android: true }), true);
    assert.throws(() => validateAssets(tag, [...linux, { ...apk, name: "app-debug.apk" }], { android: true }));
    const dmg = { name: `Reze-${version}-macos-universal.dmg`, size: 9_000_000, state: "uploaded" };
    assert.throws(() => validateAssets(tag, linux, { macos: true }), /macOS/);
    assert.equal(validateAssets(tag, [...linux, dmg], { macos: true }), true);
  }
  // Another version's packages do not count.
  assert.throws(() => validateAssets("v0.7.0", uploaded(linuxNames("0.7.0-beta.3"))));
});
test("repository README routes installer downloads through the latest GitHub Release without stale hardcoded tags", () => {
  const readme = readFileSync(new URL("../README.md", import.meta.url), "utf8");
  assert.equal(validateReadmeReleaseLinks(readme), true);
});
test("validateReadmeReleaseLinks rejects stale hardcoded release tags, versioned binary links, and invalid latest-download paths", () => {
  const valid = [
    "# Reze",
    "[Walkthrough](https://github.com/YashMahawa/reze/releases/download/v0.5.1/super-md-demo.mp4)",
    "## Download",
    "Get installers from the [latest GitHub Release](https://github.com/YashMahawa/reze/releases/latest).",
    "Checksums: [SHA256SUMS](https://github.com/YashMahawa/reze/releases/latest/download/SHA256SUMS).",
  ].join("\n");
  assert.equal(validateReadmeReleaseLinks(valid), true);
  assert.equal(validateReadmeReleaseLinks(valid.replace(/\n/g, "\r\n")), true);

  // A release page is fine (pre-releases are never "latest"); a tag-like path that is not one is not.
  assert.equal(
    validateReadmeReleaseLinks(
      valid.replace("https://github.com/YashMahawa/reze/releases/latest", "https://github.com/YashMahawa/reze/releases/tag/v0.7.0-beta.4"),
    ),
    true,
  );
  assert.equal(validateReadmeReleaseLinks(valid.replace("## Download", "## Install")), true);
  assert.throws(
    () =>
      validateReadmeReleaseLinks(
        valid.replace(
          "https://github.com/YashMahawa/reze/releases/latest",
          "https://github.com/YashMahawa/reze/releases/tag/nightly",
        ),
      ),
    /Stale or unsupported hardcoded GitHub Release URL/,
  );
  assert.throws(
    () =>
      validateReadmeReleaseLinks(
        `${valid}\n| Linux | [AppImage](https://github.com/YashMahawa/reze/releases/download/v0.6.6/Super-MD_0.6.6_amd64.AppImage) |`,
      ),
    /Stale or unsupported hardcoded GitHub Release URL/,
  );
  assert.throws(
    () =>
      validateReadmeReleaseLinks(
        `${valid}\n| Linux | [AppImage](https://github.com/YashMahawa/reze/releases/latest/download/Super-MD_amd64.AppImage) |`,
      ),
    /Stale or unsupported hardcoded GitHub Release URL/,
  );
  assert.throws(
    () =>
      validateReadmeReleaseLinks(
        `${valid}\n| Windows | [Installer](/YashMahawa/reze/releases/download/v0.6.6/Super-MD_0.6.6_x64-setup.exe) |`,
      ),
    /relative release link/,
  );
  assert.throws(
    () =>
      validateReadmeReleaseLinks(
        "# Reze\n## Download\nSee [checksums](https://github.com/YashMahawa/reze/releases/latest/download/SHA256SUMS).",
      ),
    /must link https:\/\/github\.com\/YashMahawa\/reze\/releases, its \/latest or a release page/,
  );
  assert.throws(
    () =>
      validateReadmeReleaseLinks(
        `${valid}\n[Walkthrough](https://github.com/YashMahawa/reze/releases/download/v0.5.1/super-md-demo.mp4)`,
      ),
    /must not pin a release asset URL/,
  );
});
