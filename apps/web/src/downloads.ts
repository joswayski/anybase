import { REPO_URL, REPOSITORY } from "./site";

const DOWNLOAD_BASE = `${REPO_URL}/releases/latest/download`;

/** Asset names published by .github/workflows/release.yml. */
export const DOWNLOADS = [
  {
    id: "macos",
    platform: "macOS",
    href: `${DOWNLOAD_BASE}/Anybase-macOS.dmg`,
  },
  {
    id: "windows",
    platform: "Windows",
    href: `${DOWNLOAD_BASE}/Anybase-Windows-x64-setup.exe`,
  },
  {
    id: "linux",
    platform: "Linux",
    href: `${DOWNLOAD_BASE}/Anybase-Linux-x86_64.AppImage`,
  },
] as const;

export type DownloadId = (typeof DOWNLOADS)[number]["id"];

/** Bytes of each asset in the latest release, keyed by file name. */
export type DownloadSizes = Record<string, number>;

export function parseDownloadSizes(release: unknown): DownloadSizes {
  const assets = (release as { assets?: unknown } | null)?.assets;
  if (!Array.isArray(assets)) throw new Error("Release has no assets");
  const sizes: DownloadSizes = {};
  for (const { name, size } of assets) {
    if (typeof name === "string" && Number.isSafeInteger(size) && size > 0) sizes[name] = size;
  }
  return sizes;
}

/** Runs in the visitor's browser, so GitHub's hourly limit applies per visitor rather than to the site. */
export async function fetchDownloadSizes(signal: AbortSignal): Promise<DownloadSizes> {
  const response = await fetch(`https://api.github.com/repos/${REPOSITORY}/releases/latest`, {
    headers: { Accept: "application/vnd.github+json" },
    signal,
  });
  if (!response.ok) throw new Error(`Release request failed with ${response.status}`);
  return parseDownloadSizes(await response.json());
}

export function downloadFileName(href: string): string {
  return href.slice(href.lastIndexOf("/") + 1);
}

/** Decimal megabytes, as macOS and browsers' download lists show them. */
export function formatDownloadSize(bytes: number): string {
  const megabytes = bytes / 1_000_000;
  return `${megabytes < 10 ? megabytes.toFixed(1) : Math.round(megabytes)} MB`;
}

/**
 * Public phone betas. iPhone uses the TestFlight public link of the "Public
 * Testing" group, which admits testers once Apple approves a build. Android
 * takes two steps: a Play closed test only admits members of its Google Group,
 * who then opt in on Google Play.
 */
export const TESTFLIGHT_URL = "https://testflight.apple.com/join/mFPKjTcv";
export const ANDROID_TESTERS_GROUP_URL = "https://groups.google.com/g/anybase-testers";
export const PLAY_TESTING_URL = "https://play.google.com/apps/testing/se.anyba.app";

export type MobileId = "ios" | "android";

type PlatformHints = {
  userAgent: string;
  /** navigator.userAgentData.platform where the browser exposes it. */
  platform?: string;
  /** navigator.maxTouchPoints; iPadOS reports a Mac user agent. */
  maxTouchPoints?: number;
};

/** The desktop download that matches the visitor, or null on phones and unknown systems. */
export function detectDownload({ userAgent, platform, maxTouchPoints = 0 }: PlatformHints): DownloadId | null {
  const hint = `${platform ?? ""} ${userAgent}`;
  if (/android|iphone|ipad|ipod|mobile/i.test(hint)) return null;
  if (/mac/i.test(hint)) return maxTouchPoints > 1 ? null : "macos";
  if (/win/i.test(hint)) return "windows";
  if (/linux|x11|cros/i.test(hint)) return /aarch64|arm64|armv/i.test(hint) ? null : "linux";
  return null;
}

/** The phone beta that matches the visitor, or null on desktops and unknown systems. */
export function detectMobile({ userAgent, platform, maxTouchPoints = 0 }: PlatformHints): MobileId | null {
  const hint = `${platform ?? ""} ${userAgent}`;
  if (/android/i.test(hint)) return "android";
  if (/iphone|ipad|ipod/i.test(hint) || (/mac/i.test(hint) && maxTouchPoints > 1)) return "ios";
  return null;
}
