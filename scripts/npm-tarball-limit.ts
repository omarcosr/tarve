/**
 * The packed tarball size, in bytes, at which no package goes to npm: release:build
 * (scripts/release.ts) fails on any tarball it packs at or over it, before the GitHub release is
 * created, and so does CI's package size budget (scripts/size-budget.ts) on the ones it packs and
 * on every package budget.
 *
 * registry.npmjs.org refuses a publish that is too large with E413 Payload Too Large and documents
 * no limit; the request carries the tarball base64-encoded. What is known: @tarve/core 0.16.0
 * (192,061,111 bytes) published and 0.17.0 (213.0 MB) got E413; other projects saw 193.6 MB
 * published and 206.1 MB refused (OmniRoute 3.8.53 and 3.8.54), and 186.1 MB refused after
 * 168.2 MB published (porchlight 0.2.0). 180 MB stays under the smallest refusal reported.
 */
export const NPM_TARBALL_LIMIT = 180_000_000;

/** A message for each tarball at or over NPM_TARBALL_LIMIT; empty when all can be published. */
export function npmLimitFailures(tarballs: readonly { name: string; bytes: number }[]): string[] {
  return tarballs.filter(({ bytes }) => bytes >= NPM_TARBALL_LIMIT).map(({ name, bytes }) =>
    `${name} is ${bytes} bytes, at or over npm's publish limit of ${NPM_TARBALL_LIMIT} (scripts/npm-tarball-limit.ts): npm would refuse it (E413). Move files into a package of their own, as @tarve/android-runtime holds the Android runtimes.`);
}
