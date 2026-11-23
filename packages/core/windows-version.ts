/** Windows numeric versions have four 16-bit parts; "1.2.3-beta.4" becomes 1.2.3.0. */
export function numericWindowsVersion(version: string): [number, number, number, number] {
  const parts = version.split(/[.+-]/).slice(0, 4).map(part => Number.parseInt(part, 10));
  return [0, 1, 2, 3].map(index => {
    const value = parts[index];
    return Number.isInteger(value) && value! >= 0 && value! <= 0xffff ? value! : 0;
  }) as [number, number, number, number];
}

/** The same as dotted text: what Bun's `windows.version` and the version resource accept. */
export function windowsVersionText(version: string): string {
  return numericWindowsVersion(version).join(".");
}
