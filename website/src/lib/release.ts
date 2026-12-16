// Looks up the latest GitHub release at build time, so the page links straight to the
// archive for each platform. The site is rebuilt after every release (see pages.yml).

export const REPO = "madeindjs/calibrs";
export const REPO_URL = `https://github.com/${REPO}`;
export const RELEASES_URL = `${REPO_URL}/releases/latest`;

export type Os = "macOS" | "Linux" | "Windows";

export interface Download {
  os: Os;
  arch: string;
  name: string;
  url: string;
  size: string;
}

export interface Release {
  tag: string;
  url: string;
  date: Date;
  downloads: Download[];
  checksums?: string;
}

const TARGETS: { triple: string; os: Os; arch: string }[] = [
  { triple: "aarch64-apple-darwin", os: "macOS", arch: "Apple Silicon" },
  { triple: "x86_64-apple-darwin", os: "macOS", arch: "Intel" },
  { triple: "x86_64-pc-windows-msvc", os: "Windows", arch: "x64" },
  { triple: "x86_64-unknown-linux-gnu", os: "Linux", arch: "x86_64" },
  { triple: "aarch64-unknown-linux-gnu", os: "Linux", arch: "ARM64" },
];

interface GitHubAsset {
  name: string;
  size: number;
  browser_download_url: string;
}

function formatSize(bytes: number): string {
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

/** The latest release, or `null` when GitHub can't be reached (the page then links to
 * the releases page instead). */
export async function latestRelease(): Promise<Release | null> {
  const headers: Record<string, string> = {
    Accept: "application/vnd.github+json",
    "User-Agent": "calibrs-website",
  };
  const token = process.env.GITHUB_TOKEN;
  if (token) headers.Authorization = `Bearer ${token}`;

  try {
    const res = await fetch(`https://api.github.com/repos/${REPO}/releases/latest`, {
      headers,
      signal: AbortSignal.timeout(10_000),
    });
    if (!res.ok) throw new Error(`GitHub API answered ${res.status}`);
    const data = (await res.json()) as {
      tag_name: string;
      html_url: string;
      published_at: string;
      assets: GitHubAsset[];
    };

    const downloads = TARGETS.flatMap(({ triple, os, arch }) => {
      const asset = data.assets.find((a) => a.name.includes(triple));
      return asset
        ? [{ os, arch, name: asset.name, url: asset.browser_download_url, size: formatSize(asset.size) }]
        : [];
    });
    if (downloads.length === 0) throw new Error("no platform archive in the release");

    return {
      tag: data.tag_name,
      url: data.html_url,
      date: new Date(data.published_at),
      downloads,
      checksums: data.assets.find((a) => a.name === "SHA256SUMS")?.browser_download_url,
    };
  } catch (err) {
    console.warn(`[release] falling back to ${RELEASES_URL}: ${(err as Error).message}`);
    return null;
  }
}
