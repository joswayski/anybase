import { REPO_URL } from "./site";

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

/** Bytes of each download, read when the site is built. */
export type DownloadSizes = Partial<Record<DownloadId, number>>;

/**
 * Asks each download link for its size when the site is built, so the button
 * renders with it rather than growing once a request answers. A HEAD request to
 * the download link isn't held to the REST API's hourly limit per IP, which
 * Cloudflare's shared build machines exhaust. A size GitHub doesn't give is left out.
 */
export async function fetchDownloadSizes(): Promise<DownloadSizes> {
  const sizes = await Promise.all(
    DOWNLOADS.map(async ({ id, href }) => {
      try {
        const response = await fetch(href, { method: "HEAD", signal: AbortSignal.timeout(15_000) });
        const bytes = Number(response.headers.get("content-length"));
        return response.ok && Number.isSafeInteger(bytes) && bytes > 0 ? [[id, bytes] as const] : [];
      } catch {
        return [];
      }
    }),
  );
  return Object.fromEntries(sizes.flat());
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

/**
 * Runs while <head> is parsed: marks <html> with `data-download` (a DownloadId,
 * MobileId, or "other") so CSS shows the visitor's download option from the
 * first paint. The prerendered page holds every option. Both detectors are
 * inlined as source, so they must not refer to anything outside themselves.
 */
export const DOWNLOAD_TARGET_SCRIPT = `(() => {
  const detectDownload = ${detectDownload.toString()};
  const detectMobile = ${detectMobile.toString()};
  const hints = {
    userAgent: navigator.userAgent,
    platform: navigator.userAgentData?.platform,
    maxTouchPoints: navigator.maxTouchPoints,
  };
  document.documentElement.dataset.download = detectMobile(hints) ?? detectDownload(hints) ?? "other";
})();`;
