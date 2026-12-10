import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const RELEASES_BASE = "https://github.com/YashMahawa/reze/releases";
const ALLOWED_LATEST_RELEASE_URLS = new Set([
  RELEASES_BASE,
  `${RELEASES_BASE}/latest`,
  `${RELEASES_BASE}/latest/download/SHA256SUMS`,
]);
const RELEASE_PAGE = new RegExp(`^${RELEASES_BASE.replace(/[.]/g, "\\.")}/tag/v\\d+\\.\\d+\\.\\d+(?:-(?:alpha|beta|rc)\\.\\d+)?$`);
const DEFAULT_ALLOWED_PINNED_RELEASE_URLS = new Set([
  `${RELEASES_BASE}/download/v0.5.1/super-md-demo.mp4`,
]);

export function versionFromTag(tag) {
  if (!/^v\d+\.\d+\.\d+(?:-(?:alpha|beta|rc)\.\d+)?$/.test(tag || "")) {
    throw new Error("Use a vMAJOR.MINOR.PATCH tag, or vMAJOR.MINOR.PATCH-(alpha|beta|rc).N for a pre-release");
  }
  return tag.slice(1);
}
export function validateVersions(tag, versions) {
  const version = versionFromTag(tag);
  for (const [platform, value] of Object.entries(versions)) if (value !== version) throw new Error(`${platform} version ${value} does not match ${tag}`);
  return version;
}
const escape = (text) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
/** The release assets a Linux (and optionally Android) release must carry. */
export function expectedAssets(version, { android = false, windows = false, macos = false } = {}) {
  // GitHub turns the rpm's "~" into "."; pacman drops the "-" (0.7.0beta.3).
  const rpm = `(?:${escape(version.replace("-", "~"))}|${escape(version.replace("-", "."))})`;
  const pacman = escape(version.replace("-", ""));
  const roles = {
    "Linux AppImage": new RegExp(`^Reze-${escape(version)}-x86_64\\.AppImage$`),
    "Linux Debian package": new RegExp(`^reze_${escape(version)}_amd64\\.deb$`),
    "Linux RPM package": new RegExp(`^reze-${rpm}-\\d+\\.[a-z0-9]+\\.x86_64\\.rpm$`),
    "Linux pacman package": new RegExp(`^reze-${pacman}-\\d+-x86_64\\.pkg\\.tar\\.zst$`),
    "Linux tarball": new RegExp(`^reze-${escape(version)}-x86_64\\.tar\\.gz$`),
    "Linux checksums": /^SHA256SUMS-linux$/,
    "Linux checksum signature": /^SHA256SUMS-linux\.sig$/,
  };
  if (windows) roles["Windows x64 ZIP"] = new RegExp(`^Reze-${escape(version)}-windows-x64\\.zip$`);
  if (windows) roles["Windows x64 installer"] = new RegExp(`^Reze-${escape(version)}-windows-x64-setup\\.exe$`);
  if (macos) roles["macOS universal DMG"] = new RegExp(`^Reze-${escape(version)}-macos-universal\\.dmg$`);
  if (android) roles["Android arm64 release APK"] = new RegExp(`^Reze-${escape(version)}-arm64-release\\.apk$`);
  return roles;
}
export function validateAssets(tag, assets, options = {}) {
  const version = versionFromTag(tag);
  for (const [role, pattern] of Object.entries(expectedAssets(version, options))) {
    const found = assets.filter((asset) => pattern.test(asset.name));
    const minimum = role.startsWith("Linux check") ? 32 : 1000;
    if (found.length !== 1 || !Number.isSafeInteger(found[0].size) || found[0].size < minimum || found[0].state !== "uploaded") {
      throw new Error(`Missing, ambiguous or incomplete ${role} asset for ${tag}`);
    }
  }
  return true;
}

function extractRepoReleaseUrls(text) {
  const urls = [];
  for (const match of text.matchAll(/https?:\/\/github\.com\/YashMahawa\/(?:reze|super-md)\/releases(?:\/[^\s)"'>`]*)?/gi)) {
    urls.push(match[0].replace(/[.,;:]+$/, ""));
  }
  return urls;
}

export function validateReadmeReleaseLinks(markdown, { allowedPinnedUrls = DEFAULT_ALLOWED_PINNED_RELEASE_URLS } = {}) {
  if (typeof markdown !== "string" || markdown.length === 0) {
    throw new Error("README content must be a non-empty string");
  }
  const relativeMatch = /(?:href\s*=\s*["']|\]\(\s*<?)((?:\/YashMahawa\/(?:reze|super-md))?\/?(?:\.\.\/)*releases(?:\/[^\s)"'>`]*)?)/i.exec(markdown);
  if (relativeMatch) {
    throw new Error(`Use canonical latest GitHub Release URL instead of relative release link: ${relativeMatch[1]}`);
  }
  const allowedPinned = new Set(allowedPinnedUrls);
  for (const url of extractRepoReleaseUrls(markdown)) {
    if (!ALLOWED_LATEST_RELEASE_URLS.has(url) && !allowedPinned.has(url) && !RELEASE_PAGE.test(url)) {
      throw new Error(`Stale or unsupported hardcoded GitHub Release URL in README: ${url}`);
    }
  }
  // Pre-releases are never "latest", so the install section may link a
  // release's page (releases/tag/vX.Y.Z[-beta.N]); asset downloads stay
  // unpinned (only latest/download/SHA256SUMS).
  const headingMatch = /^## (?:Download|Install)[ \t]*\r?$/m.exec(markdown);
  if (!headingMatch) {
    throw new Error("README.md is missing the ## Install (or ## Download) section");
  }
  const afterHeading = markdown.slice(headingMatch.index + headingMatch[0].length);
  const nextHeading = /^## [^\r\n]+/m.exec(afterHeading);
  const downloadSection = nextHeading ? afterHeading.slice(0, nextHeading.index) : afterHeading;
  const downloadUrls = extractRepoReleaseUrls(downloadSection);
  if (!downloadUrls.some((url) => url === RELEASES_BASE || url === `${RELEASES_BASE}/latest` || RELEASE_PAGE.test(url))) {
    throw new Error(`README ## Install section must link ${RELEASES_BASE}, its /latest or a release page`);
  }
  for (const url of downloadUrls) {
    if (!ALLOWED_LATEST_RELEASE_URLS.has(url) && !RELEASE_PAGE.test(url)) {
      throw new Error(`README ## Install section must not pin a release asset URL: ${url}`);
    }
  }
  return true;
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  const [command, tag, input] = process.argv.slice(2);
  if (command === "versions") {
    const cargo = (file) => readFileSync(file, "utf8").match(/^version\s*=\s*"([^"]+)"/m)?.[1];
    validateReadmeReleaseLinks(readFileSync("README.md", "utf8"));
    console.log(validateVersions(tag, {
      // package.json still versions the Android build info and the skill bundle.
      package: JSON.parse(readFileSync("package.json", "utf8")).version,
      "smd-core": cargo("smd-core/Cargo.toml"),
      "smd-document": cargo("smd-core/document/Cargo.toml"),
      "smd-portable": cargo("smd-core/portable/Cargo.toml"),
      linux: cargo("desktop/linux-gtk/Cargo.toml"),
      windows: cargo("desktop/windows-native/Cargo.toml"),
      macos: cargo("desktop/macos-native/Cargo.toml"),
      android: readFileSync("android/app/build.gradle.kts", "utf8").match(/versionName\s*=\s*"([^"]+)"/)?.[1],
    }));
  } else if (command === "assets") {
    const android = process.argv.includes("--android");
    const windows = process.argv.includes("--windows");
    const macos = process.argv.includes("--macos");
    validateAssets(tag, JSON.parse(readFileSync(input, "utf8")), { android, windows, macos });
    console.log("Every Linux package" + (windows ? ", the Windows packages" : "") + (macos ? ", the macOS DMG" : "") + (android ? " and the Android APK" : "") + " is uploaded");
  } else if (command === "readme") {
    validateReadmeReleaseLinks(readFileSync(tag || "README.md", "utf8")); console.log("README release links route through latest release");
  } else throw new Error("Expected versions TAG, assets TAG ASSETS_JSON [--android] [--windows] [--macos], or readme [README_MD]");
}
